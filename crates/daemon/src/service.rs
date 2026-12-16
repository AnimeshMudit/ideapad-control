//! Daemon logic, independent of D-Bus so it can be unit-tested directly.

use std::fs;
use std::io;
use std::path::PathBuf;
use ideapad_control_core::control::{Applied, Control, Error as ControlError, Plan};
use ideapad_control_core::Sysfs;
use crate::auto::{plugged_in, AutoPower, Status as AutoStatus};

#[derive(Debug)]
pub enum SvcError {
    UnknownControl(String),
    Control(ControlError),
}

impl std::fmt::Display for SvcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SvcError::UnknownControl(id) => write!(f, "unknown control '{id}'"),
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
        }
        Ok(applied)
    }

    /// Apply without remembering the value. Used by auto power mode, whose temporary maximum
    /// must never be mistaken for the user's own preference at the next boot.
    pub fn apply_unsaved(&self, id: &str, value: &str) -> Result<Applied, SvcError> {
        Ok(self.find(id)?.apply(&self.fs, value)?)
    }

    // ------------------------------------------------ auto power mode

    pub fn auto_status(&self) -> AutoStatus {
        AutoStatus { enabled: self.auto.enabled(), plugged: plugged_in(&self.fs), active: self.auto.active() }
    }

    /// Turn auto power mode on or off. Returns log lines describing what changed.
    pub fn auto_set_enabled(&mut self, on: bool) -> Vec<String> {
        let plugged = plugged_in(&self.fs);
        let mut auto = std::mem::take(&mut self.auto);
        let log = auto.set_enabled(self, on, plugged);
        self.auto = auto;
        log
    }

    /// Timer tick: reacts only when the charger was plugged or unplugged since last time.
    pub fn auto_poll(&mut self) -> Vec<String> {
        let plugged = plugged_in(&self.fs);
        let mut auto = std::mem::take(&mut self.auto);
        let log = auto.poll(self, plugged);
        self.auto = auto;
        log
    }

    /// Re-apply saved settings (boot, resume). Failures are reported, never fatal.
    pub fn restore(&mut self) -> Vec<(String, Result<Applied, SvcError>)> {
        let saved = self.load();
        saved
            .into_iter()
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

    #[test]
    fn missing_state_file_restores_nothing() {
        let t = Tmp::new("nostate");
        assert!(svc(&t).restore().is_empty());
    }
}
