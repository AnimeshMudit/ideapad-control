//! Auto power mode: while the charger is plugged in, run everything flat out; when it is
//! unplugged, put back exactly what was set before the plug-in.
//!
//! * Plugging in first saves the current value of every setting it is about to change (the
//!   "before" snapshot, written to disk), then applies the maximum values. Those changes are
//!   deliberately **not** written to the saved-settings file, so a reboot never mistakes
//!   "maxed because plugged in" for the user's own preference.
//! * Unplugging puts the snapshot back (and saves it, so the settings file agrees) and forgets it.
//! * The snapshot survives a crash or reboot: on startup it is restored if the charger is gone,
//!   and the maximum is re-applied if it is still there.
//! * Conservation mode is never touched. Disabling the feature while plugged in also puts
//!   the snapshot back.
//!
//! The file `auto` (next to the saved settings) holds `enabled=on|off` and, while active,
//! one `before.<control>=<value>` line per saved setting.

use crate::service::{Service, SvcError};
use ideapad_control_core::control::Error as ControlError;
use ideapad_control_core::Sysfs;
use std::fs;
use std::path::PathBuf;

/// "Everything to the max", in the order it is applied. Boost goes first because
/// power-profiles-daemon cannot switch to the performance profile while boost is off.
const MAX: &[(&str, &str)] = &[("cpu-boost", "on"), ("profile", "performance"), ("charge-type", "fast")];

/// The order a snapshot is put back in. Boost goes last, after the profile no longer needs it.
const RESTORE_ORDER: &[&str] = &["charge-type", "profile", "cpu-boost"];

const SUPPLIES: &str = "/sys/class/power_supply";

/// Is any external power source (the charger, or a USB-C one) supplying the laptop?
pub fn plugged_in(fs: &Sysfs) -> bool {
    fs.list(SUPPLIES).iter().any(|name| {
        let base = format!("{SUPPLIES}/{name}");
        let kind = fs.read(&format!("{base}/type")).unwrap_or_default();
        (kind == "Mains" || kind.starts_with("USB")) && fs.read(&format!("{base}/online")).as_deref() == Some("1")
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub enabled: bool,
    pub plugged: bool,
    /// The maximum is applied right now and a snapshot is being held.
    pub active: bool,
}

#[derive(Default)]
pub struct AutoPower {
    enabled: bool,
    before: Option<Vec<(String, String)>>,
    path: Option<PathBuf>,
    /// The last charger state acted on; `None` until the first poll after startup.
    seen: Option<bool>,
}

impl AutoPower {
    pub fn load(path: Option<PathBuf>) -> Self {
        let mut a = AutoPower { path, ..Default::default() };
        let Some(text) = a.path.as_ref().and_then(|p| fs::read_to_string(p).ok()) else { return a };
        let mut before = Vec::new();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            if k == "enabled" {
                a.enabled = v == "on";
            } else if let Some(id) = k.strip_prefix("before.") {
                // Only values we would ever have snapshotted are trusted.
                if MAX.iter().any(|(m, _)| *m == id) && !v.is_empty() {
                    before.push((id.to_string(), v.to_string()));
                }
            }
        }
        if !before.is_empty() {
            a.before = Some(before);
        }
        a
    }

    fn save(&self) {
        let Some(p) = &self.path else { return };
        let mut body = format!("enabled={}\n", if self.enabled { "on" } else { "off" });
        for (id, v) in self.before.iter().flatten() {
            body.push_str(&format!("before.{id}={v}\n"));
        }
        if let Some(dir) = p.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let tmp = p.with_extension("tmp");
        if let Err(e) = fs::write(&tmp, body).and_then(|_| fs::rename(&tmp, p)) {
            eprintln!("ideapad-controld: auto: could not save {}: {e}", p.display());
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn active(&self) -> bool {
        self.before.is_some()
    }

    /// Bring the settings in line with the charger state. Returns log lines.
    pub fn sync(&mut self, svc: &mut Service, plugged: bool) -> Vec<String> {
        self.seen = Some(plugged);
        let mut log = Vec::new();

        if self.enabled && plugged {
            if self.before.is_none() {
                let snapshot: Vec<_> =
                    MAX.iter().filter_map(|(id, _)| svc.get(id).ok().map(|v| (id.to_string(), v))).collect();
                self.before = Some(snapshot);
                self.save(); // before touching anything, so a crash cannot lose it
                log.push("plugged in: saved your settings, switching to maximum performance".to_string());
            } else {
                log.push("plugged in: making sure maximum performance is applied".to_string());
            }
            for (id, value) in MAX {
                match svc.apply_unsaved(id, value) {
                    Ok(a) if a.changed => log.push(format!("{id}: {} -> {}", a.previous, a.current)),
                    Ok(_) => {}
                    Err(SvcError::Control(ControlError::Unsupported(_))) => {}
                    Err(e) => log.push(format!("could not set {id} to {value}: {e}")),
                }
            }
        } else if let Some(before) = self.before.take() {
            log.push(if plugged { "turned off: putting your settings back".into() } else { "unplugged: putting your settings back".to_string() });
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
        log
    }

    /// Turn the feature on or off (and remember that across restarts). Returns log lines.
    pub fn set_enabled(&mut self, svc: &mut Service, on: bool, plugged: bool) -> Vec<String> {
        self.enabled = on;
        self.save();
        self.sync(svc, plugged)
    }

    /// Called on a timer: acts only when the charger state differs from the last one acted on.
    pub fn poll(&mut self, svc: &mut Service, plugged: bool) -> Vec<String> {
        if self.seen == Some(plugged) {
            return Vec::new();
        }
        self.sync(svc, plugged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ideapad_control_core::control::{extra_controls, ConservationMode, Control, FakeRunner, PowerProfile};
    use std::path::Path;

    const COND: &str = "sys/bus/platform/devices/VPC2004:00/conservation_mode";
    const BOOST: &str = "sys/devices/system/cpu/cpufreq/boost";
    const AC: &str = "sys/class/power_supply/ACAD/online";

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("ideapad-auto-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            for (f, v) in [(COND, "0\n"), (BOOST, "1\n"), (AC, "0\n"), ("sys/class/power_supply/ACAD/type", "Mains\n")] {
                fs::create_dir_all(p.join(f).parent().unwrap()).unwrap();
                fs::write(p.join(f), v).unwrap();
            }
            Tmp(p)
        }
        fn root(&self) -> &Path { &self.0 }
        fn state(&self) -> PathBuf { self.0.join("state/settings") }
        fn plug(&self, on: bool) { fs::write(self.0.join(AC), if on { "1\n" } else { "0\n" }).unwrap(); }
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
        fs::create_dir_all(t.root().join("sys/class/power_supply/BAT0")).unwrap();
        fs::write(t.root().join("sys/class/power_supply/BAT0/type"), "Battery\n").unwrap();
        fs::write(t.root().join(usb).join("online"), "0\n").unwrap();
        assert!(!plugged_in(&fs));
    }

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
        assert!(saved_before.contains("cpu-boost=off"));

        s.auto_set_enabled(true);
        t.plug(true);
        let log = s.auto_poll();
        assert!(log.iter().any(|l| l.contains("saved your settings")), "{log:?}");
        assert_eq!(s.get("profile").unwrap(), "performance");
        assert_eq!(s.get("cpu-boost").unwrap(), "on");
        assert!(s.auto_status().active);
        assert_eq!(t.saved(), saved_before, "the temporary maximum must never be saved as a preference");

        t.plug(false);
        let log = s.auto_poll();
        assert!(log.iter().any(|l| l.contains("putting your settings back")), "{log:?}");
        assert_eq!(s.get("profile").unwrap(), "power-saver");
        assert_eq!(s.get("cpu-boost").unwrap(), "off");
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
        t.plug(true);
        s.auto_poll();
        assert_eq!(t.read(COND), "1");
        t.plug(false);
        s.auto_poll();
        assert_eq!(t.read(COND), "1");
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
        assert_eq!(s.get("profile").unwrap(), "performance");
        assert_eq!(s.get("cpu-boost").unwrap(), "on");
        s.auto_set_enabled(false);
        assert_eq!(s.get("profile").unwrap(), "balanced");
        assert_eq!(s.get("cpu-boost").unwrap(), "off");
        assert!(!s.auto_status().enabled && !s.auto_status().active);
    }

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
        assert!(log.iter().any(|l| l.contains("unplugged")), "{log:?}");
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
        // Boot: saved settings (the user's own) are restored first, then auto mode reacts.
        let mut s = svc(&t, "balanced");
        s.restore();
        assert_eq!(s.get("cpu-boost").unwrap(), "off", "the settings file holds the user's value, not the maximum");
        let log = s.auto_poll();
        assert!(log.iter().any(|l| l.contains("making sure")), "{log:?}");
        assert_eq!(s.get("cpu-boost").unwrap(), "on");
        // ...and the original snapshot (not the maxed values) is still what gets restored.
        t.plug(false);
        s.auto_poll();
        assert_eq!(s.get("cpu-boost").unwrap(), "off");
        assert_eq!(s.get("profile").unwrap(), "balanced");
    }

    #[test]
    fn a_missing_or_garbled_auto_file_means_off_and_untrusted_ids_are_ignored() {
        let t = Tmp::new("garbled");
        assert!(!AutoPower::load(Some(t.root().join("nope/auto"))).enabled());
        let f = t.root().join("auto");
        fs::write(&f, "enabled=on\nbefore.conservation=on\nbefore.profile=\nnonsense\nbefore.cpu-boost=off\n").unwrap();
        let a = AutoPower::load(Some(f));
        assert!(a.enabled());
        assert_eq!(a.before.unwrap(), vec![("cpu-boost".to_string(), "off".to_string())], "conservation and empty values are never trusted");
    }
}
