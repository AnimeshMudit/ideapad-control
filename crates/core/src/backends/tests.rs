use super::*;
use crate::{collect, Value};
use crate::testutil::{put, Dir};

/// Build a fake tree mirroring the IdeaPad Slim 5 14AKP10 probe output.
fn fake_tree() -> Dir {
    let d = Dir::new();
    let r = d.path();
    put(r, "/sys/class/dmi/id/sys_vendor", "LENOVO\n");
    put(r, "/sys/class/dmi/id/product_version", "IdeaPad Slim 5 14AKP10\n");
    put(r, "/sys/class/power_supply/BAT0/type", "Battery\n");
    put(r, "/sys/class/power_supply/BAT0/capacity", "96\n");
    put(r, "/sys/class/power_supply/BAT0/energy_full", "60760000\n");
    put(r, "/sys/class/power_supply/BAT0/energy_full_design", "60000000\n");
    put(r, "/sys/class/power_supply/ACAD/type", "Mains\n");
    put(r, "/sys/class/platform-profile/platform-profile-0/name", "ideapad-laptop\n");
    put(r, "/sys/class/platform-profile/platform-profile-0/profile", "low-power\n");
    put(r, "/sys/bus/platform/devices/VPC2004:00/conservation_mode", "0\n");
    put(r, "/sys/bus/platform/devices/VPC2004:00/fn_lock", "1\n");
    put(r, "/sys/class/drm/card1/device/vendor", "0x1002\n");
    put(r, "/sys/class/drm/card1/device/pp_dpm_sclk", "0: 600Mhz \n1: 1073Mhz *\n2: 3000Mhz \n");
    put(r, "/sys/class/drm/card1/device/pp_od_clk_voltage", "OD_SCLK:\n0:        600Mhz\n1:       3000Mhz\nOD_RANGE:\nSCLK:     600Mhz       3000Mhz\n");
    put(r, "/sys/class/hwmon/hwmon5/name", "k10temp\n");
    put(r, "/sys/class/hwmon/hwmon5/temp1_input", "40375\n");
    put(r, "/sys/class/hwmon/hwmon5/temp1_label", "Tctl\n");
    d
}

fn find<'a>(rs: &'a [crate::Reading], label: &str) -> &'a Value {
    &rs.iter().find(|r| r.label == label).unwrap_or_else(|| panic!("missing {label}")).value
}

#[test]
fn battery_health_and_mains_ignored() {
    let d = fake_tree();
    let fs = Sysfs::with_root(d.path());
    assert!(Battery.detect(&fs));
    let rs = Battery.read(&fs);
    assert!(rs.iter().all(|r| !r.label.starts_with("ACAD")));
    match find(&rs, "BAT0 health") {
        Value::Float { v, unit } => { assert_eq!(*unit, "%"); assert!((v - 101.2667).abs() < 0.01); }
        other => panic!("{other:?}"),
    }
}

#[test]
fn ideapad_flags_parse_as_bool() {
    let d = fake_tree();
    let rs = IdeapadAcpi.read(&Sysfs::with_root(d.path()));
    assert_eq!(find(&rs, "Battery conservation mode"), &Value::Bool(false));
    assert_eq!(find(&rs, "Fn lock"), &Value::Bool(true));
}

#[test]
fn gpu_active_clock_and_range() {
    let d = fake_tree();
    let rs = AmdGpu.read(&Sysfs::with_root(d.path()));
    assert_eq!(find(&rs, "Shader clock (dpm)"), &Value::Float { v: 1073.0, unit: "MHz" });
    assert_eq!(find(&rs, "Shader clock range"), &Value::Text("600-3000 MHz".into()));
}

#[test]
fn hwmon_temp_uses_label_and_millidegrees() {
    let d = fake_tree();
    let rs = Hwmon.read(&Sysfs::with_root(d.path()));
    assert_eq!(find(&rs, "k10temp Tctl"), &Value::Float { v: 40.375, unit: "°C" });
}

#[test]
fn empty_tree_detects_nothing() {
    let d = Dir::new();
    assert!(collect(&Sysfs::with_root(d.path())).is_empty());
}
