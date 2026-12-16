//! "This laptop": static facts about the machine, read through [`Sysfs`] so tests can use a fake tree.
//!
//! Deliberately leaves out serial numbers and other identifiers, so a screenshot of the page
//! never gives any away.

use crate::Sysfs;

/// One line of the page: a group heading, a label and its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoRow {
    pub group: &'static str,
    pub label: &'static str,
    pub value: String,
}

const DMI: &str = "/sys/class/dmi/id";
const SUPPLIES: &str = "/sys/class/power_supply";

/// Kernel modules worth reporting on: the IdeaPad platform driver, AMD power management, and the
/// Lenovo WMI extras that expose fan and power-limit attributes on models that support them.
const DRIVERS: &[&str] = &["ideapad_laptop", "amd_pmf", "lenovo_wmi_other"];

fn push(rows: &mut Vec<InfoRow>, group: &'static str, label: &'static str, value: Option<String>) {
    if let Some(value) = value.filter(|v| !v.is_empty()) {
        rows.push(InfoRow { group, label, value });
    }
}

pub fn system_info(fs: &Sysfs) -> Vec<InfoRow> {
    let mut rows = Vec::new();
    let dmi = |name: &str| fs.read(&format!("{DMI}/{name}"));

    // Lenovo keeps the marketing name in product_version and the machine type in product_name.
    push(&mut rows, "Laptop", "Model", dmi("product_version").or_else(|| dmi("product_family")));
    push(&mut rows, "Laptop", "Machine type", dmi("product_name"));
    push(&mut rows, "Laptop", "Manufacturer", dmi("sys_vendor"));
    push(&mut rows, "Laptop", "BIOS version", dmi("bios_version"));
    push(&mut rows, "Laptop", "BIOS date", dmi("bios_date"));

    push(&mut rows, "System", "Operating system", os_name(fs));
    push(&mut rows, "System", "Kernel", fs.read("/proc/sys/kernel/osrelease"));
    let (cpu, threads) = cpu(fs);
    push(&mut rows, "System", "Processor", cpu);
    push(&mut rows, "System", "Threads", threads.map(|n| n.to_string()));
    push(&mut rows, "System", "Memory", memory(fs));

    if let Some(bat) = fs.list(SUPPLIES).into_iter().find(|n| fs.read(&format!("{SUPPLIES}/{n}/type")).as_deref() == Some("Battery")) {
        let attr = |name: &str| fs.read(&format!("{SUPPLIES}/{bat}/{name}"));
        let wh = |name: &str| attr(name).and_then(|v| v.parse::<f64>().ok()).map(|uwh| format!("{:.1} Wh", uwh / 1e6));
        push(&mut rows, "Battery", "Manufacturer", attr("manufacturer"));
        push(&mut rows, "Battery", "Model", attr("model_name"));
        push(&mut rows, "Battery", "Chemistry", attr("technology"));
        push(&mut rows, "Battery", "Design capacity", wh("energy_full_design"));
        push(&mut rows, "Battery", "Full capacity now", wh("energy_full"));
        push(&mut rows, "Battery", "Charge cycles", attr("cycle_count"));
    }

    let loaded = fs.read("/proc/modules").unwrap_or_default();
    for module in DRIVERS {
        let present = loaded.lines().any(|l| l.split_whitespace().next() == Some(*module));
        rows.push(InfoRow { group: "Drivers", label: module, value: (if present { "loaded" } else { "not loaded" }).to_string() });
    }
    push(&mut rows, "Drivers", "amd_pstate", fs.read("/sys/devices/system/cpu/amd_pstate/status").map(|s| format!("{s} mode")));
    push(&mut rows, "Drivers", "intel_pstate", fs.read("/sys/devices/system/cpu/intel_pstate/status").map(|s| format!("{s} mode")));
    push(&mut rows, "Drivers", "Platform profiles", fs.read("/sys/firmware/acpi/platform_profile_choices").map(|c| c.split_whitespace().collect::<Vec<_>>().join(" / ")));
    rows
}

fn os_name(fs: &Sysfs) -> Option<String> {
    let text = fs.read("/etc/os-release")?;
    text.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|v| v.trim_matches('"').to_string())
}

/// (processor model, number of hardware threads)
fn cpu(fs: &Sysfs) -> (Option<String>, Option<usize>) {
    let Some(text) = fs.read("/proc/cpuinfo") else { return (None, None) };
    let model = text.lines().find_map(|l| l.strip_prefix("model name")).and_then(|l| l.split_once(':')).map(|(_, v)| v.trim().to_string());
    let threads = text.lines().filter(|l| l.starts_with("processor")).count();
    (model, (threads > 0).then_some(threads))
}

fn memory(fs: &Sysfs) -> Option<String> {
    let text = fs.read("/proc/meminfo")?;
    let kb: f64 = text.lines().find_map(|l| l.strip_prefix("MemTotal:"))?.trim().trim_end_matches("kB").trim().parse().ok()?;
    Some(format!("{:.1} GiB", kb / 1024.0 / 1024.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{put, Dir};

    fn tree() -> Dir {
        let d = Dir::new();
        let r = d.path();
        put(r, "/sys/class/dmi/id/product_version", "IdeaPad Test 14\n");
        put(r, "/sys/class/dmi/id/product_name", "83XX\n");
        put(r, "/sys/class/dmi/id/sys_vendor", "LENOVO\n");
        put(r, "/sys/class/dmi/id/bios_version", "ABCD12WW\n");
        put(r, "/sys/class/dmi/id/product_serial", "SECRET-SERIAL\n");
        put(r, "/sys/class/dmi/id/product_uuid", "SECRET-UUID\n");
        put(r, "/etc/os-release", "NAME=\"Arch\"\nPRETTY_NAME=\"Arch Linux Test\"\n");
        put(r, "/proc/sys/kernel/osrelease", "7.0.0-test\n");
        put(r, "/proc/cpuinfo", "processor\t: 0\nmodel name\t: Test CPU @ 3GHz\nprocessor\t: 1\nmodel name\t: Test CPU @ 3GHz\n");
        put(r, "/proc/meminfo", "MemTotal:       16777216 kB\nMemFree: 1 kB\n");
        put(r, "/sys/class/power_supply/BAT0/type", "Battery\n");
        put(r, "/sys/class/power_supply/BAT0/manufacturer", "ACME\n");
        put(r, "/sys/class/power_supply/BAT0/serial_number", "BAT-SECRET\n");
        put(r, "/sys/class/power_supply/BAT0/energy_full_design", "57000000\n");
        put(r, "/sys/class/power_supply/BAT0/energy_full", "55500000\n");
        put(r, "/sys/class/power_supply/BAT0/cycle_count", "42\n");
        put(r, "/proc/modules", "ideapad_laptop 94208 0 - Live 0x0\namd_pmf 1 0 - Live 0x0\n");
        d
    }

    fn get<'a>(rows: &'a [InfoRow], group: &str, label: &str) -> Option<&'a str> {
        rows.iter().find(|r| r.group == group && r.label == label).map(|r| r.value.as_str())
    }

    #[test]
    fn reads_the_laptop_system_and_battery_facts() {
        let d = tree();
        let rows = system_info(&Sysfs::with_root(d.path()));
        assert_eq!(get(&rows, "Laptop", "Model"), Some("IdeaPad Test 14"));
        assert_eq!(get(&rows, "Laptop", "Machine type"), Some("83XX"));
        assert_eq!(get(&rows, "System", "Operating system"), Some("Arch Linux Test"));
        assert_eq!(get(&rows, "System", "Kernel"), Some("7.0.0-test"));
        assert_eq!(get(&rows, "System", "Processor"), Some("Test CPU @ 3GHz"));
        assert_eq!(get(&rows, "System", "Threads"), Some("2"));
        assert_eq!(get(&rows, "System", "Memory"), Some("16.0 GiB"));
        assert_eq!(get(&rows, "Battery", "Design capacity"), Some("57.0 Wh"));
        assert_eq!(get(&rows, "Battery", "Full capacity now"), Some("55.5 Wh"));
        assert_eq!(get(&rows, "Battery", "Charge cycles"), Some("42"));
    }

    #[test]
    fn never_reports_serial_numbers_or_ids() {
        let d = tree();
        let all: String = system_info(&Sysfs::with_root(d.path())).iter().map(|r| format!("{} {}\n", r.label, r.value)).collect();
        assert!(!all.contains("SECRET"), "{all}");
        assert!(!all.to_lowercase().contains("serial"));
        assert!(!all.to_lowercase().contains("uuid"));
    }

    #[test]
    fn reports_which_drivers_are_loaded_and_skips_what_is_missing() {
        let d = tree();
        let rows = system_info(&Sysfs::with_root(d.path()));
        assert!(get(&rows, "Drivers", "ideapad_laptop").unwrap().starts_with("loaded"));
        assert!(get(&rows, "Drivers", "lenovo_wmi_other").unwrap().starts_with("not loaded"));
        assert_eq!(get(&rows, "Laptop", "BIOS date"), None, "missing facts are skipped, not shown empty");
    }

    #[test]
    fn an_empty_machine_gives_only_the_driver_lines() {
        let d = Dir::new();
        let rows = system_info(&Sysfs::with_root(d.path()));
        assert!(rows.iter().all(|r| r.group == "Drivers"));
    }
}
