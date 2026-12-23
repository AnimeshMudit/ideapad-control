//! The clock test: keep chosen processors busy for a while and record how fast they really ran.
//!
//! It is ordinary load from ordinary threads of the user running it. It changes no setting and needs
//! no special rights; dropping the [`Run`] stops it.

use crate::cpu::{self, Core};
use crate::Sysfs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Which processors to load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Load {
    /// One processor. `None` picks the first fast one.
    One(Option<usize>),
    All,
    /// Every thread of the fastest kind of core.
    Fast,
    /// Every thread of the other cores.
    Compact,
}

impl Load {
    /// The processors this load means on this chip. Empty if there is nothing to load.
    pub fn targets(self, cores: &[Core]) -> Vec<usize> {
        let ids = |keep: &dyn Fn(&Core) -> bool| cores.iter().filter(|c| keep(c)).map(|c| c.id).collect::<Vec<_>>();
        match self {
            Load::One(Some(n)) => ids(&|c| c.id == n),
            Load::One(None) => cores.iter().find(|c| c.fast).map(|c| vec![c.id]).unwrap_or_default(),
            Load::All => ids(&|_| true),
            Load::Fast => ids(&|c| c.fast),
            Load::Compact => ids(&|c| !c.fast),
        }
    }

    pub fn label(self) -> String {
        match self {
            Load::One(Some(n)) => format!("One core (cpu{n})"),
            Load::One(None) => "One core".into(),
            Load::All => "All cores".into(),
            Load::Fast => "Fast cores".into(),
            Load::Compact => "Compact cores".into(),
        }
    }
}

pub const MIN_SECS: u64 = 5;
pub const MAX_SECS: u64 = 600;
const SAMPLE_EVERY: Duration = Duration::from_millis(250);

/// One moment of a test. `mhz` is the average over the loaded processors, `best_mhz` the fastest one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub at: f64,
    pub mhz: f64,
    pub best_mhz: f64,
    pub temp_c: Option<f64>,
    pub watts: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Summary {
    /// The highest clock any loaded processor showed.
    pub peak_mhz: f64,
    pub average_mhz: f64,
    /// Average over the last third, once heat and fans have caught up.
    pub settled_mhz: f64,
    pub hottest_c: Option<f64>,
    pub average_watts: Option<f64>,
}

pub fn summarise(samples: &[Sample]) -> Option<Summary> {
    if samples.is_empty() {
        return None;
    }
    let mean = |v: &mut dyn Iterator<Item = f64>| {
        let (sum, n) = v.fold((0.0, 0usize), |(s, n), x| (s + x, n + 1));
        (n > 0).then(|| sum / n as f64)
    };
    let tail = &samples[samples.len() * 2 / 3..];
    Some(Summary {
        peak_mhz: samples.iter().map(|s| s.best_mhz).fold(0.0, f64::max),
        average_mhz: mean(&mut samples.iter().map(|s| s.mhz))?,
        settled_mhz: mean(&mut tail.iter().map(|s| s.mhz))?,
        hottest_c: samples.iter().filter_map(|s| s.temp_c).reduce(f64::max),
        average_watts: mean(&mut samples.iter().filter_map(|s| s.watts)),
    })
}

/// A test in progress (or finished).
pub struct Run {
    pub load: Load,
    pub secs: u64,
    /// The processors being loaded.
    pub targets: Vec<usize>,
    /// The highest limit among them when the test started, in MHz.
    pub limit_mhz: f64,
    stop: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    samples: Arc<Mutex<Vec<Sample>>>,
    started: Instant,
}

/// Arithmetic the compiler cannot remove, on one processor, until told to stop.
fn spin(cpu: usize, stop: &AtomicBool) {
    let mut set = rustix::thread::CpuSet::new();
    set.set(cpu);
    // If the system refuses (a restricted cpuset), the load still runs, just not pinned.
    let _ = rustix::thread::sched_setaffinity(None, &set);
    let mut x = 1u64;
    while !stop.load(Ordering::Relaxed) {
        for _ in 0..100_000 {
            x = std::hint::black_box(x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1));
        }
    }
}

fn sample(fs: &Sysfs, targets: &[usize], at: f64) -> Option<Sample> {
    let loaded: Vec<f64> = cpu::cores(fs).iter().filter(|c| targets.contains(&c.id)).map(|c| c.now_mhz).collect();
    if loaded.is_empty() {
        return None;
    }
    Some(Sample {
        at,
        mhz: loaded.iter().sum::<f64>() / loaded.len() as f64,
        best_mhz: loaded.iter().copied().fold(0.0, f64::max),
        temp_c: cpu::temperature(fs),
        watts: cpu::package_watts(fs),
    })
}

impl Run {
    pub fn start(fs: Sysfs, load: Load, secs: u64) -> Result<Run, String> {
        if !(MIN_SECS..=MAX_SECS).contains(&secs) {
            return Err(format!("the test can run for {MIN_SECS} to {MAX_SECS} seconds"));
        }
        let cores = cpu::cores(&fs);
        if cores.is_empty() {
            return Err("this machine does not report processor clocks".into());
        }
        let targets = load.targets(&cores);
        if targets.is_empty() {
            return Err(format!("this processor has nothing to load for '{}'", load.label()));
        }
        let limit_mhz = cores.iter().filter(|c| targets.contains(&c.id)).map(|c| c.limit_mhz).fold(0.0, f64::max);
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let samples = Arc::new(Mutex::new(Vec::new()));
        let started = Instant::now();
        for &cpu in &targets {
            let stop = stop.clone();
            std::thread::spawn(move || spin(cpu, &stop));
        }
        {
            let (stop, done, samples, targets) = (stop.clone(), done.clone(), samples.clone(), targets.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) && started.elapsed() < Duration::from_secs(secs) {
                    std::thread::sleep(SAMPLE_EVERY);
                    if let Some(s) = sample(&fs, &targets, started.elapsed().as_secs_f64()) {
                        samples.lock().unwrap_or_else(|e| e.into_inner()).push(s);
                    }
                }
                stop.store(true, Ordering::Relaxed);
                done.store(true, Ordering::Release);
            });
        }
        Ok(Run { load, secs, targets, limit_mhz, stop, done, samples, started })
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn finished(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    pub fn elapsed(&self) -> f64 {
        self.started.elapsed().as_secs_f64().min(self.secs as f64)
    }

    pub fn latest(&self) -> Option<Sample> {
        self.samples.lock().unwrap_or_else(|e| e.into_inner()).last().copied()
    }

    pub fn summary(&self) -> Option<Summary> {
        summarise(&self.samples.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn core(id: usize, fast: bool) -> Core {
        Core { id, now_mhz: 0.0, limit_mhz: 0.0, max_mhz: 0.0, fast, primary: true }
    }

    #[test]
    fn each_load_picks_the_right_processors() {
        let c = [core(0, true), core(1, false), core(2, true)];
        assert_eq!(Load::One(None).targets(&c), [0]);
        assert_eq!(Load::One(Some(1)).targets(&c), [1]);
        assert_eq!(Load::One(Some(9)).targets(&c), [] as [usize; 0]);
        assert_eq!(Load::All.targets(&c), [0, 1, 2]);
        assert_eq!(Load::Fast.targets(&c), [0, 2]);
        assert_eq!(Load::Compact.targets(&c), [1]);
    }

    #[test]
    fn the_summary_reports_peak_average_and_the_settled_end() {
        let s = |mhz: f64, temp: f64| Sample { at: 0.0, mhz, best_mhz: mhz + 10.0, temp_c: Some(temp), watts: None };
        let got = summarise(&[s(5000.0, 70.0), s(4600.0, 100.0), s(4700.0, 99.0)]).unwrap();
        assert_eq!(got.peak_mhz, 5010.0);
        assert_eq!(got.settled_mhz, 4700.0);
        assert!((got.average_mhz - 4766.666).abs() < 1.0);
        assert_eq!((got.hottest_c, got.average_watts), (Some(100.0), None));
        assert_eq!(summarise(&[]), None);
    }

    #[test]
    fn lengths_outside_the_range_are_refused() {
        assert!(Run::start(Sysfs::with_root("/nonexistent"), Load::All, 1).is_err());
        assert!(Run::start(Sysfs::with_root("/nonexistent"), Load::All, 30).is_err());
    }
}
