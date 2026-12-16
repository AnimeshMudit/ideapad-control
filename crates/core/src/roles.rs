//! Which reading plays which part on this machine.
//!
//! Sensor chips are named after the hardware: an AMD laptop has `k10temp` and `amdgpu`, an Intel
//! one `coretemp`, the battery may be `BAT0` or `BAT1`. The window, the history recorder and the
//! charts want "the CPU temperature" and "the battery charge", so this finds them by preference
//! instead of assuming one machine's names.

use crate::{Reading, Value};

type Report<'a> = &'a [(&'static str, Vec<Reading>)];

/// Preferred CPU temperature readings, best first. Anything else on a known CPU chip is the fallback.
const CPU_TEMP: &[&str] = &[
    "k10temp Tctl",
    "k10temp Tdie",
    "zenpower Tdie",
    "zenpower Tctl",
    "coretemp Package id 0",
    "cpu_thermal temp1",
    "soc_thermal temp1",
];
const CPU_CHIPS: &[&str] = &["k10temp ", "zenpower ", "coretemp "];
const GPU_TEMP: &[&str] = &["amdgpu edge", "amdgpu junction", "nouveau temp1", "nvidia temp1"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Roles {
    /// The battery's name as it appears in labels (`BAT0`).
    pub battery: Option<String>,
    pub cpu_temp: Option<String>,
    pub gpu_temp: Option<String>,
    pub gpu_power: Option<String>,
}

fn is_celsius(r: &Reading) -> bool {
    matches!(&r.value, Value::Float { unit, .. } if *unit == "°C")
}

fn labels<'a>(report: Report<'a>, group: &'a str) -> impl Iterator<Item = &'a Reading> {
    report.iter().filter(move |(g, _)| *g == group).flat_map(|(_, rs)| rs)
}

fn has(report: Report, group: &str, label: &str) -> bool {
    labels(report, group).any(|r| r.label == label)
}

impl Roles {
    pub fn detect(report: Report) -> Roles {
        let battery = labels(report, "Battery").find_map(|r| r.label.strip_suffix(" charge").map(str::to_string));

        let temps: Vec<&Reading> = labels(report, "Sensors").filter(|r| is_celsius(r)).collect();
        let pick = |wanted: &[&str]| wanted.iter().find(|w| temps.iter().any(|r| r.label == **w)).map(|w| w.to_string());
        let cpu_temp = pick(CPU_TEMP)
            .or_else(|| temps.iter().find(|r| CPU_CHIPS.iter().any(|c| r.label.starts_with(c))).map(|r| r.label.clone()))
            .or_else(|| temps.iter().find(|r| r.label == "acpitz temp1").map(|r| r.label.clone()));
        let gpu_temp = pick(GPU_TEMP);
        let gpu_power = has(report, "Sensors", "amdgpu package power").then(|| "amdgpu package power".to_string());
        Roles { battery, cpu_temp, gpu_temp, gpu_power }
    }

    /// `"BAT0 charge"`, `"BAT1 status"`, ... for this machine's battery (`BAT0` if it has none,
    /// so a lookup simply finds nothing).
    pub fn battery_label(&self, what: &str) -> String {
        format!("{} {what}", self.battery.as_deref().unwrap_or("BAT0"))
    }

    /// The label to look up for the CPU temperature, or one that will not be found.
    pub fn cpu_temp_label(&self) -> &str {
        self.cpu_temp.as_deref().unwrap_or("cpu temperature")
    }

    pub fn gpu_temp_label(&self) -> &str {
        self.gpu_temp.as_deref().unwrap_or("gpu temperature")
    }

    pub fn gpu_power_label(&self) -> &str {
        self.gpu_power.as_deref().unwrap_or("gpu power")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(label: &str, v: f64) -> Reading {
        Reading::float("Sensors", label, v, "°C")
    }

    fn report(battery: &[&str], sensors: Vec<Reading>) -> Vec<(&'static str, Vec<Reading>)> {
        let mut bat = Vec::new();
        for b in battery {
            bat.push(Reading::float("Battery", format!("{b} charge"), 50.0, "%"));
            bat.push(Reading::text("Battery", format!("{b} status"), "Discharging"));
        }
        vec![("Battery", bat), ("Sensors", sensors)]
    }

    #[test]
    fn an_amd_laptop_is_recognised() {
        let r = Roles::detect(&report(
            &["BAT0"],
            vec![temp("k10temp Tctl", 50.0), temp("amdgpu edge", 40.0), Reading::float("Sensors", "amdgpu package power", 6.0, "W"), temp("nvme Composite", 35.0)],
        ));
        assert_eq!(r.battery.as_deref(), Some("BAT0"));
        assert_eq!((r.cpu_temp_label(), r.gpu_temp_label(), r.gpu_power_label()), ("k10temp Tctl", "amdgpu edge", "amdgpu package power"));
        assert_eq!(r.battery_label("charge"), "BAT0 charge");
    }

    #[test]
    fn an_intel_laptop_with_bat1_and_no_gpu_sensor_is_recognised() {
        let r = Roles::detect(&report(&["BAT1"], vec![temp("coretemp Package id 0", 61.0), temp("coretemp Core 0", 58.0), temp("acpitz temp1", 40.0), temp("nvme Composite", 35.0)]));
        assert_eq!(r.battery_label("status"), "BAT1 status");
        assert_eq!(r.cpu_temp_label(), "coretemp Package id 0");
        assert!(r.gpu_temp.is_none() && r.gpu_power.is_none(), "no GPU sensor is not an error");
        assert_eq!(r.gpu_temp_label(), "gpu temperature", "a label nothing matches");
    }

    #[test]
    fn the_preferred_cpu_reading_wins_over_the_others() {
        let r = Roles::detect(&report(&[], vec![temp("acpitz temp1", 40.0), temp("k10temp Tccd1", 49.0), temp("k10temp Tdie", 52.0), temp("k10temp Tctl", 52.0)]));
        assert_eq!(r.cpu_temp_label(), "k10temp Tctl");
        let r = Roles::detect(&report(&[], vec![temp("acpitz temp1", 40.0), temp("k10temp Tccd1", 49.0)]));
        assert_eq!(r.cpu_temp_label(), "k10temp Tccd1", "any reading on a known CPU chip beats the generic ACPI one");
        let r = Roles::detect(&report(&[], vec![temp("acpitz temp1", 40.0)]));
        assert_eq!(r.cpu_temp_label(), "acpitz temp1", "the generic ACPI zone is the last resort");
    }

    #[test]
    fn a_machine_with_nothing_recognisable_gets_roles_that_match_nothing() {
        let r = Roles::detect(&[]);
        assert_eq!(r, Roles::default());
        assert_eq!(r.battery_label("charge"), "BAT0 charge");
        assert_eq!(r.cpu_temp_label(), "cpu temperature");
    }

    #[test]
    fn only_temperatures_count_as_temperatures() {
        let rpm = Reading::int("Sensors", "k10temp Tctl", 3000); // a fan reading with a temperature-like label
        let r = Roles::detect(&report(&[], vec![rpm]));
        assert_eq!(r.cpu_temp, None);
    }

    #[test]
    fn with_two_batteries_the_first_is_used() {
        let r = Roles::detect(&report(&["BAT0", "BAT1"], vec![]));
        assert_eq!(r.battery.as_deref(), Some("BAT0"));
    }

    #[test]
    fn readings_in_the_wrong_group_are_ignored() {
        let rep = vec![("Other", vec![Reading::float("Other", "BAT9 charge", 5.0, "%"), temp("k10temp Tctl", 1.0)])];
        assert_eq!(Roles::detect(&rep), Roles::default());
    }
}
