//! Automatic power rules. Two modes share one saved "before" snapshot, so they can never fight:
//!
//! * **Max** (auto power mode): while the charger is plugged in, run everything flat out.
//! * **Saver** (battery saver): on battery, once the charge falls to the chosen level, switch to
//!   Power saver with CPU boost off.
//!
//! Entering a mode first saves the current value of every setting either mode can change, then
//! applies that mode's values. Leaving it puts the snapshot back exactly. Changing from one mode
//! straight to the other (say, plugging in while the saver is active) goes through "put back"
//! first, so the new snapshot always holds what *you* had, never a value a rule set.
//!
//! The values a mode applies are deliberately **not** written to the saved-settings file, so a
//! reboot never mistakes them for your preference. The snapshot is on disk, so it survives a crash
//! or reboot too. Conservation mode is never touched.
//!
//! The file `auto` (next to the saved settings) holds `enabled=on|off`, `saver=on|off`,
//! `saver_threshold=<percent>` and, while a mode is active, `reason=max|saver` followed by one
//! `before.<control>=<value>` line per saved setting. A file from 0.1.1 (no `reason`) means Max.

use crate::service::{Service, SvcError};
use ideapad_control_core::control::Error as ControlError;
use ideapad_control_core::Sysfs;
use std::fs;
use std::path::PathBuf;

/// Everything a mode can change; what the snapshot saves.
const SNAPSHOT: &[&str] = &["cpu-boost", "profile", "charge-type"];

/// Max, in the order applied. Boost goes first: power-profiles-daemon cannot switch to the
/// performance profile while boost is off.
const MAX: &[(&str, &str)] = &[("cpu-boost", "on"), ("profile", "performance"), ("charge-type", "fast")];

/// Saver, in the order applied. Boost goes last, after the profile no longer needs it.
const SAVER: &[(&str, &str)] = &[("profile", "power-saver"), ("cpu-boost", "off")];

/// The order a snapshot is put back in (boost last, for the same reason).
const RESTORE_ORDER: &[&str] = &["charge-type", "profile", "cpu-boost"];

/// The saver switches off again only once the charge is this many points above its level.
const SAVER_HYSTERESIS: u8 = 5;

pub const DEFAULT_SAVER_PERCENT: u8 = 20;
const SAVER_PERCENT_RANGE: std::ops::RangeInclusive<u8> = 5..=50;

const SUPPLIES: &str = "/sys/class/power_supply";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Max,
    Saver,
}

impl Mode {
    fn targets(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Mode::Max => MAX,
            Mode::Saver => SAVER,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Mode::Max => "max",
            Mode::Saver => "saver",
        }
    }
}

/// What the rules look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Input {
    pub plugged: bool,
    /// Battery charge in percent, if it can be read.
    pub percent: Option<u8>,
}

impl Input {
    pub fn read(fs: &Sysfs) -> Self {
        Input { plugged: plugged_in(fs), percent: battery_percent(fs) }
    }
}

/// Is any external power source (the charger, or a USB-C one) supplying the laptop?
pub fn plugged_in(fs: &Sysfs) -> bool {
    fs.list(SUPPLIES).iter().any(|name| {
        let base = format!("{SUPPLIES}/{name}");
        let kind = fs.read(&format!("{base}/type")).unwrap_or_default();
        (kind == "Mains" || kind.starts_with("USB")) && fs.read(&format!("{base}/online")).as_deref() == Some("1")
    })
}

/// Charge of the first battery, in percent.
pub fn battery_percent(fs: &Sysfs) -> Option<u8> {
    fs.list(SUPPLIES).iter().find_map(|name| {
        let base = format!("{SUPPLIES}/{name}");
        (fs.read(&format!("{base}/type")).as_deref() == Some("Battery"))
            .then(|| fs.read(&format!("{base}/capacity")).and_then(|v| v.trim().parse::<u8>().ok()))
            .flatten()
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub enabled: bool,
    pub plugged: bool,
    /// Max is applied right now.
    pub active: bool,
    pub saver_enabled: bool,
    pub saver_percent: u8,
    /// The saver is applied right now.
    pub saver_active: bool,
}

pub struct AutoPower {
    enabled: bool,
    saver_enabled: bool,
    saver_percent: u8,
    held: Option<(Mode, Vec<(String, String)>)>,
    path: Option<PathBuf>,
    /// False until the first poll after startup or resume, which re-asserts an active mode.
    settled: bool,
}

impl Default for AutoPower {
    fn default() -> Self {
        AutoPower { enabled: false, saver_enabled: false, saver_percent: DEFAULT_SAVER_PERCENT, held: None, path: None, settled: false }
    }
}

impl AutoPower {
    pub fn load(path: Option<PathBuf>) -> Self {
        let mut a = AutoPower { path, ..Default::default() };
        let Some(text) = a.path.as_ref().and_then(|p| fs::read_to_string(p).ok()) else { return a };
        let mut before = Vec::new();
        let mut reason = Mode::Max;
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            match k {
                "enabled" => a.enabled = v == "on",
                "saver" => a.saver_enabled = v == "on",
                "saver_threshold" => {
                    if let Some(p) = v.parse::<u8>().ok().filter(|p| SAVER_PERCENT_RANGE.contains(p)) {
                        a.saver_percent = p;
                    }
                }
                "reason" => reason = if v == "saver" { Mode::Saver } else { Mode::Max },
                _ => {
                    // Only values we would ever have snapshotted are trusted.
                    if let Some(id) = k.strip_prefix("before.") {
                        if SNAPSHOT.contains(&id) && !v.is_empty() {
                            before.push((id.to_string(), v.to_string()));
                        }
                    }
                }
            }
        }
        if !before.is_empty() {
            a.held = Some((reason, before));
        }
        a
    }

    fn save(&self) {
        let Some(p) = &self.path else { return };
        let mut body = format!(
            "enabled={}\nsaver={}\nsaver_threshold={}\n",
            on_off(self.enabled),
            on_off(self.saver_enabled),
            self.saver_percent
        );
        if let Some((mode, before)) = &self.held {
            body.push_str(&format!("reason={}\n", mode.name()));
            for (id, v) in before {
                body.push_str(&format!("before.{id}={v}\n"));
            }
        }
        if let Some(dir) = p.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let tmp = p.with_extension("tmp");
        if let Err(e) = fs::write(&tmp, body).and_then(|_| fs::rename(&tmp, p)) {
            eprintln!("ideapad-controld: auto: could not save {}: {e}", p.display());
        }
    }

    pub fn status(&self, plugged: bool) -> Status {
        let active = self.held.as_ref().map(|h| h.0);
        Status {
            enabled: self.enabled,
            plugged,
            active: active == Some(Mode::Max),
            saver_enabled: self.saver_enabled,
            saver_percent: self.saver_percent,
            saver_active: active == Some(Mode::Saver),
        }
    }

    /// Which mode the rules call for right now.
    fn wanted(&self, input: Input) -> Option<Mode> {
        if self.enabled && input.plugged {
            return Some(Mode::Max);
        }
        if self.saver_enabled && !input.plugged {
            let percent = input.percent?;
            let already = self.held.as_ref().is_some_and(|h| h.0 == Mode::Saver);
            let low = if already { percent < self.saver_percent.saturating_add(SAVER_HYSTERESIS) } else { percent <= self.saver_percent };
            return low.then_some(Mode::Saver);
        }
        None
    }

    /// Move to whatever the rules call for. With `force`, an already-active mode is re-asserted
    /// (startup and resume, when something else may have changed the settings underneath it).
    fn reconcile(&mut self, svc: &mut Service, input: Input, force: bool) -> Vec<String> {
        let want = self.wanted(input);
        let have = self.held.as_ref().map(|h| h.0);
        let mut log = Vec::new();
        if want == have && !(force && want.is_some()) {
            return log;
        }

        if want != have {
            if let Some((_, before)) = self.held.take() {
                log.push(match want {
                    None if input.plugged => "rules no longer apply: putting your settings back".to_string(),
                    None => "back to normal: putting your settings back".to_string(),
                    Some(_) => "changing mode: putting your settings back first".to_string(),
                });
                for id in RESTORE_ORDER {
                    let Some((_, value)) = before.iter().find(|(k, _)| k == id) else { continue };
                    // Saved on purpose: the settings file should agree with what is now applied.
                    match svc.set(id, value) {
                        Ok(a) if a.changed => log.push(format!("{id}: {} -> {}", a.previous, a.current)),
                        Ok(_) => {}
                        Err(e) => log.push(format!("could not put {id} back to {value}: {e}")),
                    }
                }
                self.save();
            }
        }

        if let Some(mode) = want {
            if self.held.is_none() {
                let snapshot: Vec<_> =
                    SNAPSHOT.iter().filter_map(|id| svc.get(id).ok().map(|v| (id.to_string(), v))).collect();
                self.held = Some((mode, snapshot));
                self.save(); // before touching anything, so a crash cannot lose it
                log.push(match mode {
                    Mode::Max => "plugged in: saved your settings, switching to maximum performance".to_string(),
                    Mode::Saver => format!("battery at {}%: saved your settings, switching to battery saver", input.percent.unwrap_or(0)),
                });
            } else {
                log.push("making sure the active mode is applied".to_string());
            }
            for (id, value) in mode.targets() {
                match svc.apply_unsaved(id, value) {
                    Ok(a) if a.changed => log.push(format!("{id}: {} -> {}", a.previous, a.current)),
                    Ok(_) => {}
                    Err(SvcError::Control(ControlError::Unsupported(_))) => {}
                    Err(e) => log.push(format!("could not set {id} to {value}: {e}")),
                }
            }
        }
        log
    }

    pub fn set_enabled(&mut self, svc: &mut Service, on: bool, input: Input) -> Vec<String> {
        self.enabled = on;
        self.save();
        self.reconcile(svc, input, false)
    }

    pub fn set_saver(&mut self, svc: &mut Service, on: bool, percent: Option<u8>, input: Input) -> Vec<String> {
        self.saver_enabled = on;
        if let Some(p) = percent.filter(|p| SAVER_PERCENT_RANGE.contains(p)) {
            self.saver_percent = p;
        }
        self.save();
        self.reconcile(svc, input, false)
    }

    /// Timer tick. The first one after startup or resume re-asserts an active mode.
    pub fn poll(&mut self, svc: &mut Service, input: Input) -> Vec<String> {
        let force = !self.settled;
        self.settled = true;
        self.reconcile(svc, input, force)
    }

    /// After waking from sleep: forget that we have settled, so the next poll re-asserts.
    pub fn unsettle(&mut self) {
        self.settled = false;
    }
}

fn on_off(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

pub fn valid_saver_percent(p: u8) -> bool {
    SAVER_PERCENT_RANGE.contains(&p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ideapad_control_core::control::{extra_controls, ConservationMode, Control, FakeRunner, PowerProfile};
    use std::path::Path;

    const COND: &str = "sys/bus/platform/devices/VPC2004:00/conservation_mode";
    const BOOST: &str = "sys/devices/system/cpu/cpufreq/boost";
    const AC: &str = "sys/class/power_supply/ACAD/online";
    const CAP: &str = "sys/class/power_supply/BAT0/capacity";

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("ideapad-auto-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            for (f, v) in [
                (COND, "0\n"),
                (BOOST, "1\n"),
                (AC, "0\n"),
                ("sys/class/power_supply/ACAD/type", "Mains\n"),
                (CAP, "80\n"),
                ("sys/class/power_supply/BAT0/type", "Battery\n"),
            ] {
                fs::create_dir_all(p.join(f).parent().unwrap()).unwrap();
                fs::write(p.join(f), v).unwrap();
            }
            Tmp(p)
        }
        fn root(&self) -> &Path { &self.0 }
        fn state(&self) -> PathBuf { self.0.join("state/settings") }
        fn plug(&self, on: bool) { fs::write(self.0.join(AC), if on { "1\n" } else { "0\n" }).unwrap(); }
        fn charge(&self, pct: u8) { fs::write(self.0.join(CAP), format!("{pct}\n")).unwrap(); }
        fn read(&self, f: &str) -> String { fs::read_to_string(self.0.join(f)).unwrap().trim().to_string() }
        fn saved(&self) -> String { fs::read_to_string(self.state()).unwrap_or_default() }
    }
    impl Drop for Tmp {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }

    /// A service on the fake tree. `profile` is what the (fake) power-profiles-daemon starts at.
    fn svc(t: &Tmp, profile: &str) -> Service {
        // No charge-type here: the fake tree cannot emulate the kernel's bracketed `charge_types` format.
        let mut controls: Vec<Box<dyn Control>> =
            vec![Box::new(ConservationMode), Box::new(PowerProfile::new(Box::new(FakeRunner::new(profile))))];
        controls.extend(extra_controls().into_iter().filter(|c| c.id() == "cpu-boost"));
        Service::new(Sysfs::with_root(t.root()), controls, Some(t.state()))
    }

    fn profile_and_boost(s: &Service) -> (String, String) {
        (s.get("profile").unwrap(), s.get("cpu-boost").unwrap())
    }

    // ------------------------------------------------ detection

    #[test]
    fn charger_detection_counts_mains_and_usb_but_only_when_online() {
        let t = Tmp::new("detect");
        let fs = Sysfs::with_root(t.root());
        assert!(!plugged_in(&fs));
        t.plug(true);
        assert!(plugged_in(&fs));
        t.plug(false);
        let usb = "sys/class/power_supply/ucsi-source-psy-USBC000:001";
        fs::create_dir_all(t.root().join(usb)).unwrap();
        fs::write(t.root().join(usb).join("type"), "USB\n").unwrap();
        fs::write(t.root().join(usb).join("online"), "1\n").unwrap();
        assert!(plugged_in(&fs), "a USB-C charger counts");
        fs::write(t.root().join(usb).join("online"), "0\n").unwrap();
        assert!(!plugged_in(&fs));
    }

    #[test]
    fn battery_percent_reads_the_battery_and_ignores_garbage() {
        let t = Tmp::new("pct");
        let fs = Sysfs::with_root(t.root());
        assert_eq!(battery_percent(&fs), Some(80));
        fs::write(t.root().join(CAP), "oops\n").unwrap();
        assert_eq!(battery_percent(&fs), None);
    }

    // ------------------------------------------------ max (auto power mode)

    #[test]
    fn it_does_nothing_until_it_is_turned_on() {
        let t = Tmp::new("off");
        let mut s = svc(&t, "power-saver");
        t.plug(true);
        assert!(s.auto_poll().is_empty());
        assert_eq!(s.get("profile").unwrap(), "power-saver");
        assert!(!s.auto_status().active);
    }

    #[test]
    fn plugging_in_maxes_everything_and_unplugging_puts_back_exactly_what_was_there() {
        let t = Tmp::new("cycle");
        let mut s = svc(&t, "power-saver");
        s.set("cpu-boost", "off").unwrap();
        let saved_before = t.saved();
        s.auto_set_enabled(true);
        t.plug(true);
        let log = s.auto_poll();
        assert!(log.iter().any(|l| l.contains("saved your settings")), "{log:?}");
        assert_eq!(profile_and_boost(&s), ("performance".into(), "on".into()));
        assert!(s.auto_status().active);
        assert_eq!(t.saved(), saved_before, "the temporary maximum must never be saved as a preference");

        t.plug(false);
        let log = s.auto_poll();
        assert!(log.iter().any(|l| l.contains("putting your settings back")), "{log:?}");
        assert_eq!(profile_and_boost(&s), ("power-saver".into(), "off".into()));
        assert!(!s.auto_status().active);
        assert!(!fs::read_to_string(t.root().join("state/auto")).unwrap().contains("before."), "snapshot is forgotten");
        assert!(s.auto_poll().is_empty(), "nothing more to do until the next change");
    }

    #[test]
    fn conservation_mode_is_never_touched() {
        let t = Tmp::new("cons");
        let mut s = svc(&t, "balanced");
        s.set("conservation", "on").unwrap();
        s.auto_set_enabled(true);
        s.auto_set_saver(true, Some(50)).unwrap();
        for (plugged, pct) in [(true, 80), (false, 80), (false, 30), (true, 30), (false, 10)] {
            t.plug(plugged);
            t.charge(pct);
            s.auto_poll();
            assert_eq!(t.read(COND), "1", "plugged={plugged} pct={pct}");
        }
    }

    #[test]
    fn each_plug_in_takes_a_fresh_snapshot_so_changes_made_on_battery_are_kept() {
        let t = Tmp::new("fresh");
        let mut s = svc(&t, "balanced");
        s.auto_set_enabled(true);
        t.plug(true);
        s.auto_poll();
        t.plug(false);
        s.auto_poll();
        assert_eq!(s.get("profile").unwrap(), "balanced");
        s.set("profile", "power-saver").unwrap(); // the user changes their mind on battery
        t.plug(true);
        s.auto_poll();
        assert_eq!(s.get("profile").unwrap(), "performance");
        t.plug(false);
        s.auto_poll();
        assert_eq!(s.get("profile").unwrap(), "power-saver", "back to what it was just before this plug-in");
    }

    #[test]
    fn turning_it_on_while_already_plugged_in_applies_at_once_and_turning_it_off_restores() {
        let t = Tmp::new("late");
        t.plug(true);
        let mut s = svc(&t, "balanced");
        s.set("cpu-boost", "off").unwrap();
        s.auto_set_enabled(true);
        assert_eq!(profile_and_boost(&s), ("performance".into(), "on".into()));
        s.auto_set_enabled(false);
        assert_eq!(profile_and_boost(&s), ("balanced".into(), "off".into()));
        assert!(!s.auto_status().enabled && !s.auto_status().active);
    }

    // ------------------------------------------------ saver

    #[test]
    fn the_saver_starts_at_its_level_and_ends_only_with_some_margin_or_a_charger() {
        let t = Tmp::new("saver");
        let mut s = svc(&t, "balanced");
        s.auto_set_saver(true, Some(20)).unwrap();
        t.charge(21);
        assert!(s.auto_poll().is_empty(), "above the level: nothing happens");
        assert_eq!(profile_and_boost(&s), ("balanced".into(), "on".into()));
        t.charge(20);
        let log = s.auto_poll();
        assert!(log.iter().any(|l| l.contains("battery saver")), "{log:?}");
        assert_eq!(profile_and_boost(&s), ("power-saver".into(), "off".into()));
        assert!(s.auto_status().saver_active);
        assert_eq!(t.saved(), "", "the saver's values are never saved as a preference");
        t.charge(24); // reading jitters: must not flap
        assert!(s.auto_poll().is_empty());
        assert!(s.auto_status().saver_active);
        t.charge(25); // 5 points above its level
        s.auto_poll();
        assert!(!s.auto_status().saver_active);
        assert_eq!(profile_and_boost(&s), ("balanced".into(), "on".into()), "put back exactly");
    }

    #[test]
    fn plugging_in_ends_the_saver_and_unplugging_at_low_charge_brings_it_back() {
        let t = Tmp::new("saver-plug");
        let mut s = svc(&t, "balanced");
        s.auto_set_saver(true, Some(20)).unwrap();
        s.auto_set_enabled(true);
        t.charge(15);
        s.auto_poll();
        assert!(s.auto_status().saver_active);
        t.plug(true);
        let log = s.auto_poll();
        assert!(log.iter().any(|l| l.contains("changing mode")), "{log:?}");
        assert_eq!(profile_and_boost(&s), ("performance".into(), "on".into()));
        assert!(s.auto_status().active && !s.auto_status().saver_active);
        t.plug(false);
        s.auto_poll();
        assert!(s.auto_status().saver_active, "low charge again: the saver is back");
        assert_eq!(profile_and_boost(&s), ("power-saver".into(), "off".into()));
        t.charge(60);
        t.plug(true);
        s.auto_poll(); // max again, from the saver
        t.plug(false);
        s.auto_poll();
        assert_eq!(profile_and_boost(&s), ("balanced".into(), "on".into()), "the original settings survive every hand-over");
    }

    #[test]
    fn the_saver_ignores_an_unreadable_battery_and_a_bad_level_is_rejected() {
        let t = Tmp::new("saver-bad");
        let mut s = svc(&t, "balanced");
        assert!(s.auto_set_saver(true, Some(3)).is_err());
        assert!(s.auto_set_saver(true, Some(90)).is_err());
        s.auto_set_saver(true, Some(20)).unwrap();
        fs::write(t.root().join(CAP), "?\n").unwrap();
        assert!(s.auto_poll().is_empty(), "no reading, no action");
        assert_eq!(s.auto_status().saver_percent, 20);
        s.auto_set_saver(true, None).unwrap();
        assert_eq!(s.auto_status().saver_percent, 20, "no level given keeps the current one");
    }

    // ------------------------------------------------ restart and resume

    #[test]
    fn a_snapshot_survives_a_restart_and_is_restored_if_the_charger_is_gone() {
        let t = Tmp::new("restart-unplugged");
        {
            let mut s = svc(&t, "power-saver");
            s.auto_set_enabled(true);
            t.plug(true);
            s.auto_poll();
            assert_eq!(s.get("profile").unwrap(), "performance");
        } // daemon "stops" while plugged in
        t.plug(false); // charger removed while it was down
        let mut s = svc(&t, "performance"); // the fake power-profiles-daemon still says performance
        assert!(s.auto_status().enabled && s.auto_status().active, "state was reloaded from disk");
        let log = s.auto_poll();
        assert!(log.iter().any(|l| l.contains("putting your settings back")), "{log:?}");
        assert_eq!(s.get("profile").unwrap(), "power-saver");
    }

    #[test]
    fn a_snapshot_survives_a_restart_and_the_maximum_is_reapplied_if_still_plugged_in() {
        let t = Tmp::new("restart-plugged");
        {
            let mut s = svc(&t, "balanced");
            s.set("cpu-boost", "off").unwrap();
            s.auto_set_enabled(true);
            t.plug(true);
            s.auto_poll();
        }
        // Boot: saved settings (the user's own) are restored first, then the rules react.
        let mut s = svc(&t, "balanced");
        s.restore();
        assert_eq!(s.get("cpu-boost").unwrap(), "off", "the settings file holds the user's value, not the maximum");
        let log = s.auto_poll();
        assert!(log.iter().any(|l| l.contains("making sure")), "{log:?}");
        assert_eq!(s.get("cpu-boost").unwrap(), "on");
        t.plug(false);
        s.auto_poll();
        assert_eq!(profile_and_boost(&s), ("balanced".into(), "off".into()), "the original snapshot is what comes back");
    }

    #[test]
    fn a_saver_snapshot_is_remembered_as_a_saver_across_a_restart() {
        let t = Tmp::new("restart-saver");
        {
            let mut s = svc(&t, "balanced");
            s.auto_set_saver(true, Some(20)).unwrap();
            t.charge(10);
            s.auto_poll();
            assert!(s.auto_status().saver_active);
        }
        let s = svc(&t, "power-saver");
        assert!(s.auto_status().saver_active && !s.auto_status().active);
    }

    #[test]
    fn waking_from_sleep_restores_saved_settings_and_reasserts_the_active_mode() {
        let t = Tmp::new("resume");
        let mut s = svc(&t, "balanced");
        s.set("cpu-boost", "off").unwrap();
        s.auto_set_enabled(true);
        t.plug(true);
        s.auto_poll();
        assert_eq!(s.get("cpu-boost").unwrap(), "on");
        // While asleep the firmware resets boost.
        fs::write(t.root().join(BOOST), "0\n").unwrap();
        s.resume();
        assert_eq!(s.get("cpu-boost").unwrap(), "off", "saved setting applied again first");
        let log = s.auto_poll();
        assert!(log.iter().any(|l| l.contains("making sure")), "{log:?}");
        assert_eq!(profile_and_boost(&s), ("performance".into(), "on".into()), "then the mode on top of it");
        t.plug(false);
        s.auto_poll();
        assert_eq!(profile_and_boost(&s), ("balanced".into(), "off".into()));
    }

    #[test]
    fn waking_with_no_rules_active_just_restores_saved_settings() {
        let t = Tmp::new("resume-plain");
        let mut s = svc(&t, "balanced");
        s.set("cpu-boost", "off").unwrap();
        fs::write(t.root().join(BOOST), "1\n").unwrap(); // firmware reset it
        let results = s.resume();
        assert!(results.iter().any(|(id, r)| id == "cpu-boost" && r.as_ref().is_ok_and(|a| a.changed)));
        assert_eq!(s.get("cpu-boost").unwrap(), "off");
        assert!(s.auto_poll().is_empty());
    }

    // ------------------------------------------------ the file

    #[test]
    fn a_missing_or_garbled_auto_file_means_off_and_untrusted_ids_are_ignored() {
        let t = Tmp::new("garbled");
        assert!(!AutoPower::load(Some(t.root().join("nope/auto"))).status(false).enabled);
        let f = t.root().join("auto");
        fs::write(&f, "enabled=on\nsaver_threshold=999\nbefore.conservation=on\nbefore.profile=\nnonsense\nbefore.cpu-boost=off\n").unwrap();
        let a = AutoPower::load(Some(f));
        let st = a.status(false);
        assert!(st.enabled);
        assert_eq!(st.saver_percent, DEFAULT_SAVER_PERCENT, "an out-of-range level is ignored");
        assert_eq!(a.held.unwrap(), (Mode::Max, vec![("cpu-boost".to_string(), "off".to_string())]), "conservation and empty values are never trusted; no reason means max (a 0.1.1 file)");
    }
}
