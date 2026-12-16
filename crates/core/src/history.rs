//! Compact, plottable snapshots extracted from a status report.
//!
//! A [`Sample`] is taken every few seconds for the live graphs; a
//! [`HealthPoint`] is taken rarely and tracks battery wear over months.
//! Missing values are `NaN` (for samples) so a missing sensor never
//! shows up as a fake zero on a chart.

use crate::{Reading, Value};

/// One moment in time. `ts` is seconds since the Unix epoch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub ts: u64,
    pub cpu_c: f64,
    pub gpu_c: f64,
    pub gpu_w: f64,
    pub bat_pct: f64,
    /// Battery power magnitude in watts (direction is given by `charging`).
    pub bat_w: f64,
    pub charging: bool,
}

/// Battery wear at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HealthPoint {
    pub ts: u64,
    pub full_wh: f64,
    pub design_wh: f64,
    pub cycles: i64,
}

impl HealthPoint {
    /// Full capacity as a percentage of design capacity (can exceed 100 on a new battery).
    pub fn health_pct(&self) -> f64 {
        if self.design_wh > 0.0 { self.full_wh * 100.0 / self.design_wh } else { f64::NAN }
    }
}

type Report<'a> = &'a [(&'static str, Vec<Reading>)];

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Float { v, .. } => Some(*v),
        Value::Int(i) => Some(*i as f64),
        _ => None,
    }
}

fn exact(report: Report, label: &str) -> Option<f64> {
    report.iter().flat_map(|(_, rs)| rs).find(|r| r.label == label).and_then(|r| num(&r.value))
}

/// First Battery-group reading whose label ends with `suffix` (e.g. " full capacity" -> "BAT0 full capacity").
fn battery<'a>(report: Report<'a>, suffix: &str) -> Option<&'a Reading> {
    report
        .iter()
        .filter(|(g, _)| *g == "Battery")
        .flat_map(|(_, rs)| rs)
        .find(|r| r.label.ends_with(suffix))
}

/// Energy in the battery right now in Wh: charge percent times full capacity.
pub fn battery_energy_wh(report: Report) -> Option<f64> {
    let pct = battery(report, " charge").and_then(|r| num(&r.value))?;
    let full = battery(report, " full capacity").and_then(|r| num(&r.value))?;
    (pct.is_finite() && full > 0.0).then(|| pct / 100.0 * full)
}

/// Is the battery discharging right now (as opposed to charging, full, or not charging)?
pub fn discharging(report: Report) -> bool {
    matches!(battery(report, " status").map(|r| &r.value), Some(Value::Text(s)) if s == "Discharging")
}

impl Sample {
    pub fn from_report(ts: u64, report: Report) -> Sample {
        let nan = f64::NAN;
        let roles = crate::roles::Roles::detect(report);
        Sample {
            ts,
            cpu_c: exact(report, roles.cpu_temp_label()).unwrap_or(nan),
            gpu_c: exact(report, roles.gpu_temp_label()).unwrap_or(nan),
            gpu_w: exact(report, roles.gpu_power_label()).unwrap_or(nan),
            bat_pct: battery(report, " charge").and_then(|r| num(&r.value)).unwrap_or(nan),
            bat_w: battery(report, " power draw").and_then(|r| num(&r.value)).unwrap_or(nan),
            charging: matches!(
                battery(report, " status").map(|r| &r.value),
                Some(Value::Text(s)) if s == "Charging"
            ),
        }
    }
}

impl HealthPoint {
    /// `None` when the machine reports no battery capacity (desktop, or a battery without energy data).
    pub fn from_report(ts: u64, report: Report) -> Option<HealthPoint> {
        let full_wh = battery(report, " full capacity").and_then(|r| num(&r.value))?;
        let design_wh = battery(report, " design capacity").and_then(|r| num(&r.value))?;
        let cycles = battery(report, " cycles").and_then(|r| num(&r.value)).map(|c| c as i64).unwrap_or(-1);
        Some(HealthPoint { ts, full_wh, design_wh, cycles })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report() -> Vec<(&'static str, Vec<Reading>)> {
        vec![
            (
                "Battery",
                vec![
                    Reading::text("Battery", "BAT0 status", "Charging"),
                    Reading::float("Battery", "BAT0 charge", 71.0, "%"),
                    Reading::int("Battery", "BAT0 cycles", 254),
                    Reading::float("Battery", "BAT0 full capacity", 60.76, "Wh"),
                    Reading::float("Battery", "BAT0 design capacity", 60.0, "Wh"),
                    Reading::float("Battery", "BAT0 power draw", 23.5, "W"),
                ],
            ),
            (
                "Sensors",
                vec![
                    Reading::float("Sensors", "k10temp Tctl", 47.5, "°C"),
                    Reading::float("Sensors", "amdgpu edge", 41.0, "°C"),
                    Reading::float("Sensors", "amdgpu package power", 6.4, "W"),
                ],
            ),
        ]
    }

    #[test]
    fn sample_extracts_every_field() {
        let s = Sample::from_report(1000, &report());
        assert_eq!(s.ts, 1000);
        assert_eq!((s.cpu_c, s.gpu_c, s.gpu_w), (47.5, 41.0, 6.4));
        assert_eq!((s.bat_pct, s.bat_w), (71.0, 23.5));
        assert!(s.charging);
    }

    #[test]
    fn an_intel_laptop_with_bat1_records_its_own_sensors() {
        let r = vec![
            ("Battery", vec![Reading::float("Battery", "BAT1 charge", 64.0, "%"), Reading::float("Battery", "BAT1 power draw", 9.5, "W"), Reading::text("Battery", "BAT1 status", "Discharging")]),
            ("Sensors", vec![Reading::float("Sensors", "coretemp Package id 0", 58.0, "°C")]),
        ];
        let s = Sample::from_report(7, &r);
        assert_eq!((s.cpu_c, s.bat_pct, s.bat_w), (58.0, 64.0, 9.5));
        assert!(s.gpu_c.is_nan() && s.gpu_w.is_nan(), "no GPU sensor: a gap, not a zero");
        assert!(!s.charging);
    }

    #[test]
    fn missing_sensors_are_nan_not_zero() {
        let s = Sample::from_report(5, &[]);
        assert!(s.cpu_c.is_nan() && s.gpu_c.is_nan() && s.gpu_w.is_nan());
        assert!(s.bat_pct.is_nan() && s.bat_w.is_nan());
        assert!(!s.charging);
    }

    #[test]
    fn battery_energy_is_charge_times_full_capacity() {
        let wh = battery_energy_wh(&report()).unwrap();
        assert!((wh - 0.71 * 60.76).abs() < 1e-9);
        assert_eq!(battery_energy_wh(&[]), None);
    }

    #[test]
    fn only_the_discharging_status_counts_as_discharging() {
        for (status, expect) in [("Charging", false), ("Discharging", true), ("Not charging", false), ("Full", false)] {
            let r = vec![("Battery", vec![Reading::text("Battery", "BAT0 status", status)])];
            assert_eq!(discharging(&r), expect, "{status}");
        }
        assert!(!discharging(&[]));
    }

    #[test]
    fn only_the_charging_status_counts_as_charging() {
        for (status, expect) in [("Charging", true), ("Discharging", false), ("Not charging", false), ("Full", false)] {
            let r = vec![("Battery", vec![Reading::text("Battery", "BAT0 status", status)])];
            assert_eq!(Sample::from_report(0, &r).charging, expect, "{status}");
        }
    }

    #[test]
    fn health_point_and_percentage() {
        let h = HealthPoint::from_report(7, &report()).unwrap();
        assert_eq!((h.full_wh, h.design_wh, h.cycles), (60.76, 60.0, 254));
        assert!((h.health_pct() - 101.2667).abs() < 0.001);
    }

    #[test]
    fn no_battery_means_no_health_point() {
        assert!(HealthPoint::from_report(0, &[]).is_none());
        // capacity without a design value is not enough to compute wear
        let r = vec![("Battery", vec![Reading::float("Battery", "BAT0 full capacity", 50.0, "Wh")])];
        assert!(HealthPoint::from_report(0, &r).is_none());
    }

    #[test]
    fn zero_design_capacity_gives_nan_not_infinity() {
        let h = HealthPoint { ts: 0, full_wh: 50.0, design_wh: 0.0, cycles: 0 };
        assert!(h.health_pct().is_nan());
    }
}
