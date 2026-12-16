//! Hourly usage totals, kept for 35 days, for the insights page.
//!
//! Every sampler tick says what the battery was doing and which power profile was active. The
//! time since the previous tick is credited to *that previous tick's* state, in the hour it fell
//! in, as seconds and watt-hours:
//!
//! * On battery, the watts are the laptop's draw, so the energy is energy used.
//! * Plugged in, the watts are the rate the battery is being charged at: kept as "charged", never
//!   as usage (the system's own draw on AC is not measurable).
//!
//! Gaps longer than a few sample intervals (suspend, a restart) are never credited to anything.
//! The file `usage.csv` is rewritten every few minutes; a crash loses at most that much.

use ideapad_control_core::insights::{UsageRow, HOUR};
use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

pub const RETENTION_SECS: u64 = 35 * 24 * 3600;
const SAVE_EVERY_SECS: u64 = 300;
/// How far back "the recent draw" looks, for the time-remaining estimate.
const RECENT_SECS: u64 = 300;
/// Fewest ticks that make a recent-draw estimate.
const RECENT_MIN_TICKS: usize = 3;

/// One sampler reading, reduced to what usage needs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tick {
    pub ts: u64,
    pub discharging: bool,
    pub charging: bool,
    /// Battery power magnitude in watts; NaN if unknown.
    pub watts: f64,
    pub profile: &'static str,
}

/// Map the kernel's platform profile names (and anything unexpected) to the app's.
pub fn profile_name(raw: &str) -> &'static str {
    match raw.trim() {
        "low-power" | "power-saver" | "quiet" => "power-saver",
        "balanced" | "balanced-performance" => "balanced",
        "performance" => "performance",
        _ => "unknown",
    }
}

type Key = (u64, &'static str, bool);

struct Inner {
    rows: BTreeMap<Key, (f64, f64)>,
    last: Option<Tick>,
    recent: VecDeque<Tick>,
    last_saved: u64,
    dirty: bool,
    save_failed: bool,
}

pub struct Usage {
    inner: Mutex<Inner>,
    path: Option<PathBuf>,
    /// Longest time between two ticks that still counts as continuous.
    max_gap: u64,
}

fn line(k: &Key, v: &(f64, f64)) -> String {
    format!("{},{},{},{:.1},{:.4}\n", k.0, k.1, if k.2 { "b" } else { "p" }, v.0, v.1)
}

fn parse(line: &str) -> Option<(Key, (f64, f64))> {
    let f: Vec<&str> = line.trim().split(',').collect();
    if f.len() != 5 {
        return None;
    }
    let hour: u64 = f[0].parse().ok()?;
    let on_battery = match f[2] {
        "b" => true,
        "p" => false,
        _ => return None,
    };
    let (secs, wh): (f64, f64) = (f[3].parse().ok()?, f[4].parse().ok()?);
    if !secs.is_finite() || !wh.is_finite() || secs < 0.0 || wh < 0.0 || secs > 7200.0 {
        return None;
    }
    Some(((hour - hour % HOUR, profile_name(f[1]), on_battery), (secs, wh)))
}

impl Usage {
    /// Load `dir/usage.csv` (if any), dropping rows past retention and malformed lines.
    /// `interval` is the sampler interval: gaps above three of them are not credited.
    pub fn open(dir: Option<PathBuf>, now: u64, interval: u64) -> Self {
        let path = dir.map(|d| d.join("usage.csv"));
        let mut rows: BTreeMap<Key, (f64, f64)> = BTreeMap::new();
        if let Some(text) = path.as_ref().and_then(|p| fs::read_to_string(p).ok()) {
            let cutoff = now.saturating_sub(RETENTION_SECS);
            for (k, v) in text.lines().filter_map(parse).filter(|(k, _)| k.0 >= cutoff && k.0 <= now + HOUR) {
                let e = rows.entry(k).or_insert((0.0, 0.0));
                e.0 += v.0;
                e.1 += v.1;
            }
        }
        Usage {
            inner: Mutex::new(Inner { rows, last: None, recent: VecDeque::new(), last_saved: now, dirty: false, save_failed: false }),
            path,
            max_gap: (interval * 3).max(30),
        }
    }

    pub fn record(&self, tick: Tick) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(prev) = g.last {
            let dt = tick.ts.saturating_sub(prev.ts);
            if dt > 0 && dt <= self.max_gap {
                let hours = dt as f64 / 3600.0;
                let wh = if prev.watts.is_finite() && (prev.discharging || prev.charging) { prev.watts.max(0.0) * hours } else { 0.0 };
                let e = g.rows.entry((prev.ts - prev.ts % HOUR, prev.profile, prev.discharging)).or_insert((0.0, 0.0));
                e.0 += dt as f64;
                e.1 += wh;
                g.dirty = true;
            }
        }
        g.last = Some(tick);
        g.recent.push_back(tick);
        while g.recent.front().is_some_and(|t| t.ts + RECENT_SECS < tick.ts) {
            g.recent.pop_front();
        }
        if g.dirty && tick.ts.saturating_sub(g.last_saved) >= SAVE_EVERY_SECS {
            self.save(&mut g, tick.ts);
        }
    }

    /// All rows, oldest first.
    pub fn rows(&self) -> Vec<UsageRow> {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.rows
            .iter()
            .map(|(k, v)| UsageRow { hour: k.0, profile: k.1.to_string(), on_battery: k.2, secs: v.0, wh: v.1 })
            .collect()
    }

    /// Average draw in watts over the unbroken run of discharging ticks ending now, or NaN when
    /// not discharging (or too little data to say).
    pub fn recent_discharge_watts(&self, now: u64) -> f64 {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.last.is_none_or(|l| now.saturating_sub(l.ts) > self.max_gap) {
            return f64::NAN;
        }
        let run: Vec<f64> = g.recent.iter().rev().take_while(|t| t.discharging && t.watts.is_finite()).map(|t| t.watts).collect();
        if run.len() < RECENT_MIN_TICKS {
            return f64::NAN;
        }
        run.iter().sum::<f64>() / run.len() as f64
    }

    fn save(&self, g: &mut Inner, now: u64) {
        let Some(p) = &self.path else { return };
        let cutoff = now.saturating_sub(RETENTION_SECS);
        g.rows.retain(|k, _| k.0 >= cutoff);
        let body: String = g.rows.iter().map(|(k, v)| line(k, v)).collect();
        let result = (|| -> std::io::Result<()> {
            if let Some(dir) = p.parent() {
                fs::create_dir_all(dir)?;
            }
            let tmp = p.with_extension("tmp");
            fs::write(&tmp, body)?;
            fs::rename(tmp, p)
        })();
        match result {
            Ok(()) => {
                g.dirty = false;
                g.last_saved = now;
                g.save_failed = false;
            }
            Err(e) => {
                if !g.save_failed {
                    eprintln!("ideapad-controld: usage not saved to disk ({e}); keeping it in memory");
                }
                g.save_failed = true;
                g.last_saved = now; // do not retry on every tick
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1000 * HOUR + 100;

    fn tick(ts: u64, discharging: bool, charging: bool, watts: f64, profile: &'static str) -> Tick {
        Tick { ts, discharging, charging, watts, profile }
    }

    fn usage() -> Usage {
        Usage::open(None, T0, 10)
    }

    fn total(u: &Usage, on_battery: bool) -> (f64, f64) {
        u.rows().iter().filter(|r| r.on_battery == on_battery).fold((0.0, 0.0), |a, r| (a.0 + r.secs, a.1 + r.wh))
    }

    #[test]
    fn profile_names_are_normalised() {
        assert_eq!(profile_name("low-power\n"), "power-saver");
        assert_eq!(profile_name("balanced"), "balanced");
        assert_eq!(profile_name("performance"), "performance");
        assert_eq!(profile_name("custom"), "unknown");
        assert_eq!(profile_name(""), "unknown");
    }

    #[test]
    fn energy_on_battery_is_watts_times_time() {
        let u = usage();
        for i in 0..=360 {
            u.record(tick(T0 + i * 10, true, false, 10.0, "balanced")); // 1 hour at 10 W
        }
        let (secs, wh) = total(&u, true);
        assert_eq!(secs, 3600.0);
        assert!((wh - 10.0).abs() < 1e-9, "{wh}");
        assert_eq!(total(&u, false), (0.0, 0.0));
    }

    #[test]
    fn a_tick_credits_the_previous_ticks_state_so_a_change_is_not_back_dated() {
        let u = usage();
        u.record(tick(T0, true, false, 10.0, "balanced"));
        u.record(tick(T0 + 10, false, true, 40.0, "performance")); // 10 s were on battery at 10 W
        u.record(tick(T0 + 20, false, true, 40.0, "performance")); // 10 s plugged in, charging at 40 W
        let rows = u.rows();
        let b = rows.iter().find(|r| r.on_battery).unwrap();
        assert_eq!((b.profile.as_str(), b.secs), ("balanced", 10.0));
        assert!((b.wh - 10.0 * 10.0 / 3600.0).abs() < 1e-9);
        let p = rows.iter().find(|r| !r.on_battery).unwrap();
        assert_eq!((p.profile.as_str(), p.secs), ("performance", 10.0));
        assert!((p.wh - 40.0 * 10.0 / 3600.0).abs() < 1e-9, "charging energy is kept apart as 'charged'");
    }

    #[test]
    fn full_or_not_charging_on_the_charger_counts_time_but_no_energy() {
        let u = usage();
        u.record(tick(T0, false, false, 0.0, "balanced"));
        u.record(tick(T0 + 10, false, false, 0.0, "balanced"));
        assert_eq!(total(&u, false), (10.0, 0.0));
    }

    #[test]
    fn gaps_from_suspend_or_a_restart_are_never_credited() {
        let u = usage();
        u.record(tick(T0, true, false, 10.0, "balanced"));
        u.record(tick(T0 + 8 * 3600, true, false, 10.0, "balanced")); // slept for 8 hours
        assert_eq!(total(&u, true), (0.0, 0.0));
        u.record(tick(T0 + 8 * 3600 + 10, true, false, 10.0, "balanced"));
        assert_eq!(total(&u, true).0, 10.0, "counting resumes after the gap");
    }

    #[test]
    fn time_is_credited_to_the_hour_it_was_spent_in() {
        let u = usage();
        let end_of_hour = 1001 * HOUR;
        u.record(tick(end_of_hour - 20, true, false, 3600.0, "balanced"));
        u.record(tick(end_of_hour - 10, true, false, 3600.0, "balanced"));
        u.record(tick(end_of_hour, true, false, 3600.0, "balanced"));
        u.record(tick(end_of_hour + 10, true, false, 3600.0, "balanced"));
        let hours: Vec<u64> = u.rows().iter().map(|r| r.hour).collect();
        assert_eq!(hours, [1000 * HOUR, 1001 * HOUR]);
    }

    #[test]
    fn unknown_watts_count_time_but_not_energy_and_negative_watts_are_clamped() {
        let u = usage();
        u.record(tick(T0, true, false, f64::NAN, "balanced"));
        u.record(tick(T0 + 10, true, false, -5.0, "balanced"));
        u.record(tick(T0 + 20, true, false, 5.0, "balanced"));
        let (secs, wh) = total(&u, true);
        assert_eq!(secs, 20.0);
        assert_eq!(wh, 0.0);
    }

    #[test]
    fn totals_survive_a_restart_and_old_rows_are_pruned() {
        let dir = std::env::temp_dir().join(format!("ideapad-usage-{}-persist", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        {
            let u = Usage::open(Some(dir.clone()), T0, 10);
            for i in 0..=40 {
                u.record(tick(T0 + i * 10, true, false, 6.0, "balanced")); // crosses the save interval
            }
        }
        let u = Usage::open(Some(dir.clone()), T0 + 500, 10);
        let (secs, wh) = total(&u, true);
        assert!(secs >= 290.0, "saved at least up to the last save: {secs}");
        assert!(wh > 0.4);
        let far = Usage::open(Some(dir.clone()), T0 + RETENTION_SECS + 10 * HOUR, 10);
        assert!(far.rows().is_empty(), "rows older than 35 days are dropped");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_lines_lose_only_themselves() {
        let dir = std::env::temp_dir().join(format!("ideapad-usage-{}-corrupt", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let h = 1000 * HOUR;
        fs::write(
            dir.join("usage.csv"),
            format!("garbage\n{h},balanced,b,100.0,0.5\n{h},balanced,x,1,1\n{h},balanced,b,-5,1\n{h},balanced,b,nan,1\n{h},weird,p,60.0,0.0\n"),
        )
        .unwrap();
        let u = Usage::open(Some(dir.clone()), T0, 10);
        let rows = u.rows();
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(rows.iter().any(|r| r.profile == "unknown" && !r.on_battery), "an unrecognised profile is kept as unknown");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recent_draw_is_the_average_of_the_unbroken_discharging_run() {
        let u = usage();
        u.record(tick(T0, false, true, 40.0, "balanced")); // plugged in earlier
        for i in 1..=5 {
            u.record(tick(T0 + i * 10, true, false, 8.0 + i as f64, "balanced")); // 9..13 W
        }
        let w = u.recent_discharge_watts(T0 + 50);
        assert!((w - 11.0).abs() < 1e-9, "the charging tick is not part of the run: {w}");
        assert!(u.recent_discharge_watts(T0 + 50 + 3600).is_nan(), "stale data gives no estimate");
    }

    #[test]
    fn no_recent_draw_estimate_when_plugged_in_or_with_too_few_ticks() {
        let u = usage();
        u.record(tick(T0, true, false, 8.0, "balanced"));
        u.record(tick(T0 + 10, true, false, 8.0, "balanced"));
        assert!(u.recent_discharge_watts(T0 + 10).is_nan(), "two ticks is not enough");
        u.record(tick(T0 + 20, false, true, 30.0, "balanced"));
        assert!(u.recent_discharge_watts(T0 + 20).is_nan(), "plugged in now");
    }
}
