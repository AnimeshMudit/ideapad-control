//! Daemon logic, independent of D-Bus so it can be unit-tested directly.

use std::fs;
use std::io;
use std::path::PathBuf;
use ideapad_control_core::control::{Applied, Control, Error as ControlError, Plan};
use ideapad_control_core::Sysfs;
use crate::presets::Store as PresetStore;
use ideapad_control_core::presets::{order_steps, Preset};
use crate::auto::{plugged_in, valid_saver_percent, AutoPower, Input, Status as AutoStatus};

/// Controls that are the same hardware switch seen two ways (see `refresh_linked`).
const LINKED: &[&str] = &["conservation", "charge-type"];

#[derive(Debug)]
pub enum SvcError {
    UnknownControl(String),
    BadArgument(String),
    /// An operation that was understood but did not work out (not a problem with the arguments).
    Failed(String),
    Control(ControlError),
}

impl std::fmt::Display for SvcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SvcError::UnknownControl(id) => write!(f, "unknown control '{id}'"),
            SvcError::BadArgument(m) | SvcError::Failed(m) => write!(f, "{m}"),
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
    presets: PresetStore,
}

/// What applying a preset did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PresetOutcome {
    /// `(control, previous, current)` for every setting that changed.
    pub changed: Vec<(String, String, String)>,
    /// Settings this laptop cannot do, with the reason; they are left out, not an error.
    pub skipped: Vec<String>,
    /// How many settings were already as the preset wants them.
    pub unchanged: u32,
}

impl Service {
    pub fn new(fs: Sysfs, controls: Vec<Box<dyn Control>>, state_path: Option<PathBuf>) -> Self {
        let auto = AutoPower::load(state_path.as_ref().map(|p| p.with_file_name("auto")));
        let presets = PresetStore::load(state_path.as_ref().map(|p| p.with_file_name("presets")));
        Self { fs, controls, state_path, auto, presets }
    }

    pub fn presets(&self) -> Vec<Preset> {
        self.presets.all()
    }

    pub fn preset_save(&mut self, name: &str, steps: &[(String, String)]) -> Result<Preset, SvcError> {
        self.presets.save(name, steps).map_err(SvcError::BadArgument)
    }

    pub fn preset_delete(&mut self, name: &str) -> Result<(), SvcError> {
        self.presets.delete(name).map_err(SvcError::BadArgument)
    }

    /// Apply every step of a preset that this laptop supports and that is not already in place,
    /// in a safe order, each one verified and remembered like any other change. A step that fails
    /// stops the preset: the ones before it stay applied and the error says which.
    pub fn preset_apply(&mut self, name: &str) -> Result<PresetOutcome, SvcError> {
        let preset = self.presets.find(name).ok_or_else(|| SvcError::BadArgument(format!("no preset named '{}'", name.trim())))?;
        let mut out = PresetOutcome::default();
        let mut todo: Vec<(String, String)> = Vec::new();
        for (id, value) in &preset.steps {
            let Ok(c) = self.find(id) else {
                out.skipped.push(format!("{id} (not a setting in this version)"));
                continue;
            };
            if !c.detect(&self.fs) {
                out.skipped.push(format!("{id} (not available on this laptop)"));
            } else if c.current(&self.fs).is_ok_and(|cur| cur == *value) {
                out.unchanged += 1;
            } else {
                todo.push((id.clone(), value.clone()));
            }
        }
        order_steps(&mut todo);
        for (id, value) in todo {
            match self.set(&id, &value) {
                Ok(a) if a.changed => out.changed.push((id, a.previous, a.current)),
                Ok(_) => out.unchanged += 1,
                Err(e) => {
                    let done: Vec<&str> = out.changed.iter().map(|c| c.0.as_str()).collect();
                    let tail = if done.is_empty() { String::new() } else { format!("; already applied and kept: {}", done.join(", ")) };
                    return Err(SvcError::Failed(format!("{}: {id}: {e}{tail}", preset.name)));
                }
            }
        }
        Ok(out)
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

    const BOOST: &str = "sys/devices/system/cpu/cpufreq/boost";

    /// Conservation, profile and the extra controls; cpu-boost exists only if the test creates its file.
    fn svc_all(t: &Tmp) -> Service {
        let mut controls: Vec<Box<dyn Control>> = vec![Box::new(ConservationMode), Box::new(PowerProfile::new(Box::new(FakeRunner::new("balanced"))))];
        controls.extend(ideapad_control_core::control::extra_controls());
        Service::new(Sysfs::with_root(t.root()), controls, Some(t.state()))
    }

    fn add_boost(t: &Tmp, v: &str) {
        fs::create_dir_all(t.root().join("sys/devices/system/cpu/cpufreq")).unwrap();
        fs::write(t.root().join(BOOST), format!("{v}\n")).unwrap();
    }

    fn boost(t: &Tmp) -> String {
        fs::read_to_string(t.root().join(BOOST)).unwrap().trim().to_string()
    }

    fn steps(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn applying_a_preset_changes_what_differs_and_remembers_it() {
        let t = Tmp::new("preset-apply");
        add_boost(&t, "0");
        let mut s = svc_all(&t);
        s.preset_save("Mine", &steps(&[("profile", "performance"), ("cpu-boost", "on"), ("conservation", "off")])).unwrap();
        let o = s.preset_apply("mine").unwrap();
        assert_eq!(o.changed, [("cpu-boost".to_string(), "off".to_string(), "on".to_string()), ("profile".to_string(), "balanced".to_string(), "performance".to_string())], "boost goes first");
        assert_eq!((o.unchanged, o.skipped.len()), (1, 0), "conservation was already off");
        assert_eq!(boost(&t), "1");
        let saved = fs::read_to_string(t.state()).unwrap();
        assert!(saved.contains("profile=performance") && saved.contains("cpu-boost=on"), "{saved}");
        let again = s.preset_apply("Mine").unwrap();
        assert!(again.changed.is_empty() && again.unchanged == 3, "applying twice changes nothing");
    }

    #[test]
    fn leaving_power_saver_needs_boost_on_first_even_if_the_preset_lists_it_last() {
        let t = Tmp::new("preset-order");
        add_boost(&t, "0");
        let mut s = svc_all(&t);
        s.preset_save("Back", &steps(&[("profile", "balanced"), ("cpu-boost", "on")])).unwrap();
        let o = s.preset_apply("Back").unwrap();
        assert_eq!(o.changed.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), ["cpu-boost"], "profile was already balanced");
    }

    #[test]
    fn settings_this_laptop_lacks_are_skipped_not_fatal() {
        let t = Tmp::new("preset-skip");
        let mut s = svc_all(&t); // no cpu-boost file, no keyboard backlight
        s.preset_save("Travel", &steps(&[("profile", "power-saver"), ("cpu-boost", "off"), ("kbd-backlight", "off")])).unwrap();
        let o = s.preset_apply("Travel").unwrap();
        assert_eq!(o.changed.len(), 1);
        assert_eq!(o.changed[0].0, "profile");
        assert_eq!(o.skipped.len(), 2, "{:?}", o.skipped);
        assert!(o.skipped[0].starts_with("cpu-boost") && o.skipped[0].contains("not available"));
    }

    #[test]
    fn a_failing_step_stops_the_preset_and_names_what_stays_applied() {
        let t = Tmp::new("preset-fail");
        add_boost(&t, "0");
        let mut s = svc_all(&t);
        s.preset_save("Two", &steps(&[("cpu-boost", "on"), ("conservation", "on")])).unwrap();
        // Make the conservation write fail: replace its file with a directory.
        fs::remove_file(t.root().join(COND)).unwrap();
        fs::create_dir_all(t.root().join(COND)).unwrap();
        let e = s.preset_apply("Two").unwrap_err();
        let msg = e.to_string();
        assert!(matches!(e, SvcError::Failed(_)), "{msg}");
        assert!(msg.starts_with("Two: conservation: "), "names the preset and the step that failed: {msg}");
        assert!(msg.ends_with("already applied and kept: cpu-boost"), "says what stays applied: {msg}");
        assert_eq!(boost(&t), "1", "the step before the failure really did stay applied");
    }

    #[test]
    fn unknown_presets_and_builtin_names_are_refused() {
        let t = Tmp::new("preset-names");
        let mut s = svc(&t);
        assert!(matches!(s.preset_apply("nope"), Err(SvcError::BadArgument(_))));
        assert!(matches!(s.preset_save("Docked at desk", &steps(&[("profile", "balanced")])), Err(SvcError::BadArgument(_))));
        assert!(matches!(s.preset_delete("Travel / Max runtime"), Err(SvcError::BadArgument(_))));
        assert_eq!(s.presets().len(), 3);
    }

    #[test]
    fn a_builtin_preset_applies_through_the_same_path() {
        let t = Tmp::new("preset-builtin");
        add_boost(&t, "1");
        let mut s = svc_all(&t);
        let o = s.preset_apply("Travel / Max runtime").unwrap();
        assert_eq!(boost(&t), "0");
        assert_eq!(o.changed.last().map(|c| c.0.as_str()), Some("cpu-boost"), "boost off goes last");
        assert!(o.skipped.iter().any(|m| m.starts_with("kbd-backlight")));
    }

    #[test]
    fn presets_never_touch_conservation_unless_they_say_so() {
        let t = Tmp::new("preset-conservation");
        add_boost(&t, "0");
        let mut s = svc_all(&t);
        for name in ["Travel / Max runtime", "Heavy build / Compute"] {
            s.preset_apply(name).unwrap();
        }
        assert_eq!(t.cond(), "0", "only the Docked preset turns conservation on");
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
