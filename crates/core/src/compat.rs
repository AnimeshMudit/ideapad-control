//! A compatibility report: what this laptop's kernel exposes, in a form to paste into an issue.
//!
//! IdeaPad Control only offers a control when the kernel exposes it, so on a laptop it has not
//! been tried on the useful question is "what is there?". This lists names and yes/no answers, and
//! reuses [`system_info`], which never reads serial numbers or other identifiers. Nothing here
//! needs the daemon or root.

use crate::platform::{boost_switch, ideapad_dir};
use crate::sysinfo::system_info;
use crate::Sysfs;

const SUPPLIES: &str = "/sys/class/power_supply";
const HWMON: &str = "/sys/class/hwmon";
const LEDS: &str = "/sys/class/leds";
const PLATFORM_PROFILE_CLASS: &str = "/sys/class/platform-profile";
const WMI_DEVICES: &str = "/sys/bus/wmi/devices";

/// Attributes of the IdeaPad platform device that this project knows about (only names are listed).
const IDEAPAD_ATTRS: &[&str] = &["conservation_mode", "fn_lock", "usb_charging", "camera_power", "fan_mode"];

fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

/// `controls` is `(control id, supported on this machine)`.
pub fn compat_report(fs: &Sysfs, controls: &[(String, bool)]) -> String {
    let mut out = String::new();
    out.push_str(&format!("## IdeaPad Control compatibility report (version {})\n", env!("CARGO_PKG_VERSION")));

    let mut group = "";
    for row in system_info(fs) {
        if row.group != group {
            group = row.group;
            out.push_str(&format!("\n### {group}\n"));
        }
        out.push_str(&format!("- {}: {}\n", row.label, row.value));
    }

    out.push_str("\n### Controls offered on this machine\n");
    for (id, ok) in controls {
        out.push_str(&format!("- {id}: {}\n", if *ok { "offered" } else { "not exposed" }));
    }

    out.push_str("\n### What the kernel exposes\n");
    match ideapad_dir(fs) {
        Some(dir) => {
            let name = dir.rsplit('/').next().unwrap_or("");
            let present: Vec<&str> = IDEAPAD_ATTRS.iter().copied().filter(|a| fs.exists(&format!("{dir}/{a}"))).collect();
            out.push_str(&format!("- IdeaPad platform device: {name} with {}\n", if present.is_empty() { "none of the known attributes".to_string() } else { present.join(", ") }));
        }
        None => out.push_str("- IdeaPad platform device: none (the ideapad_laptop driver is not bound)\n"),
    }
    let boost = match boost_switch(fs) {
        Some(b) if b.inverted => "intel_pstate/no_turbo",
        Some(_) => "cpufreq/boost",
        None => "none",
    };
    out.push_str(&format!("- CPU boost switch: {boost}\n"));
    if let Some(d) = fs.read("/sys/devices/system/cpu/cpu0/cpufreq/scaling_driver") {
        out.push_str(&format!("- CPU frequency driver: {d}\n"));
    }
    let profiles = fs.read("/sys/firmware/acpi/platform_profile_choices").map(|c| c.split_whitespace().collect::<Vec<_>>().join(", "));
    out.push_str(&format!("- Platform profile choices: {}\n", profiles.unwrap_or_else(|| "none".into())));
    let handlers: Vec<String> = fs.list(PLATFORM_PROFILE_CLASS);
    if !handlers.is_empty() {
        out.push_str(&format!("- Platform profile providers: {}\n", handlers.join(", ")));
    }

    out.push_str("\n### Power supplies\n");
    for name in fs.list(SUPPLIES) {
        let kind = fs.read(&format!("{SUPPLIES}/{name}/type")).unwrap_or_else(|| "?".into());
        let charge_types = fs.exists(&format!("{SUPPLIES}/{name}/charge_types"));
        let extra = if kind == "Battery" { format!(", charge_types: {}", yes_no(charge_types)) } else { String::new() };
        out.push_str(&format!("- {name} ({kind}{extra})\n"));
    }

    out.push_str("\n### Sensor chips (hwmon)\n");
    let mut chips: Vec<String> = fs.list(HWMON).into_iter().filter_map(|h| fs.read(&format!("{HWMON}/{h}/name"))).collect();
    chips.sort();
    chips.dedup();
    out.push_str(&format!("- {}\n", if chips.is_empty() { "none".to_string() } else { chips.join(", ") }));
    let fans = fs.list(HWMON).iter().any(|h| fs.list(&format!("{HWMON}/{h}")).iter().any(|f| f.starts_with("fan") && f.ends_with("_input")));
    out.push_str(&format!("- Fan speed sensor: {}\n", yes_no(fans)));

    let backlights: Vec<String> = fs.list(LEDS).into_iter().filter(|n| n.ends_with("kbd_backlight")).collect();
    out.push_str(&format!("- Keyboard backlight: {}\n", if backlights.is_empty() { "none".to_string() } else { backlights.join(", ") }));

    // WMI device ids identify the firmware interfaces (they are the same on every unit of a model).
    let wmi = fs.list(WMI_DEVICES);
    out.push_str(&format!("- WMI devices: {}\n", wmi.len()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{put, Dir};

    fn controls() -> Vec<(String, bool)> {
        vec![("conservation".into(), true), ("cpu-boost".into(), false)]
    }

    fn amd() -> Dir {
        let d = Dir::new();
        let r = d.path();
        put(r, "/sys/class/dmi/id/product_version", "IdeaPad Test 14\n");
        put(r, "/sys/class/dmi/id/product_serial", "SECRET-SERIAL\n");
        put(r, "/sys/class/dmi/id/product_uuid", "SECRET-UUID\n");
        put(r, "/sys/bus/platform/devices/VPC2004:00/conservation_mode", "0\n");
        put(r, "/sys/bus/platform/devices/VPC2004:00/fn_lock", "1\n");
        put(r, "/sys/bus/platform/devices/VPC2004:00/serial_number", "SECRET-SERIAL-2\n");
        put(r, "/sys/devices/system/cpu/cpufreq/boost", "1\n");
        put(r, "/sys/devices/system/cpu/cpu0/cpufreq/scaling_driver", "amd-pstate-epp\n");
        put(r, "/sys/firmware/acpi/platform_profile_choices", "low-power balanced performance\n");
        put(r, "/sys/class/power_supply/BAT0/type", "Battery\n");
        put(r, "/sys/class/power_supply/BAT0/charge_types", "[Fast] Standard Long_Life\n");
        put(r, "/sys/class/power_supply/BAT0/serial_number", "BAT-SECRET\n");
        put(r, "/sys/class/power_supply/ACAD/type", "Mains\n");
        put(r, "/sys/class/hwmon/hwmon0/name", "k10temp\n");
        put(r, "/sys/class/hwmon/hwmon1/name", "amdgpu\n");
        put(r, "/sys/class/leds/platform::kbd_backlight/brightness", "0\n");
        d
    }

    #[test]
    fn an_amd_ideapad_report_says_what_is_there() {
        let d = amd();
        let r = compat_report(&Sysfs::with_root(d.path()), &controls());
        assert!(r.starts_with("## IdeaPad Control compatibility report (version "), "{r}");
        assert!(r.contains("- Model: IdeaPad Test 14"), "{r}");
        assert!(r.contains("- conservation: offered") && r.contains("- cpu-boost: not exposed"), "{r}");
        assert!(r.contains("IdeaPad platform device: VPC2004:00 with conservation_mode, fn_lock"), "{r}");
        assert!(r.contains("CPU boost switch: cpufreq/boost"), "{r}");
        assert!(r.contains("CPU frequency driver: amd-pstate-epp"), "{r}");
        assert!(r.contains("Platform profile choices: low-power, balanced, performance"), "{r}");
        assert!(r.contains("- BAT0 (Battery, charge_types: yes)") && r.contains("- ACAD (Mains)"), "{r}");
        assert!(r.contains("- amdgpu, k10temp"), "{r}");
        assert!(r.contains("Fan speed sensor: no"), "{r}");
        assert!(r.contains("Keyboard backlight: platform::kbd_backlight"), "{r}");
    }

    #[test]
    fn a_report_never_contains_serial_numbers_or_ids() {
        let d = amd();
        let r = compat_report(&Sysfs::with_root(d.path()), &controls());
        for secret in ["SECRET", "BAT-SECRET"] {
            assert!(!r.contains(secret), "leaked {secret}: {r}");
        }
    }

    #[test]
    fn an_intel_machine_without_the_ideapad_driver_is_described_honestly() {
        let d = Dir::new();
        put(d.path(), "/sys/devices/system/cpu/intel_pstate/no_turbo", "0\n");
        put(d.path(), "/sys/devices/system/cpu/intel_pstate/status", "active\n");
        put(d.path(), "/sys/class/hwmon/hwmon0/name", "coretemp\n");
        put(d.path(), "/sys/class/hwmon/hwmon0/fan1_input", "2400\n");
        let r = compat_report(&Sysfs::with_root(d.path()), &[]);
        assert!(r.contains("IdeaPad platform device: none"), "{r}");
        assert!(r.contains("CPU boost switch: intel_pstate/no_turbo"), "{r}");
        assert!(r.contains("intel_pstate: active mode"), "{r}");
        assert!(r.contains("Fan speed sensor: yes"), "{r}");
        assert!(r.contains("Platform profile choices: none"), "{r}");
    }

    #[test]
    fn an_empty_machine_still_produces_a_report() {
        let d = Dir::new();
        let r = compat_report(&Sysfs::with_root(d.path()), &[]);
        assert!(r.contains("### Power supplies") && r.contains("Sensor chips") && r.contains("CPU boost switch: none"), "{r}");
    }

    #[test]
    fn an_ideapad_with_no_known_attributes_says_so() {
        let d = Dir::new();
        put(d.path(), "/sys/bus/platform/devices/VPC2004:01/something_else", "1\n");
        let r = compat_report(&Sysfs::with_root(d.path()), &[]);
        assert!(r.contains("VPC2004:01 with none of the known attributes"), "{r}");
    }
}
