//! Background recording of sensor history and battery wear.
//!
//! * Samples: kept for [`RETENTION_SECS`], stored as CSV, compacted so the file
//!   cannot grow without bound.
//! * Health points: appended only when something changed (or once a day), so
//!   months of battery wear stay a few kilobytes.
//!
//! A failed disk write never stops sampling: history just stays in memory.

use std::collections::VecDeque;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use ideapad_control_core::history::{HealthPoint, Sample};

pub const RETENTION_SECS: u64 = 24 * 3600;
/// Hard cap on in-memory samples regardless of interval (≈ 1 per second for a day).
const MAX_SAMPLES: usize = 100_000;
const MAX_HEALTH: usize = 5_000;
/// Rewrite the file once this many lines have been appended since the last rewrite.
const COMPACT_AFTER: usize = 20_000;
/// Record a health point at least this often, even if nothing changed.
const HEALTH_MIN_INTERVAL: u64 = 24 * 3600;
/// Record a health point sooner if capacity moved by at least this much.
const HEALTH_MIN_DELTA_WH: f64 = 0.05;

struct Inner {
    samples: VecDeque<Sample>,
    health: Vec<HealthPoint>,
    appended: usize,
    write_failed: bool,
}

pub struct Recorder {
    inner: Mutex<Inner>,
    dir: Option<PathBuf>,
}

// ------------------------------------------------------------ CSV

fn fnum(v: f64) -> String {
    if v.is_nan() { String::new() } else { format!("{v}") }
}

fn sample_line(s: &Sample) -> String {
    format!(
        "{},{},{},{},{},{},{}\n",
        s.ts, fnum(s.cpu_c), fnum(s.gpu_c), fnum(s.gpu_w), fnum(s.bat_pct), fnum(s.bat_w), s.charging as u8
    )
}

fn pf(field: &str) -> Option<f64> {
    if field.is_empty() { Some(f64::NAN) } else { field.parse().ok() }
}

/// `None` for any malformed line, so a corrupt file loses only the bad lines.
fn parse_sample(line: &str) -> Option<Sample> {
    let f: Vec<&str> = line.trim().split(',').collect();
    if f.len() != 7 {
        return None;
    }
    Some(Sample {
        ts: f[0].parse().ok()?,
        cpu_c: pf(f[1])?,
        gpu_c: pf(f[2])?,
        gpu_w: pf(f[3])?,
        bat_pct: pf(f[4])?,
        bat_w: pf(f[5])?,
        charging: f[6] == "1",
    })
}

fn health_line(h: &HealthPoint) -> String {
    format!("{},{},{},{}\n", h.ts, h.full_wh, h.design_wh, h.cycles)
}

fn parse_health(line: &str) -> Option<HealthPoint> {
    let f: Vec<&str> = line.trim().split(',').collect();
    if f.len() != 4 {
        return None;
    }
    let (full_wh, design_wh): (f64, f64) = (f[1].parse().ok()?, f[2].parse().ok()?);
    if !full_wh.is_finite() || !design_wh.is_finite() {
        return None;
    }
    Some(HealthPoint { ts: f[0].parse().ok()?, full_wh, design_wh, cycles: f[3].parse().ok()? })
}

// ------------------------------------------------------- policy

/// Should `new` be written to the health log, given the most recent point?
pub fn should_record_health(last: Option<&HealthPoint>, new: &HealthPoint) -> bool {
    match last {
        None => true,
        Some(l) => {
            new.cycles != l.cycles
                || (new.full_wh - l.full_wh).abs() >= HEALTH_MIN_DELTA_WH
                || new.ts.saturating_sub(l.ts) >= HEALTH_MIN_INTERVAL
        }
    }
}

/// Average `samples` into at most `max_points` time buckets across `[from, to]`.
/// Empty buckets are skipped, so suspend gaps stay visible as gaps.
pub fn downsample(samples: &[Sample], from: u64, to: u64, max_points: usize) -> Vec<Sample> {
    if samples.len() <= max_points || max_points == 0 || to <= from {
        return samples.to_vec();
    }
    let width = ((to - from) as f64 / max_points as f64).max(1.0);
    let mut out: Vec<Sample> = Vec::new();
    let mut i = 0;
    while i < samples.len() {
        let bucket = (((samples[i].ts.saturating_sub(from)) as f64) / width) as u64;
        let mut j = i;
        while j < samples.len() && (((samples[j].ts.saturating_sub(from)) as f64) / width) as u64 == bucket {
            j += 1;
        }
        let chunk = &samples[i..j];
        let mean = |f: fn(&Sample) -> f64| {
            let v: Vec<f64> = chunk.iter().map(f).filter(|x| !x.is_nan()).collect();
            if v.is_empty() { f64::NAN } else { v.iter().sum::<f64>() / v.len() as f64 }
        };
        out.push(Sample {
            ts: chunk.iter().map(|s| s.ts).sum::<u64>() / chunk.len() as u64,
            cpu_c: mean(|s| s.cpu_c),
            gpu_c: mean(|s| s.gpu_c),
            gpu_w: mean(|s| s.gpu_w),
            bat_pct: mean(|s| s.bat_pct),
            bat_w: mean(|s| s.bat_w),
            charging: chunk.last().map(|s| s.charging).unwrap_or(false),
        });
        i = j;
    }
    out
}

// ------------------------------------------------------ recorder

impl Recorder {
    /// Load existing history from `dir` (if any) and drop anything older than the retention window.
    pub fn open(dir: Option<PathBuf>, now: u64) -> Self {
        let mut samples: VecDeque<Sample> = VecDeque::new();
        let mut health: Vec<HealthPoint> = Vec::new();
        if let Some(d) = &dir {
            if let Ok(text) = fs::read_to_string(d.join("samples.csv")) {
                let cutoff = now.saturating_sub(RETENTION_SECS);
                let mut v: Vec<Sample> = text.lines().filter_map(parse_sample).filter(|s| s.ts >= cutoff && s.ts <= now + 60).collect();
                v.sort_by_key(|s| s.ts);
                samples = v.into();
                while samples.len() > MAX_SAMPLES {
                    samples.pop_front();
                }
            }
            if let Ok(text) = fs::read_to_string(d.join("health.csv")) {
                health = text.lines().filter_map(parse_health).collect();
                health.sort_by_key(|h| h.ts);
                if health.len() > MAX_HEALTH {
                    health.drain(..health.len() - MAX_HEALTH);
                }
            }
        }
        let r = Recorder {
            inner: Mutex::new(Inner { samples, health, appended: 0, write_failed: false }),
            dir,
        };
        r.compact(); // drop pruned/corrupt lines from disk right away
        r
    }

    /// Record one sample and, if it is worth keeping, a health point.
    pub fn record(&self, s: Sample, h: Option<HealthPoint>) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.samples.push_back(s);
        let cutoff = s.ts.saturating_sub(RETENTION_SECS);
        while g.samples.front().is_some_and(|f| f.ts < cutoff) || g.samples.len() > MAX_SAMPLES {
            g.samples.pop_front();
        }
        let mut lines: Vec<(&str, String)> = vec![("samples.csv", sample_line(&s))];
        if let Some(h) = h {
            if should_record_health(g.health.last(), &h) {
                g.health.push(h);
                if g.health.len() > MAX_HEALTH {
                    g.health.remove(0);
                }
                lines.push(("health.csv", health_line(&h)));
            }
        }
        g.appended += 1;
        let need_compact = g.appended >= COMPACT_AFTER;
        if !self.append(&mut g, &lines) {
            return;
        }
        drop(g);
        if need_compact {
            self.compact();
        }
    }

    /// Samples from the last `window_secs`, reduced to at most `max_points`.
    pub fn history(&self, now: u64, window_secs: u64, max_points: usize) -> Vec<Sample> {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let from = now.saturating_sub(window_secs.min(RETENTION_SECS));
        let v: Vec<Sample> = g.samples.iter().copied().filter(|s| s.ts >= from).collect();
        downsample(&v, from, now, max_points)
    }

    pub fn health(&self) -> Vec<HealthPoint> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).health.clone()
    }

    // ----------------------------------------------------- disk

    /// Append lines; returns false (and remembers it) if the disk is unusable.
    fn append(&self, g: &mut Inner, lines: &[(&str, String)]) -> bool {
        let Some(dir) = &self.dir else { return true };
        let result = (|| -> std::io::Result<()> {
            fs::create_dir_all(dir)?;
            for (name, line) in lines {
                let mut f = fs::OpenOptions::new().create(true).append(true).open(dir.join(name))?;
                f.write_all(line.as_bytes())?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                g.write_failed = false;
                true
            }
            Err(e) => {
                if !g.write_failed {
                    eprintln!("ideapad-controld: history not saved to disk ({e}); keeping it in memory");
                }
                g.write_failed = true;
                false
            }
        }
    }

    /// Rewrite both files from memory (write-then-rename).
    fn compact(&self) {
        let Some(dir) = &self.dir else { return };
        let (samples, health) = {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            g.appended = 0;
            (g.samples.iter().map(sample_line).collect::<String>(), g.health.iter().map(health_line).collect::<String>())
        };
        let write = |name: &str, body: &str| -> std::io::Result<()> {
            fs::create_dir_all(dir)?;
            let tmp = dir.join(format!("{name}.tmp"));
            fs::write(&tmp, body)?;
            fs::rename(tmp, dir.join(name))
        };
        for (name, body) in [("samples.csv", samples), ("health.csv", health)] {
            if let Err(e) = write(name, &body) {
                eprintln!("ideapad-controld: could not compact {name}: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("ideapad-controld-hist-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            Tmp(p)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }

    fn s(ts: u64, cpu: f64) -> Sample {
        Sample { ts, cpu_c: cpu, gpu_c: 40.0, gpu_w: 5.0, bat_pct: 90.0, bat_w: 10.0, charging: false }
    }
    fn hp(ts: u64, full: f64, cycles: i64) -> HealthPoint {
        HealthPoint { ts, full_wh: full, design_wh: 60.0, cycles }
    }

    #[test]
    fn csv_round_trips_including_missing_values() {
        let mut x = s(100, 55.5);
        x.gpu_w = f64::NAN;
        x.charging = true;
        let back = parse_sample(&sample_line(&x)).unwrap();
        assert_eq!((back.ts, back.cpu_c, back.charging), (100, 55.5, true));
        assert!(back.gpu_w.is_nan(), "a missing value must stay missing, not become 0");
    }

    #[test]
    fn corrupt_lines_are_skipped_not_fatal() {
        assert!(parse_sample("garbage").is_none());
        assert!(parse_sample("1,2,3").is_none());
        assert!(parse_sample("x,1,1,1,1,1,0").is_none());
        assert!(parse_sample("1,abc,1,1,1,1,0").is_none());
        assert!(parse_health("1,inf,60,3").is_none(), "non-finite capacity is rejected");
        assert!(parse_health("1,50,60").is_none());
    }

    #[test]
    fn old_samples_are_pruned_by_age() {
        let r = Recorder::open(None, 0);
        r.record(s(1_000, 40.0), None);
        r.record(s(1_000 + RETENTION_SECS + 5, 41.0), None);
        let all = r.history(1_000 + RETENTION_SECS + 5, RETENTION_SECS, 1000);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].cpu_c, 41.0);
    }

    #[test]
    fn window_filters_to_recent_samples() {
        let r = Recorder::open(None, 0);
        for t in [100, 200, 300, 400] {
            r.record(s(t, t as f64), None);
        }
        let h = r.history(400, 150, 1000);
        assert_eq!(h.iter().map(|x| x.ts).collect::<Vec<_>>(), [300, 400]);
    }

    #[test]
    fn history_persists_across_restart_and_prunes_on_load() {
        let t = Tmp::new("persist");
        let now = 10_000_000;
        {
            let r = Recorder::open(Some(t.0.clone()), now);
            r.record(s(now - RETENTION_SECS - 50, 1.0), None); // will be pruned on reload
            r.record(s(now - 20, 50.0), Some(hp(now - 20, 60.0, 100)));
            r.record(s(now - 10, 51.0), None);
        }
        let r2 = Recorder::open(Some(t.0.clone()), now);
        let h = r2.history(now, RETENTION_SECS, 1000);
        assert_eq!(h.iter().map(|x| x.cpu_c).collect::<Vec<_>>(), [50.0, 51.0]);
        assert_eq!(r2.health().len(), 1);
        // and the file itself was rewritten without the pruned line
        let text = fs::read_to_string(t.0.join("samples.csv")).unwrap();
        assert_eq!(text.lines().count(), 2);
    }

    #[test]
    fn a_corrupt_file_loses_only_the_bad_lines() {
        let t = Tmp::new("corrupt");
        fs::create_dir_all(&t.0).unwrap();
        fs::write(t.0.join("samples.csv"), format!("{}\nnot,a,line\n\n{}", sample_line(&s(500, 1.0)).trim(), sample_line(&s(501, 2.0)))).unwrap();
        let r = Recorder::open(Some(t.0.clone()), 600);
        assert_eq!(r.history(600, 1000, 100).len(), 2);
    }

    #[test]
    fn health_is_recorded_only_when_it_changes_or_daily() {
        let r = Recorder::open(None, 0);
        r.record(s(1000, 40.0), Some(hp(1000, 60.00, 100)));
        r.record(s(1010, 40.0), Some(hp(1010, 60.00, 100)));       // identical: skipped
        r.record(s(1020, 40.0), Some(hp(1020, 60.02, 100)));       // tiny wobble: skipped
        assert_eq!(r.health().len(), 1);
        r.record(s(1030, 40.0), Some(hp(1030, 60.00, 101)));       // cycle count moved
        assert_eq!(r.health().len(), 2);
        r.record(s(1040, 40.0), Some(hp(1040, 59.90, 101)));       // capacity moved by 0.1 Wh
        assert_eq!(r.health().len(), 3);
        r.record(s(1040 + HEALTH_MIN_INTERVAL, 40.0), Some(hp(1040 + HEALTH_MIN_INTERVAL, 59.90, 101))); // daily heartbeat
        assert_eq!(r.health().len(), 4);
    }

    #[test]
    fn downsample_averages_and_keeps_gaps() {
        // 60 samples in the first minute, then a gap, then 60 more: bucket into ~12 points.
        let mut v: Vec<Sample> = (0..60).map(|t| s(t, 40.0)).collect();
        v.extend((600..660).map(|t| s(t, 60.0)));
        let d = downsample(&v, 0, 660, 11);
        assert!(d.len() <= 12 && d.len() >= 2, "got {}", d.len());
        assert!(d.iter().all(|p| p.cpu_c == 40.0 || p.cpu_c == 60.0), "buckets must not mix across the gap");
        let gap = d.windows(2).map(|w| w[1].ts - w[0].ts).max().unwrap();
        assert!(gap > 400, "the suspend-style gap must survive downsampling");
    }

    #[test]
    fn downsample_ignores_nan_when_averaging() {
        let mut a = s(0, 40.0);
        let b = s(1, f64::NAN);
        a.gpu_w = f64::NAN;
        let d = downsample(&[a, b, s(2, 50.0), s(3, 60.0)], 0, 4, 1);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].cpu_c, 50.0, "mean of 40, 50, 60 ignoring the NaN");
    }

    #[test]
    fn small_inputs_are_returned_untouched() {
        let v = vec![s(1, 1.0), s(2, 2.0)];
        assert_eq!(downsample(&v, 0, 10, 100), v);
    }

    #[test]
    fn unwritable_directory_keeps_history_in_memory() {
        // A path under a regular file can never be created as a directory.
        let t = Tmp::new("unwritable");
        fs::create_dir_all(&t.0).unwrap();
        let blocker = t.0.join("file");
        fs::write(&blocker, "x").unwrap();
        let r = Recorder::open(Some(blocker.join("sub")), 0);
        r.record(s(10, 42.0), None);
        r.record(s(11, 43.0), None);
        assert_eq!(r.history(11, 100, 100).len(), 2, "sampling must continue when the disk fails");
    }
}
