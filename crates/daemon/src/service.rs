//! Daemon logic, independent of D-Bus so it can be unit-tested directly.

use std::fs;
use std::io;
use std::path::PathBuf;
use ideapad_control_core::control::{Applied, Control, Error as ControlError, Plan};
use ideapad_control_core::Sysfs;
use crate::auto::{plugged_in, valid_saver_percent, AutoPower, Input, Status as AutoStatus};

/// Controls that are the same hardware switch seen two ways (see `refresh_linked`).
const LINKED: &[&str] = &["conservation", "charge-type"];

#[derive(Debug)]
pub enum SvcError {
    UnknownControl(String),
    BadArgument(String),
    Control(ControlError),
}

impl std::fmt::Display for SvcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SvcError::UnknownControl(id) => write!(f, "unknown control '{id}'"),
            SvcError::BadArgument(m) => write!(f, "{m}"),
            SvcError::Control(e) => write!(f, "{e}"),
        }
    }
}

impl From<ControlError> for SvcError {
    fn from(e: ControlError) -> Self { SvcError::Control(e) }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlInfo {
    pub id: String,
    pub description: String,
    pub allowed: Vec<String>,
    pub current: String,
    pub supported: bool,
}

/// Owns the controls and the saved-settings file. Lives on the worker thread.
pub struct Service {
    fs: Sysfs,
    controls: Vec<Box<dyn Control>>,
    state_path: Option<PathBuf>,
    auto: AutoPower,
}

impl Service {
    pub fn new(fs: Sysfs, controls: Vec<Box<dyn Control>>, state_path: Option<PathBuf>) -> Self {
        let auto = AutoPower::load(state_path.as_ref().map(|p| p.with_file_name("auto")));
        Self { fs, controls, state_path, auto }
    }

    fn find(&self, id: &str) -> Result<&dyn Control, SvcError> {
        self.controls
            .iter()
            .find(|c| c.id() == id)
            .map(|c| c.as_ref())
            .ok_or_else(|| SvcError::UnknownControl(id.to_string()))
    }

    pub fn list(&self) -> Vec<ControlInfo> {
        self.controls
            .iter()
            .map(|c| {
                let supported = c.detect(&self.fs);
                ControlInfo {
                    id: c.id().into(),
                    description: c.describe().into(),
                    allowed: c.allowed().iter().map(|s| s.to_string()).collect(),
                    current: if supported { c.current(&self.fs).unwrap_or_default() } else { String::new() },
                    supported,
                }
            })
            .collect()
    }

    pub fn get(&self, id: &str) -> Result<String, SvcError> {
        let c = self.find(id)?;
        if !c.detect(&self.fs) {
            return Err(ControlError::Unsupported(c.id()).into());
        }
        Ok(c.current(&self.fs)?)
    }

    pub fn plan(&self, id: &str, value: &str) -> Result<Plan, SvcError> {
        Ok(self.find(id)?.plan(&self.fs, value)?)
    }

    /// Apply, then remember the setting so it survives reboot.
    /// A failed apply never touches the saved state.
    pub fn set(&mut self, id: &str, value: &str) -> Result<Applied, SvcError> {
        let control = self.find(id)?;
        let persist = control.persist();
        let applied = control.apply(&self.fs, value)?;
        if persist {
            if let Err(e) = self.save(id, &applied.current) {
                // The hardware change succeeded; losing persistence is not worth undoing it.
                eprintln!("ideapad-controld: could not save state: {e}");
            }
            self.refresh_linked(id);
        }
        Ok(applied)
    }

    /// Some controls are one switch seen two ways: on IdeaPads the "Long life" charge type *is*
    /// conservation mode. Changing one changes the other, so a saved value for the other would go
    /// stale, and replaying a stale one at boot could flip the real setting. After a change, bring
    /// the other's saved entry (only if it already has one) in line with what the hardware now says.
    fn refresh_linked(&self, changed: &str) {
        if !LINKED.contains(&changed) {
            return;
        }
        let saved = self.load();
        for other in LINKED.iter().filter(|o| **o != changed && saved.iter().any(|(k, _)| k == **o)) {
            let Ok(c) = self.find(other) else { continue };
            if !c.persist() || !c.detect(&self.fs) {
                continue;
            }
            if let Ok(now) = c.current(&self.fs) {
                if let Err(e) = self.save(other, &now) {
                    eprintln!("ideapad-controld: could not save state: {e}");
                }
            }
        }
    }

    /// Apply without remembering the value. Used by auto power mode, whose temporary maximum
    /// must never be mistaken for the user's own preference at the next boot.
    pub fn apply_unsaved(&self, id: &str, value: &str) -> Result<Applied, SvcError> {
        Ok(self.find(id)?.apply(&self.fs, value)?)
    }

    // ------------------------------------------------ automatic power rules

    pub fn auto_status(&self) -> AutoStatus {
        self.auto.status(plugged_in(&self.fs))
    }

    /// Turn auto power mode (maximum while plugged in) on or off. Returns log lines.
    pub fn auto_set_enabled(&mut self, on: bool) -> Vec<String> {
        let input = Input::read(&self.fs);
        let mut auto = std::mem::take(&mut self.auto);
        let log = auto.set_enabled(self, on, input);
        self.auto = auto;
        log
    }

    /// Turn the battery saver on or off, optionally changing its level. Returns log lines.
    pub fn auto_set_saver(&mut self, on: bool, percent: Option<u8>) -> Result<Vec<String>, SvcError> {
        if let Some(p) = percent {
            if !valid_saver_percent(p) {
                return Err(SvcError::BadArgument(format!("battery saver level must be 5..50 percent, got {p}")));
            }
        }
        let input = Input::read(&self.fs);
        let mut auto = std::mem::take(&mut self.auto);
        let log = auto.set_saver(self, on, percent, input);
        self.auto = auto;
        Ok(log)
    }

    /// Timer tick: acts only when the rules call for a different mode than the one in force.
    pub fn auto_poll(&mut self) -> Vec<String> {
        let input = Input::read(&self.fs);
        let mut auto = std::mem::take(&mut self.auto);
        let log = auto.poll(self, input);
        self.auto = auto;
        log
    }

    /// After waking from sleep: put the saved settings back (firmware can reset some across sleep),
    /// then let the automatic rules re-assert whichever mode is active.
    pub fn resume(&mut self) -> Vec<(String, Result<Applied, SvcError>)> {
        let results = self.restore();
        self.auto.unsettle();
        results
    }

    /// Re-apply saved settings (boot, resume). Failures are reported, never fatal.
    pub fn restore(&mut self) -> Vec<(String, Result<Applied, SvcError>)> {
        let saved = self.load();
        // When both halves of a linked pair were saved, the more specific one (the charge type)
        // already says what the other should be; writing both only flips the hardware back and forth.
        let skip_conservation = saved.iter().any(|(k, _)| k == "charge-type") && self.controls.iter().any(|c| c.id() == "charge-type");
        saved
            .into_iter()
            .filter(|(id, _)| !(skip_conservation && id == "conservation"))
            .filter(|(id, _)| self.controls.iter().any(|c| c.id() == id))
            .map(|(id, value)| {
                let r = self.find(&id).and_then(|c| c.apply(&self.fs, &value).map_err(Into::into));
                (id, r)
            })
            .collect()
    }

    // ------------------------------------------------ state file

    /// `id=value` per line. Unknown ids and malformed lines are ignored.
    fn load(&self) -> Vec<(String, String)> {
        let Some(p) = &self.state_path else { return Vec::new() };
        let Ok(text) = fs::read_to_string(p) else { return Vec::new() };
        text.lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect()
    }

    fn save(&self, id: &str, value: &str) -> io::Result<()> {
        let Some(p) = &self.state_path else { return Ok(()) };
        let mut all = self.load();
        match all.iter_mut().find(|(k, _)| k == id) {
            Some(slot) => slot.1 = value.to_string(),
            None => all.push((id.to_string(), value.to_string())),
        }
        let body: String = all.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
        if let Some(dir) = p.parent() {
            fs::create_dir_all(dir)?;
        }
        // Write-then-rename so a crash never leaves a half-written file.
        let tmp = p.with_extension("tmp");
        fs::write(&tmp, body)?;
        fs::rename(tmp, p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use ideapad_control_core::control::{ConservationMode, FakeRunner, PowerProfile};

    const COND: &str = "sys/bus/platform/devices/VPC2004:00/conservation_mode";

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("ideapad-controld-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(p.join("sys/bus/platform/devices/VPC2004:00")).unwrap();
            fs::write(p.join(COND), "0\n").unwrap();
            Tmp(p)
        }
        fn root(&self) -> &Path { &self.0 }
        fn state(&self) -> PathBuf { self.0.join("state/settings") }
        fn cond(&self) -> String { fs::read_to_string(self.0.join(COND)).unwrap().trim().to_string() }
    }
    impl Drop for Tmp {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }

    fn svc(t: &Tmp) -> Service {
        Service::new(
            Sysfs::with_root(t.root()),
            vec![Box::new(ConservationMode), Box::new(PowerProfile::new(Box::new(FakeRunner::new("balanced"))))],
            Some(t.state()),
        )
    }

    #[test]
    fn list_reports_current_values() {
        let t = Tmp::new("list");
        let l = svc(&t).list();
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].id.as_str(), l[0].current.as_str(), l[0].supported), ("conservation", "off", true));
        assert_eq!(l[1].current, "balanced");
    }

    #[test]
    fn unknown_control_is_an_error() {
        let t = Tmp::new("unk");
        assert!(matches!(svc(&t).get("fans"), Err(SvcError::UnknownControl(_))));
        assert!(matches!(svc(&t).set("fans", "max"), Err(SvcError::UnknownControl(_))));
    }

    #[test]
    fn set_applies_and_persists() {
        let t = Tmp::new("set");
        let mut s = svc(&t);
        s.set("conservation", "on").unwrap();
        assert_eq!(t.cond(), "1");
        assert_eq!(fs::read_to_string(t.state()).unwrap(), "conservation=on\n");
        s.set("profile", "performance").unwrap();
        assert_eq!(fs::read_to_string(t.state()).unwrap(), "conservation=on\nprofile=performance\n");
    }

    #[test]
    fn failed_set_does_not_touch_saved_state() {
        let t = Tmp::new("fail");
        let mut s = svc(&t);
        assert!(s.set("conservation", "banana").is_err());
        assert!(!t.state().exists());
        assert_eq!(t.cond(), "0");
    }

    #[test]
    fn restore_reapplies_saved_settings_and_skips_junk() {
        let t = Tmp::new("restore");
        fs::create_dir_all(t.state().parent().unwrap()).unwrap();
        fs::write(t.state(), "conservation=on\nfans=max\nnot a line\nprofile=turbo\n").unwrap();
        let mut s = svc(&t);
        let results = s.restore();
        // `fans` is unknown and skipped; `profile=turbo` is invalid and reported, not fatal.
        let ids: Vec<_> = results.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["conservation", "profile"]);
        assert!(results[0].1.is_ok());
        assert!(results[1].1.is_err());
        assert_eq!(t.cond(), "1");
    }

    #[test]
    fn non_persistent_controls_are_applied_but_never_saved() {
        use ideapad_control_core::control::extra_controls;
        let t = Tmp::new("nopersist");
        let kbd = "sys/class/leds/platform::kbd_backlight";
        fs::create_dir_all(t.root().join(kbd)).unwrap();
        fs::write(t.root().join(kbd).join("brightness"), "0\n").unwrap();
        fs::write(t.root().join(kbd).join("max_brightness"), "2\n").unwrap();
        fs::write(t.root().join("sys/bus/platform/devices/VPC2004:00/fn_lock"), "1\n").unwrap();
        let mut s = Service::new(Sysfs::with_root(t.root()), extra_controls(), Some(t.state()));

        s.set("kbd-backlight", "high").unwrap();
        assert_eq!(fs::read_to_string(t.root().join(kbd).join("brightness")).unwrap().trim(), "2");
        assert!(!t.state().exists(), "the Fn key owns the backlight; it must not be saved");

        s.set("fn-lock", "off").unwrap();
        assert_eq!(fs::read_to_string(t.state()).unwrap(), "fn-lock=off\n", "ordinary controls are saved");
    }

    // ---- linked controls: on IdeaPads "Long life" charge type is conservation mode

    /// A stand-in for the charge-type control that behaves like the kernel's: choosing long-life
    /// turns conservation on, anything else turns it off.
    struct LinkedCharge;
    const CHG: &str = "sys/class/power_supply/BAT0/fake_charge_type";
    impl Control for LinkedCharge {
        fn id(&self) -> &'static str { "charge-type" }
        fn describe(&self) -> &'static str { "linked fake" }
        fn allowed(&self) -> &'static [&'static str] { &["fast", "standard", "long-life"] }
        fn detect(&self, fs: &Sysfs) -> bool { fs.exists(&format!("/{CHG}")) }
        fn current(&self, fs: &Sysfs) -> Result<String, ControlError> {
            // Like the kernel: conservation on *is* long-life, whatever was chosen before.
            if fs.read(&format!("/{COND}")).as_deref() == Some("1") {
                return Ok("long-life".into());
            }
            let chosen = fs.read(&format!("/{CHG}")).unwrap_or_default();
            Ok(if chosen == "long-life" { "fast".into() } else { chosen })
        }
        fn parse(&self, input: &str) -> Result<String, ControlError> { Ok(input.to_string()) }
        fn via(&self) -> String { "fake".into() }
        fn write(&self, fs: &Sysfs, canonical: &str) -> Result<(), ControlError> {
            fs.write(&format!("/{CHG}"), canonical).unwrap();
            fs.write(&format!("/{COND}"), if canonical == "long-life" { "1" } else { "0" }).unwrap();
            Ok(())
        }
    }

    fn linked_svc(t: &Tmp) -> Service {
        fs::create_dir_all(t.root().join(CHG).parent().unwrap()).unwrap();
        fs::write(t.root().join(CHG), "fast\n").unwrap();
        Service::new(
            Sysfs::with_root(t.root()),
            vec![Box::new(ConservationMode), Box::new(LinkedCharge), Box::new(PowerProfile::new(Box::new(FakeRunner::new("balanced"))))],
            Some(t.state()),
        )
    }

    #[test]
    fn restoring_a_stale_conservation_entry_never_turns_conservation_on() {
        let t = Tmp::new("stale");
        let mut s = linked_svc(&t);
        // The state a real machine ended up with: conservation saved "on" long ago, charge type later set to fast.
        fs::create_dir_all(t.state().parent().unwrap()).unwrap();
        fs::write(t.state(), "conservation=on\ncharge-type=fast\n").unwrap();
        let results = s.restore();
        assert_eq!(t.cond(), "0", "conservation must end off");
        assert!(results.iter().all(|(id, _)| id != "conservation"), "the redundant write is skipped, so the hardware never flips: {:?}", results.iter().map(|r| &r.0).collect::<Vec<_>>());
        // Reversed file order used to end with conservation ON.
        fs::write(t.state(), "charge-type=fast\nconservation=on\n").unwrap();
        s.restore();
        assert_eq!(t.cond(), "0");
    }

    #[test]
    fn a_lone_conservation_entry_is_still_restored() {
        let t = Tmp::new("lone");
        let mut s = linked_svc(&t);
        fs::create_dir_all(t.state().parent().unwrap()).unwrap();
        fs::write(t.state(), "conservation=on\n").unwrap();
        s.restore();
        assert_eq!(t.cond(), "1", "the user's own conservation choice is honoured when nothing contradicts it");
    }

    #[test]
    fn changing_the_charge_type_keeps_an_existing_conservation_entry_truthful() {
        let t = Tmp::new("linked-a");
        let mut s = linked_svc(&t);
        s.set("conservation", "on").unwrap();
        s.set("charge-type", "fast").unwrap();
        assert_eq!(fs::read_to_string(t.state()).unwrap(), "conservation=off\ncharge-type=fast\n");
    }

    #[test]
    fn changing_conservation_keeps_an_existing_charge_type_entry_truthful() {
        let t = Tmp::new("linked-b");
        let mut s = linked_svc(&t);
        s.set("charge-type", "fast").unwrap();
        s.set("conservation", "on").unwrap();
        assert_eq!(fs::read_to_string(t.state()).unwrap(), "charge-type=long-life\nconservation=on\n");
    }

    #[test]
    fn a_linked_entry_is_never_created_for_a_setting_the_user_did_not_touch() {
        let t = Tmp::new("linked-c");
        let mut s = linked_svc(&t);
        s.set("charge-type", "standard").unwrap();
        assert_eq!(fs::read_to_string(t.state()).unwrap(), "charge-type=standard\n", "conservation is not saved on its behalf");
    }

    #[test]
    fn missing_state_file_restores_nothing() {
        let t = Tmp::new("nostate");
        assert!(svc(&t).restore().is_empty());
    }
}
