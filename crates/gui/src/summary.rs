//! Numbers for the "Window summary" card, computed from the visible history.

use ideapad_control_client::SampleRow;

#[derive(Debug, Default, PartialEq)]
pub struct Summary {
    pub peak_cpu: Option<f64>,
    pub peak_gpu: Option<f64>,
    /// Average battery draw while on battery (samples taken while charging are ignored).
    pub avg_draw_w: Option<f64>,
    /// Hours until empty at the average draw, only when it can be estimated.
    pub remaining_h: Option<f64>,
}

fn peak(values: impl Iterator<Item = f64>) -> Option<f64> {
    values.filter(|v| v.is_finite()).fold(None, |m, v| Some(m.map_or(v, |m: f64| m.max(v))))
}

/// `charge_pct` and `full_wh` describe the battery right now; both are needed for the estimate.
pub fn summarize(samples: &[SampleRow], charge_pct: Option<f64>, full_wh: Option<f64>, discharging: bool) -> Summary {
    let draws: Vec<f64> = samples.iter().filter(|s| !s.6 && s.5.is_finite() && s.5 >= 0.0).map(|s| s.5).collect();
    let avg_draw_w = (!draws.is_empty()).then(|| draws.iter().sum::<f64>() / draws.len() as f64);
    // Below ~0.5 W the average is dominated by noise and the estimate would be absurd.
    let remaining_h = match (discharging, avg_draw_w, charge_pct, full_wh) {
        (true, Some(w), Some(p), Some(wh)) if w >= 0.5 && wh > 0.0 => Some(p / 100.0 * wh / w),
        _ => None,
    };
    Summary { peak_cpu: peak(samples.iter().map(|s| s.1)), peak_gpu: peak(samples.iter().map(|s| s.2)), avg_draw_w, remaining_h }
}

/// "7 h 42 m", "35 m", "99+ h".
pub fn fmt_hours(h: f64) -> String {
    if !h.is_finite() || h < 0.0 {
        return "n/a".into();
    }
    if h >= 99.0 {
        return "99+ h".into();
    }
    let total = (h * 60.0).round() as u64;
    match (total / 60, total % 60) {
        (0, m) => format!("{m} m"),
        (hh, m) => format!("{hh} h {m:02} m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cpu: f64, gpu: f64, bat_w: f64, charging: bool) -> SampleRow {
        (0, cpu, gpu, 5.0, 80.0, bat_w, charging)
    }

    #[test]
    fn peaks_and_average_draw() {
        let s = summarize(&[row(40.0, 35.0, 6.0, false), row(55.0, 38.0, 10.0, false)], Some(50.0), Some(60.0), true);
        assert_eq!((s.peak_cpu, s.peak_gpu), (Some(55.0), Some(38.0)));
        assert_eq!(s.avg_draw_w, Some(8.0));
        assert_eq!(s.remaining_h, Some(3.75)); // 50% of 60 Wh = 30 Wh at 8 W
    }

    #[test]
    fn charging_samples_are_not_counted_as_draw() {
        let s = summarize(&[row(40.0, 35.0, 30.0, true), row(41.0, 35.0, 6.0, false)], Some(50.0), Some(60.0), true);
        assert_eq!(s.avg_draw_w, Some(6.0));
    }

    #[test]
    fn no_estimate_while_charging_or_without_battery_data() {
        let rows = [row(40.0, 35.0, 8.0, false)];
        assert_eq!(summarize(&rows, Some(50.0), Some(60.0), false).remaining_h, None);
        assert_eq!(summarize(&rows, None, Some(60.0), true).remaining_h, None);
        assert_eq!(summarize(&rows, Some(50.0), None, true).remaining_h, None);
    }

    #[test]
    fn near_zero_draw_gives_no_estimate_instead_of_infinity() {
        assert_eq!(summarize(&[row(40.0, 35.0, 0.1, false)], Some(50.0), Some(60.0), true).remaining_h, None);
    }

    #[test]
    fn missing_values_are_ignored_and_empty_input_is_all_none() {
        let s = summarize(&[row(f64::NAN, f64::NAN, f64::NAN, false)], None, None, false);
        assert_eq!(s, Summary::default());
        assert_eq!(summarize(&[], None, None, false), Summary::default());
    }

    #[test]
    fn hours_format() {
        assert_eq!(fmt_hours(7.7), "7 h 42 m");
        assert_eq!(fmt_hours(0.5), "30 m");
        assert_eq!(fmt_hours(2.0), "2 h 00 m");
        assert_eq!(fmt_hours(120.0), "99+ h");
        assert_eq!(fmt_hours(f64::NAN), "n/a");
    }
}
