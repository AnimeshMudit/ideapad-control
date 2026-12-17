use super::*;
use crate::testutil::{put, Dir};
use std::cell::RefCell;
use std::fs;
use std::rc::Rc;

const COND: &str = "/sys/bus/platform/devices/VPC2004:00/conservation_mode";

fn tree(value: &str) -> Dir {
    let d = Dir::new();
    put(d.path(), COND, value);
    d
}

fn file(d: &Dir) -> String {
    fs::read_to_string(d.path().join(COND.trim_start_matches('/'))).unwrap()
}

// ------------------------------------------------------ conservation

#[test]
fn conservation_parse_accepts_aliases_and_rejects_garbage() {
    let c = ConservationMode;
    assert_eq!(c.parse("ON").unwrap(), "on");
    assert_eq!(c.parse(" 0 ").unwrap(), "off");
    assert!(matches!(c.parse("maybe"), Err(Error::Invalid { .. })));
    assert!(matches!(c.parse("1; rm -rf /"), Err(Error::Invalid { .. })));
}

#[test]
fn conservation_apply_writes_and_reports_previous() {
    let d = tree("0\n");
    let fs = Sysfs::with_root(d.path());
    let a = ConservationMode.apply(&fs, "on").unwrap();
    assert_eq!(a, Applied { previous: "off".into(), current: "on".into(), changed: true });
    assert_eq!(file(&d).trim(), "1");
}

#[test]
fn conservation_same_value_writes_nothing() {
    let d = tree("1\n");
    let a = ConservationMode.apply(&Sysfs::with_root(d.path()), "on").unwrap();
    assert!(!a.changed);
    assert_eq!(file(&d), "1\n", "file must be untouched, newline included");
}

#[test]
fn conservation_dry_run_plan_does_not_write() {
    let d = tree("0\n");
    let p = ConservationMode.plan(&Sysfs::with_root(d.path()), "on").unwrap();
    assert_eq!((p.from.as_str(), p.to.as_str()), ("off", "on"));
    assert_eq!(file(&d), "0\n");
}

#[test]
fn conservation_unsupported_when_file_missing() {
    let d = Dir::new();
    let r = ConservationMode.apply(&Sysfs::with_root(d.path()), "on");
    assert!(matches!(r, Err(Error::Unsupported("conservation"))));
}

#[test]
fn conservation_refuses_unexpected_current_value() {
    let d = tree("7\n");
    let r = ConservationMode.apply(&Sysfs::with_root(d.path()), "on");
    assert!(matches!(r, Err(Error::Io(_))));
    assert_eq!(file(&d), "7\n", "must not write over a state it doesn't understand");
}

#[test]
fn permission_denied_maps_to_permission_error() {
    let e = map_io("/x", io::Error::from(io::ErrorKind::PermissionDenied));
    assert!(matches!(e, Error::Permission(_)));
    assert!(e.to_string().contains("ideapad-controld service"), "{e}");
    assert!(!e.to_string().contains("Phase 3"), "no stale project-plan wording in a user-facing message");
}

// ----------------------------------------------------------- profile

/// Fake `powerprofilesctl` with a shared state and call log.
struct Mock {
    state: Rc<RefCell<String>>,
    log: Rc<RefCell<Vec<String>>>,
    /// On the first `set`, land on this value instead (simulates a daemon override).
    redirect_first: RefCell<Option<String>>,
    fail_get: bool,
    fail_set: bool,
}

impl Runner for Mock {
    fn run(&self, program: &str, args: &[&str]) -> Result<String, String> {
        self.log.borrow_mut().push(format!("{program} {}", args.join(" ")));
        match args {
            ["get"] if self.fail_get => Err("daemon not running".into()),
            ["get"] => Ok(self.state.borrow().clone()),
            ["set", p] if self.fail_set => Err(format!("refused {p}")),
            ["set", p] => {
                let landed = self.redirect_first.borrow_mut().take().unwrap_or_else(|| p.to_string());
                *self.state.borrow_mut() = landed;
                Ok(String::new())
            }
            other => Err(format!("unexpected args {other:?}")),
        }
    }
}

type Shared = (Rc<RefCell<String>>, Rc<RefCell<Vec<String>>>);

fn profile(start: &str, redirect: Option<&str>, fail_get: bool, fail_set: bool) -> (PowerProfile, Shared) {
    let state = Rc::new(RefCell::new(start.to_string()));
    let log = Rc::new(RefCell::new(Vec::new()));
    let m = Mock {
        state: state.clone(),
        log: log.clone(),
        redirect_first: RefCell::new(redirect.map(String::from)),
        fail_get,
        fail_set,
    };
    (PowerProfile::new(Box::new(m)), (state, log))
}

#[test]
fn profile_aliases_map_to_canonical_names() {
    let (p, _) = profile("balanced", None, false, false);
    assert_eq!(p.parse("low-power").unwrap(), "power-saver");
    assert_eq!(p.parse("PERF").unwrap(), "performance");
    assert!(p.parse("turbo").is_err());
}

#[test]
fn profile_apply_sets_canonical_value() {
    let (p, (state, log)) = profile("power-saver", None, false, false);
    let fs = Sysfs::with_root("/nonexistent");
    let a = p.apply(&fs, "performance").unwrap();
    assert_eq!(a.previous, "power-saver");
    assert_eq!(*state.borrow(), "performance");
    assert!(log.borrow().contains(&"powerprofilesctl set performance".to_string()));
}

#[test]
fn profile_invalid_input_never_reaches_the_runner() {
    let (p, (_, log)) = profile("balanced", None, false, false);
    assert!(p.apply(&Sysfs::with_root("/nonexistent"), "balanced; reboot").is_err());
    assert!(log.borrow().is_empty());
}

#[test]
fn profile_verify_failure_restores_previous() {
    // Ask for performance, but the daemon lands on "balanced" instead.
    let (p, (state, _)) = profile("power-saver", Some("balanced"), false, false);
    let r = p.apply(&Sysfs::with_root("/nonexistent"), "performance");
    match r {
        Err(Error::Verify { expected, actual, restored }) => {
            assert_eq!((expected.as_str(), actual.as_str()), ("performance", "balanced"));
            assert!(restored);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(*state.borrow(), "power-saver", "rolled back");
}

#[test]
fn profile_unsupported_when_daemon_absent() {
    let (p, (_, log)) = profile("balanced", None, true, false);
    assert!(matches!(p.apply(&Sysfs::with_root("/nonexistent"), "balanced"), Err(Error::Unsupported("profile"))));
    assert!(!log.borrow().iter().any(|l| l.contains("set")));
}

#[test]
fn profile_set_failure_surfaces_backend_error_and_state_is_unchanged() {
    let (p, (state, _)) = profile("balanced", None, false, true);
    let r = p.apply(&Sysfs::with_root("/nonexistent"), "performance");
    assert!(matches!(r, Err(Error::Backend(_))));
    assert_eq!(*state.borrow(), "balanced");
}

#[test]
fn registry_exposes_all_controls() {
    let ids: Vec<_> = all_controls().iter().map(|c| c.id()).collect();
    assert_eq!(ids, ["conservation", "profile", "charge-type", "cpu-boost", "kbd-backlight", "fn-lock", "usb-charging"]);
    assert!(find_control("nope").is_none());
}

// ------------------------------------------------------ extra controls

const BAT_CT: &str = "/sys/class/power_supply/BAT0/charge_types";
const KBD: &str = "/sys/class/leds/platform::kbd_backlight";
const USBCHG: &str = "/sys/bus/platform/devices/VPC2004:00/usb_charging";
const FNLOCK: &str = "/sys/bus/platform/devices/VPC2004:00/fn_lock";
const BOOST: &str = "/sys/devices/system/cpu/cpufreq/boost";

fn extras() -> Dir {
    let d = Dir::new();
    let r = d.path();
    put(r, "/sys/class/power_supply/BAT0/type", "Battery\n");
    put(r, BAT_CT, "[Fast] Standard Long_Life\n");
    put(r, "/sys/class/power_supply/ACAD/type", "Mains\n");
    put(r, &format!("{KBD}/brightness"), "0\n");
    put(r, &format!("{KBD}/max_brightness"), "2\n");
    put(r, FNLOCK, "1\n");
    put(r, USBCHG, "1\n");
    put(r, BOOST, "1\n");
    d
}

fn read(d: &Dir, p: &str) -> String {
    fs::read_to_string(d.path().join(p.trim_start_matches('/'))).unwrap()
}

#[test]
fn charge_type_current_reads_the_bracketed_option() {
    let d = extras();
    let fs = Sysfs::with_root(d.path());
    assert_eq!(more::BatteryChargeType.current(&fs).unwrap(), "fast");
    put(d.path(), BAT_CT, "Fast Standard [Long_Life]\n");
    assert_eq!(more::BatteryChargeType.current(&fs).unwrap(), "long-life");
}

#[test]
fn charge_type_parse_and_write() {
    let d = extras();
    let fs = Sysfs::with_root(d.path());
    let c = more::BatteryChargeType;
    assert_eq!(c.parse("Long_Life").unwrap(), "long-life");
    assert!(c.parse("turbo").is_err());
    // A plain file can't imitate the kernel re-rendering the brackets, so check the write itself.
    c.write(&fs, "standard").unwrap();
    assert_eq!(read(&d, BAT_CT).trim(), "Standard");
}

#[test]
fn charge_type_refuses_an_option_the_firmware_does_not_offer() {
    let d = extras();
    put(d.path(), BAT_CT, "[Standard] Fast\n"); // no Long_Life on this battery
    let r = more::BatteryChargeType.write(&Sysfs::with_root(d.path()), "long-life");
    assert!(matches!(r, Err(Error::Io(m)) if m.contains("not offered")));
    assert_eq!(read(&d, BAT_CT), "[Standard] Fast\n", "must not write an unsupported value");
}

#[test]
fn charge_type_ignores_mains_and_missing_files() {
    let d = Dir::new();
    put(d.path(), "/sys/class/power_supply/ACAD/type", "Mains\n");
    assert!(!more::BatteryChargeType.detect(&Sysfs::with_root(d.path())));
}

#[test]
fn cpu_boost_toggles() {
    let d = extras();
    let fs = Sysfs::with_root(d.path());
    let a = more::CpuBoost.apply(&fs, "off").unwrap();
    assert_eq!((a.previous.as_str(), a.current.as_str(), a.changed), ("on", "off", true));
    assert_eq!(read(&d, BOOST).trim(), "0");
    assert!(more::CpuBoost.apply(&fs, "perhaps").is_err());
}

#[test]
fn fn_lock_toggles() {
    let d = extras();
    let fs = Sysfs::with_root(d.path());
    more::FnLock.apply(&fs, "off").unwrap();
    assert_eq!(read(&d, FNLOCK).trim(), "0");
}

#[test]
fn usb_charging_toggles_and_verifies() {
    let d = extras();
    let fs = Sysfs::with_root(d.path());
    more::UsbCharging.apply(&fs, "off").unwrap();
    assert_eq!(read(&d, USBCHG).trim(), "0");
    more::UsbCharging.apply(&fs, "on").unwrap();
    assert_eq!(read(&d, USBCHG).trim(), "1");
    assert!(more::UsbCharging.apply(&fs, "dim").is_err());
}

#[test]
fn usb_charging_is_unsupported_without_its_file() {
    let d = Dir::new();
    let fs = Sysfs::with_root(d.path());
    assert!(!more::UsbCharging.detect(&fs));
    assert!(matches!(more::UsbCharging.apply(&fs, "on"), Err(Error::Unsupported("usb-charging"))));
}

#[test]
fn there_is_no_camera_control_because_the_kernel_switch_does_nothing_on_the_tested_laptop() {
    let ids: Vec<_> = all_controls().iter().map(|c| c.id()).collect();
    assert!(!ids.contains(&"camera-power"));
}

#[test]
fn kbd_backlight_levels_and_persistence_flag() {
    let d = extras();
    let fs = Sysfs::with_root(d.path());
    let k = more::KbdBacklight;
    assert!(!k.persist(), "the Fn key owns the backlight; it must not be restored at boot");
    assert_eq!(k.current(&fs).unwrap(), "off");
    k.apply(&fs, "high").unwrap();
    assert_eq!(read(&d, &format!("{KBD}/brightness")).trim(), "2");
    assert_eq!(k.current(&fs).unwrap(), "high");
    k.apply(&fs, "1").unwrap();
    assert_eq!(k.current(&fs).unwrap(), "low");
}

#[test]
fn kbd_backlight_never_exceeds_hardware_max() {
    let d = extras();
    put(d.path(), &format!("{KBD}/max_brightness"), "1\n"); // a one-level keyboard
    let fs = Sysfs::with_root(d.path());
    assert!(more::KbdBacklight.apply(&fs, "high").is_err());
    assert_eq!(read(&d, &format!("{KBD}/brightness")).trim(), "0", "unchanged");
    assert!(more::KbdBacklight.apply(&fs, "low").is_ok());
}

#[test]
fn only_conservative_controls_opt_out_of_persistence() {
    let off: Vec<_> = all_controls().iter().filter(|c| !c.persist()).map(|c| c.id()).collect();
    assert_eq!(off, ["kbd-backlight"]);
}

// ------------------------------------------- profile vs. CPU boost (amd_pstate)

/// A runner that fails `set` with the text power-profiles-daemon 0.30 gave on the tested laptop.
struct BoostRefused(&'static str); // what `get` reports as the current profile
impl Runner for BoostRefused {
    fn run(&self, _program: &str, args: &[&str]) -> Result<String, String> {
        match args {
            ["get"] => Ok(self.0.into()),
            _ => Err("powerprofilesctl set balanced: Failed to communicate with power-profiles-daemon: Failed to activate CPU driver 'amd_pstate': Error writing '/sys/devices/system/cpu/cpufreq/policy11/boost': Invalid argument (13)".into()),
        }
    }
}

fn boost_fs(value: &str) -> Dir {
    let d = Dir::new();
    put(d.path(), "/sys/devices/system/cpu/cpufreq/boost", value);
    d
}

#[test]
fn profile_failure_with_boost_off_explains_how_to_fix_it() {
    let d = boost_fs("0\n");
    let p = PowerProfile::new(Box::new(BoostRefused("power-saver")));
    let msg = p.apply(&Sysfs::with_root(d.path()), "balanced").unwrap_err().to_string();
    assert!(msg.contains("turn CPU boost on first"), "{msg}");
    assert!(!msg.contains("g-io-error"), "{msg}");
}

#[test]
fn profile_failure_with_boost_on_keeps_the_original_error() {
    let d = boost_fs("1\n");
    let p = PowerProfile::new(Box::new(BoostRefused("power-saver")));
    let msg = p.apply(&Sysfs::with_root(d.path()), "balanced").unwrap_err().to_string();
    assert!(msg.contains("Invalid argument"), "{msg}");
}

#[test]
fn power_saver_failure_is_never_blamed_on_boost() {
    let d = boost_fs("0\n");
    let p = PowerProfile::new(Box::new(BoostRefused("balanced")));
    let msg = p.apply(&Sysfs::with_root(d.path()), "power-saver").unwrap_err().to_string();
    assert!(!msg.contains("turn CPU boost on first"), "{msg}");
}

// ------------------------------------------ profile reads without a process spawn

fn kernel_profile(value: &str) -> Dir {
    let d = Dir::new();
    put(d.path(), "/sys/firmware/acpi/platform_profile", value);
    d
}

fn gets(log: &Rc<RefCell<Vec<String>>>) -> usize {
    log.borrow().iter().filter(|c| c.ends_with(" get")).count()
}

#[test]
fn profile_is_read_from_the_kernel_without_spawning_powerprofilesctl() {
    let d = kernel_profile("low-power\n");
    let (p, (_, log)) = profile("performance", None, false, false); // the daemon would say something else
    assert_eq!(p.current(&Sysfs::with_root(d.path())).unwrap(), "power-saver");
    assert_eq!(gets(&log), 0, "the fast path must not spawn anything");
}

#[test]
fn profile_falls_back_to_the_daemon_for_values_it_does_not_map() {
    let d = kernel_profile("custom\n");
    let (p, (_, log)) = profile("balanced", None, false, false);
    assert_eq!(p.current(&Sysfs::with_root(d.path())).unwrap(), "balanced");
    assert_eq!(gets(&log), 1);
}

#[test]
fn profile_falls_back_to_the_daemon_without_a_kernel_file() {
    let (p, (_, log)) = profile("performance", None, false, false);
    assert_eq!(p.current(&Sysfs::with_root("/nonexistent")).unwrap(), "performance");
    assert_eq!(gets(&log), 1);
}

#[test]
fn profile_detection_is_remembered_after_it_succeeds() {
    let (p, (_, log)) = profile("balanced", None, false, false);
    let fs = Sysfs::with_root("/nonexistent");
    assert!(p.detect(&fs) && p.detect(&fs) && p.detect(&fs));
    assert_eq!(gets(&log), 1, "only the first probe may spawn");
}

#[test]
fn profile_detection_failure_is_not_remembered() {
    let (p, (_, log)) = profile("balanced", None, true, false); // daemon not running
    let fs = Sysfs::with_root("/nonexistent");
    assert!(!p.detect(&fs) && !p.detect(&fs));
    assert_eq!(gets(&log), 2, "a missing daemon must be noticed again once it starts");
}

#[test]
fn profile_write_is_verified_with_the_daemon_not_the_kernel_file() {
    // The kernel file still shows the old value (stale), the daemon has the new one: the write must succeed.
    let d = kernel_profile("balanced\n");
    let (p, (state, log)) = profile("balanced", None, false, false);
    let a = p.apply(&Sysfs::with_root(d.path()), "performance").unwrap();
    assert_eq!((a.previous.as_str(), a.current.as_str(), a.changed), ("balanced", "performance", true));
    assert_eq!(*state.borrow(), "performance");
    assert_eq!(gets(&log), 2, "detect once + verify once; the previous value came from the kernel file");
}

// ------------------------------------------------ other machines (fake trees)

const NO_TURBO: &str = "/sys/devices/system/cpu/intel_pstate/no_turbo";

fn no_turbo(d: &Dir) -> String {
    fs::read_to_string(d.path().join(NO_TURBO.trim_start_matches('/'))).unwrap()
}

fn boost_control() -> Box<dyn Control> {
    all_controls().into_iter().find(|c| c.id() == "cpu-boost").unwrap()
}

#[test]
fn intel_cpu_boost_reads_no_turbo_the_right_way_round() {
    let d = Dir::new();
    put(d.path(), NO_TURBO, "0\n");
    let fs = Sysfs::with_root(d.path());
    let c = boost_control();
    assert!(c.detect(&fs));
    assert_eq!(c.current(&fs).unwrap(), "on", "no_turbo=0 means boost is on");
    put(d.path(), NO_TURBO, "1\n");
    assert_eq!(c.current(&fs).unwrap(), "off");
}

#[test]
fn intel_cpu_boost_writes_no_turbo_the_right_way_round_and_verifies() {
    let d = Dir::new();
    put(d.path(), NO_TURBO, "0\n");
    let fs = Sysfs::with_root(d.path());
    let a = boost_control().apply(&fs, "off").unwrap();
    assert_eq!(a, Applied { previous: "on".into(), current: "off".into(), changed: true });
    assert_eq!(no_turbo(&d).trim(), "1", "boost off is no_turbo=1");
    let a = boost_control().apply(&fs, "on").unwrap();
    assert!(a.changed);
    assert_eq!(no_turbo(&d).trim(), "0", "boost on is no_turbo=0");
    assert!(!boost_control().apply(&fs, "on").unwrap().changed, "already on: nothing written");
}

#[test]
fn the_amd_boost_file_wins_when_both_exist() {
    let d = Dir::new();
    put(d.path(), "/sys/devices/system/cpu/cpufreq/boost", "1\n");
    put(d.path(), NO_TURBO, "1\n"); // would mean "off" if it were used
    assert_eq!(boost_control().current(&Sysfs::with_root(d.path())).unwrap(), "on");
}

#[test]
fn a_laptop_without_any_boost_switch_does_not_offer_one() {
    let d = Dir::new();
    let fs = Sysfs::with_root(d.path());
    let c = boost_control();
    assert!(!c.detect(&fs));
    assert!(matches!(c.current(&fs), Err(Error::Unsupported("cpu-boost"))));
    assert!(matches!(c.apply(&fs, "off"), Err(Error::Unsupported("cpu-boost"))));
}

#[test]
fn ideapad_controls_work_on_another_instance_number() {
    let d = Dir::new();
    put(d.path(), "/sys/bus/platform/devices/VPC2004:02/conservation_mode", "0\n");
    put(d.path(), "/sys/bus/platform/devices/VPC2004:02/fn_lock", "0\n");
    put(d.path(), "/sys/bus/platform/devices/VPC2004:02/usb_charging", "1\n");
    let fs = Sysfs::with_root(d.path());
    for (id, from, to, file) in [("conservation", "off", "on", "conservation_mode"), ("fn-lock", "off", "on", "fn_lock"), ("usb-charging", "on", "off", "usb_charging")] {
        let c = all_controls().into_iter().find(|c| c.id() == id).unwrap();
        assert!(c.detect(&fs), "{id}");
        let a = c.apply(&fs, to).unwrap();
        assert_eq!((a.previous.as_str(), a.current.as_str()), (from, to), "{id}");
        let on_disk = fs::read_to_string(d.path().join(format!("sys/bus/platform/devices/VPC2004:02/{file}"))).unwrap();
        assert_eq!(on_disk.trim(), if to == "on" { "1" } else { "0" }, "{id}");
    }
}

#[test]
fn a_non_ideapad_has_none_of_the_ideapad_switches() {
    let d = Dir::new();
    let fs = Sysfs::with_root(d.path());
    for id in ["conservation", "fn-lock", "usb-charging"] {
        let c = all_controls().into_iter().find(|c| c.id() == id).unwrap();
        assert!(!c.detect(&fs), "{id}");
        assert!(matches!(c.current(&fs), Err(Error::Unsupported(_))), "{id}");
    }
}

#[test]
fn an_ideapad_that_lacks_some_switches_offers_only_the_ones_it_has() {
    let d = Dir::new();
    put(d.path(), "/sys/bus/platform/devices/VPC2004:00/conservation_mode", "0\n"); // no fn_lock, no usb_charging
    let fs = Sysfs::with_root(d.path());
    let has = |id: &str| all_controls().into_iter().find(|c| c.id() == id).unwrap().detect(&fs);
    assert!(has("conservation"));
    assert!(!has("fn-lock") && !has("usb-charging"));
}
