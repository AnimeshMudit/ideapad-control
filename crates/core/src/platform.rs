//! Where this machine keeps the kernel interfaces the controls use.
//!
//! Laptops differ in small ways: the IdeaPad platform device can have another instance number,
//! and Intel machines switch CPU boost through a file with the opposite meaning. Everything that
//! depends on such a detail asks here, so a control just says "is it there, and what does it say".

use crate::Sysfs;

const PLATFORM_DEVICES: &str = "/sys/bus/platform/devices";
const BOOST: &str = "/sys/devices/system/cpu/cpufreq/boost";
const NO_TURBO: &str = "/sys/devices/system/cpu/intel_pstate/no_turbo";

/// Platform devices of the `ideapad_laptop` driver (ACPI id VPC2004), `VPC2004:00` first.
fn ideapad_devices(fs: &Sysfs) -> Vec<String> {
    let mut names: Vec<String> = fs.list(PLATFORM_DEVICES).into_iter().filter(|n| n.starts_with("VPC2004:")).collect();
    names.sort();
    names.into_iter().map(|n| format!("{PLATFORM_DEVICES}/{n}")).collect()
}

/// The IdeaPad platform device directory, if this laptop has one.
pub fn ideapad_dir(fs: &Sysfs) -> Option<String> {
    ideapad_devices(fs).into_iter().next()
}

/// The path of an attribute (`fn_lock`, `conservation_mode`, ...) on the IdeaPad platform device,
/// if the driver exposes it on this laptop.
pub fn ideapad_file(fs: &Sysfs, attribute: &str) -> Option<String> {
    ideapad_devices(fs).into_iter().map(|d| format!("{d}/{attribute}")).find(|p| fs.exists(p))
}

/// How CPU boost is switched on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoostSwitch {
    pub path: &'static str,
    /// `intel_pstate/no_turbo` says "1" when boost is OFF.
    pub inverted: bool,
}

/// The CPU boost switch: `cpufreq/boost` (AMD, acpi-cpufreq) or `intel_pstate/no_turbo` (Intel).
pub fn boost_switch(fs: &Sysfs) -> Option<BoostSwitch> {
    if fs.exists(BOOST) {
        Some(BoostSwitch { path: BOOST, inverted: false })
    } else if fs.exists(NO_TURBO) {
        Some(BoostSwitch { path: NO_TURBO, inverted: true })
    } else {
        None
    }
}

/// Is CPU boost on right now? `None` if there is no switch or it holds something unexpected.
pub fn boost_is_on(fs: &Sysfs) -> Option<bool> {
    let s = boost_switch(fs)?;
    match fs.read(s.path).as_deref() {
        Some("1") => Some(!s.inverted),
        Some("0") => Some(s.inverted),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("ideapad-platform-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Tmp(p)
        }
        fn put(&self, rel: &str, v: &str) {
            let f = self.0.join(rel);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, v).unwrap();
        }
        fn fs(&self) -> Sysfs {
            Sysfs::with_root(&self.0)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_ideapad_device_is_found_whatever_its_instance_number() {
        let t = Tmp::new("dev");
        assert_eq!(ideapad_dir(&t.fs()), None, "not an IdeaPad");
        t.put("sys/bus/platform/devices/VPC2004:03/fn_lock", "1\n");
        t.put("sys/bus/platform/devices/OTHER:00/fn_lock", "0\n");
        assert_eq!(ideapad_dir(&t.fs()).as_deref(), Some("/sys/bus/platform/devices/VPC2004:03"));
        assert_eq!(ideapad_file(&t.fs(), "fn_lock").as_deref(), Some("/sys/bus/platform/devices/VPC2004:03/fn_lock"));
        assert_eq!(ideapad_file(&t.fs(), "usb_charging"), None, "an attribute this model lacks");
    }

    #[test]
    fn an_attribute_is_found_on_whichever_instance_has_it() {
        let t = Tmp::new("multi");
        t.put("sys/bus/platform/devices/VPC2004:00/fn_lock", "1\n");
        t.put("sys/bus/platform/devices/VPC2004:01/usb_charging", "0\n");
        assert_eq!(ideapad_file(&t.fs(), "usb_charging").as_deref(), Some("/sys/bus/platform/devices/VPC2004:01/usb_charging"));
        assert_eq!(ideapad_dir(&t.fs()).as_deref(), Some("/sys/bus/platform/devices/VPC2004:00"));
    }

    #[test]
    fn boost_uses_the_cpufreq_file_when_there_is_one() {
        let t = Tmp::new("amd");
        t.put("sys/devices/system/cpu/cpufreq/boost", "1\n");
        assert_eq!(boost_switch(&t.fs()), Some(BoostSwitch { path: BOOST, inverted: false }));
        assert_eq!(boost_is_on(&t.fs()), Some(true));
        t.put("sys/devices/system/cpu/cpufreq/boost", "0\n");
        assert_eq!(boost_is_on(&t.fs()), Some(false));
    }

    #[test]
    fn intel_no_turbo_means_the_opposite() {
        let t = Tmp::new("intel");
        t.put("sys/devices/system/cpu/intel_pstate/no_turbo", "0\n");
        assert_eq!(boost_switch(&t.fs()), Some(BoostSwitch { path: NO_TURBO, inverted: true }));
        assert_eq!(boost_is_on(&t.fs()), Some(true), "no_turbo=0 is boost on");
        t.put("sys/devices/system/cpu/intel_pstate/no_turbo", "1\n");
        assert_eq!(boost_is_on(&t.fs()), Some(false));
    }

    #[test]
    fn no_boost_switch_or_an_odd_value_is_unknown() {
        let t = Tmp::new("none");
        assert_eq!((boost_switch(&t.fs()), boost_is_on(&t.fs())), (None, None));
        t.put("sys/devices/system/cpu/intel_pstate/no_turbo", "maybe\n");
        assert_eq!(boost_is_on(&t.fs()), None);
    }
}

#[cfg(test)]
mod service_file {
    /// The installed service runs with a read-only /sys apart from the paths in its unit file, so
    /// a control that writes somewhere the unit does not list fails on a real machine while every
    /// test (which uses a fake tree) passes. Keep the two in step.
    const UNIT: &str = include_str!("../../../packaging/ideapad-controld.service");

    fn writable() -> Vec<&'static str> {
        UNIT.lines()
            .filter_map(|l| l.strip_prefix("ReadWritePaths="))
            .flat_map(|l| l.split_whitespace())
            .map(|p| p.trim_start_matches('-'))
            .collect()
    }

    #[test]
    fn the_service_may_write_every_boost_switch() {
        let w = writable();
        for dir in ["/sys/devices/system/cpu/cpufreq", "/sys/devices/system/cpu/intel_pstate"] {
            assert!(w.contains(&dir), "{dir} missing from ReadWritePaths");
        }
    }

    #[test]
    fn the_service_may_write_the_first_few_ideapad_devices_and_batteries() {
        let w = writable();
        for n in 0..4 {
            let p = format!("/sys/bus/platform/devices/VPC2004:{n:02}");
            assert!(w.contains(&p.as_str()), "{p} missing from ReadWritePaths");
        }
        for b in ["BAT0", "BAT1", "BAT2"] {
            let p = format!("/sys/class/power_supply/{b}");
            assert!(w.contains(&p.as_str()), "{p} missing from ReadWritePaths");
        }
    }

    #[test]
    fn the_service_is_not_ordered_after_power_profiles_daemon() {
        // power-profiles-daemon.service says After=multi-user.target and multi-user.target waits for
        // this service, so any After= on it is an ordering cycle: systemd deletes our start job at
        // every boot and the daemon silently never runs. Wants= (no ordering) is fine.
        for l in UNIT.lines().filter(|l| l.starts_with("After=") || l.starts_with("Requires=") || l.starts_with("BindsTo=")) {
            assert!(!l.contains("power-profiles-daemon"), "{l} would order this service after power-profiles-daemon");
        }
        assert!(UNIT.lines().any(|l| l == "Wants=power-profiles-daemon.service"));
    }

    #[test]
    fn every_path_is_optional_so_the_service_starts_on_any_laptop() {
        for l in UNIT.lines().filter_map(|l| l.strip_prefix("ReadWritePaths=")) {
            for p in l.split_whitespace() {
                assert!(p.starts_with("-/sys/"), "{p} must start with -/sys/ (ignored when absent)");
            }
        }
    }
}
