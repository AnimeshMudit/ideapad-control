//! Usage insights: pure arithmetic over the daemon's hourly usage rows.
//!
//! The daemon stores one [`UsageRow`] per (hour, power profile, battery-or-plugged). Everything
//! here is a function of those rows and a timestamp, so it is easy to test and needs no time
//! zones: windows are rolling ("the last 24 hours"), and hours are hours since the Unix epoch.
//!
//! "Energy used" is only meaningful on battery, where the battery's discharge rate *is* the
//! laptop's draw. While plugged in the battery only reports what it is being charged at, so
//! that is kept separately as "charged" and never counted as usage.

use std::collections::BTreeMap;

/// Seconds in an hour, the bucket size.
pub const HOUR: u64 = 3600;

/// One hour of one profile in one power state.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageRow {
    /// Start of the hour, seconds since the Unix epoch (a multiple of 3600).
    pub hour: u64,
    /// `power-saver`, `balanced`, `performance` or `unknown`.
    pub profile: String,
    pub on_battery: bool,
    /// Seconds this row covers (at most 3600).
    pub secs: f64,
    /// On battery: energy drawn from the battery. Plugged in: energy put into the battery. Wh.
    pub wh: f64,
}

/// The tuple the daemon sends over D-Bus: (hour start, profile, on battery, seconds, watt-hours).
impl From<(u64, String, bool, f64, f64)> for UsageRow {
    fn from((hour, profile, on_battery, secs, wh): (u64, String, bool, f64, f64)) -> Self {
        UsageRow { hour, profile, on_battery, secs, wh }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Totals {
    pub battery_secs: f64,
    /// Energy drawn from the battery, Wh.
    pub battery_wh: f64,
    pub plugged_secs: f64,
    /// Energy put into the battery while plugged in, Wh.
    pub charged_wh: f64,
}

impl Totals {
    fn add(&mut self, r: &UsageRow) {
        if r.on_battery {
            self.battery_secs += r.secs;
            self.battery_wh += r.wh;
        } else {
            self.plugged_secs += r.secs;
            self.charged_wh += r.wh;
        }
    }

    /// Average draw while on battery, in watts. `None` with under a minute of data.
    pub fn average_watts(&self) -> Option<f64> {
        (self.battery_secs >= 60.0).then(|| self.battery_wh * 3600.0 / self.battery_secs)
    }
}

/// Rows whose hour starts within the last `window_secs` (the current, partial hour included).
fn within<'a>(rows: &'a [UsageRow], now: u64, window_secs: u64) -> impl Iterator<Item = &'a UsageRow> {
    let from = now.saturating_sub(window_secs);
    rows.iter().filter(move |r| r.hour + HOUR > from && r.hour <= now)
}

/// Totals over the last `window_secs`.
pub fn totals(rows: &[UsageRow], now: u64, window_secs: u64) -> Totals {
    let mut t = Totals::default();
    within(rows, now, window_secs).for_each(|r| t.add(r));
    t
}

/// Totals per profile over the last `window_secs`, the profile with most battery time first.
/// Profiles with no time at all are left out.
pub fn by_profile(rows: &[UsageRow], now: u64, window_secs: u64) -> Vec<(String, Totals)> {
    let mut map: BTreeMap<&str, Totals> = BTreeMap::new();
    for r in within(rows, now, window_secs) {
        map.entry(r.profile.as_str()).or_default().add(r);
    }
    let mut v: Vec<(String, Totals)> = map
        .into_iter()
        .filter(|(_, t)| t.battery_secs + t.plugged_secs > 0.0)
        .map(|(p, t)| (p.to_string(), t))
        .collect();
    v.sort_by(|a, b| b.1.battery_secs.total_cmp(&a.1.battery_secs).then_with(|| a.0.cmp(&b.0)));
    v
}

/// Energy drawn on battery in each of the last `days` rolling 24-hour blocks, oldest first.
/// The last entry is the 24 hours ending now.
pub fn daily_battery_wh(rows: &[UsageRow], now: u64, days: usize) -> Vec<f64> {
    let day = 24 * HOUR;
    let mut out = vec![0.0; days];
    for r in rows.iter().filter(|r| r.on_battery && r.hour <= now) {
        let age = now - r.hour; // 0 for the current hour
        let block = (age / day) as usize;
        if block < days {
            out[days - 1 - block] += r.wh;
        }
    }
    out
}

/// Hours of battery life left at the recent draw. `None` when the draw is too small to be a
/// meaningful estimate (plugged in, idle, or unknown).
pub fn hours_remaining(energy_wh: f64, recent_watts: f64) -> Option<f64> {
    (energy_wh.is_finite() && recent_watts.is_finite() && energy_wh > 0.0 && recent_watts >= 0.5).then(|| energy_wh / recent_watts)
}

/// `2 h 05 m`, `45 m`, `3 d 4 h`; `0 m` for anything under a minute.
pub fn format_duration(secs: f64) -> String {
    let mins = (secs.max(0.0) / 60.0).round() as u64;
    let (d, h, m) = (mins / 1440, (mins % 1440) / 60, mins % 60);
    if d > 0 {
        format!("{d} d {h} h")
    } else if h > 0 {
        format!("{h} h {m:02} m")
    } else {
        format!("{m} m")
    }
}

/// The rows as CSV, oldest first, one header line.
pub fn to_csv(rows: &[UsageRow]) -> String {
    let mut sorted: Vec<&UsageRow> = rows.iter().collect();
    sorted.sort_by(|a, b| a.hour.cmp(&b.hour).then_with(|| a.profile.cmp(&b.profile)).then_with(|| b.on_battery.cmp(&a.on_battery)));
    let mut out = String::from("hour_start_unix,profile,power,seconds,watt_hours\n");
    for r in sorted {
        out.push_str(&format!(
            "{},{},{},{:.0},{:.3}\n",
            r.hour,
            r.profile,
            if r.on_battery { "battery" } else { "plugged_in_charging" },
            r.secs,
            r.wh
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(hour_index: u64, profile: &str, on_battery: bool, secs: f64, wh: f64) -> UsageRow {
        UsageRow { hour: hour_index * HOUR, profile: profile.into(), on_battery, secs, wh }
    }

    /// "Now" is 30 minutes into hour 1000.
    const NOW: u64 = 1000 * HOUR + 1800;

    #[test]
    fn totals_split_battery_from_plugged_and_never_mix_charged_into_used() {
        let rows = [row(1000, "balanced", true, 1800.0, 9.0), row(1000, "balanced", false, 600.0, 5.0), row(999, "performance", true, 3600.0, 36.0)];
        let t = totals(&rows, NOW, 24 * HOUR);
        assert_eq!((t.battery_secs, t.battery_wh), (5400.0, 45.0));
        assert_eq!((t.plugged_secs, t.charged_wh), (600.0, 5.0), "energy put into the battery is not usage");
        assert_eq!(t.average_watts(), Some(30.0), "45 Wh over 1.5 h");
    }

    #[test]
    fn windows_are_rolling_and_include_the_current_partial_hour() {
        let rows = [row(1000, "balanced", true, 1800.0, 9.0), row(990, "balanced", true, 3600.0, 10.0), row(900, "balanced", true, 3600.0, 99.0)];
        assert_eq!(totals(&rows, NOW, HOUR).battery_wh, 9.0, "only the current hour");
        assert_eq!(totals(&rows, NOW, 24 * HOUR).battery_wh, 19.0);
        assert_eq!(totals(&rows, NOW, 7 * 24 * HOUR).battery_wh, 118.0);
        let future = [row(1001, "balanced", true, 3600.0, 50.0)];
        assert_eq!(totals(&future, NOW, 24 * HOUR).battery_wh, 0.0, "rows from the future are ignored");
    }

    #[test]
    fn average_watts_needs_a_minute_of_data() {
        assert_eq!(totals(&[], NOW, HOUR).average_watts(), None);
        let t = totals(&[row(1000, "balanced", true, 30.0, 0.1)], NOW, HOUR);
        assert_eq!(t.average_watts(), None);
        let t = totals(&[row(1000, "balanced", true, 120.0, 0.5)], NOW, HOUR);
        assert_eq!(t.average_watts(), Some(15.0));
    }

    #[test]
    fn profiles_are_ranked_by_battery_time_and_empty_ones_dropped() {
        let rows = [
            row(1000, "performance", true, 600.0, 10.0),
            row(1000, "balanced", true, 1500.0, 10.0),
            row(999, "power-saver", false, 3600.0, 3.0),
            row(999, "unknown", true, 0.0, 0.0),
        ];
        let p = by_profile(&rows, NOW, 24 * HOUR);
        let names: Vec<_> = p.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["balanced", "performance", "power-saver"]);
        assert_eq!(p[0].1.average_watts(), Some(24.0));
    }

    #[test]
    fn daily_blocks_are_rolling_24_hour_periods_oldest_first() {
        let rows = [
            row(1000, "balanced", true, 100.0, 1.0),  // now: last block
            row(977, "balanced", true, 100.0, 2.0),   // 23 h ago: still the last block
            row(976, "balanced", true, 100.0, 4.0),   // 24 h ago: the block before
            row(900, "balanced", true, 100.0, 8.0),   // ~4 days ago
            row(1000, "balanced", false, 100.0, 64.0), // charging never counts
        ];
        let d = daily_battery_wh(&rows, NOW, 7);
        assert_eq!(d.len(), 7);
        assert_eq!(d[6], 3.0);
        assert_eq!(d[5], 4.0);
        assert_eq!(d[2], 8.0, "100 hours ago is block 4, which is index 2 of 7");
        assert_eq!(d.iter().sum::<f64>(), 15.0);
        assert!(daily_battery_wh(&[row(1, "x", true, 1.0, 5.0)], NOW, 7).iter().all(|v| *v == 0.0), "older than the range is dropped");
    }

    #[test]
    fn time_remaining_is_only_offered_for_a_meaningful_draw() {
        assert_eq!(hours_remaining(50.0, 10.0), Some(5.0));
        assert_eq!(hours_remaining(50.0, 0.2), None, "idle or plugged in");
        assert_eq!(hours_remaining(50.0, f64::NAN), None);
        assert_eq!(hours_remaining(0.0, 10.0), None);
        assert_eq!(hours_remaining(f64::NAN, 10.0), None);
    }

    #[test]
    fn durations_read_naturally() {
        assert_eq!(format_duration(0.0), "0 m");
        assert_eq!(format_duration(29.0), "0 m");
        assert_eq!(format_duration(45.0 * 60.0), "45 m");
        assert_eq!(format_duration(2.0 * 3600.0 + 5.0 * 60.0), "2 h 05 m");
        assert_eq!(format_duration(3.0 * 86400.0 + 4.0 * 3600.0), "3 d 4 h");
        assert_eq!(format_duration(-5.0), "0 m");
    }

    #[test]
    fn csv_is_sorted_labelled_and_has_a_header() {
        let rows = [row(5, "balanced", false, 100.0, 1.5), row(4, "performance", true, 59.6, 2.0), row(5, "balanced", true, 3600.0, 12.3456)];
        let csv = to_csv(&rows);
        let lines: Vec<_> = csv.lines().collect();
        assert_eq!(lines[0], "hour_start_unix,profile,power,seconds,watt_hours");
        assert_eq!(lines[1], format!("{},performance,battery,60,2.000", 4 * HOUR));
        assert_eq!(lines[2], format!("{},balanced,battery,3600,12.346", 5 * HOUR), "battery before plugged within an hour");
        assert_eq!(lines[3], format!("{},balanced,plugged_in_charging,100,1.500", 5 * HOUR));
    }
}
