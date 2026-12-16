//! Opt-in frame-cost counters for developers: run with `IDEAPAD_PERF=1` and every ~2 seconds the GUI
//! prints how often `update`, `view` and chart painting ran and how long they took. Off (and free of
//! cost beyond one cached flag check) otherwise.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::OnceLock;
use std::time::Instant;

#[derive(Clone, Copy)]
pub enum Kind {
    Update = 0,
    View = 1,
    Paint = 2,
}
const NAMES: [&str; 3] = ["update", "view", "chart paint"];

struct Counter {
    n: AtomicU64,
    total_us: AtomicU64,
    max_us: AtomicU64,
}
const ZERO: Counter = Counter { n: AtomicU64::new(0), total_us: AtomicU64::new(0), max_us: AtomicU64::new(0) };
static COUNTERS: [Counter; 3] = [ZERO; 3];

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("IDEAPAD_PERF").is_some_and(|v| v != "0"))
}

/// Start timing; pass the result to [`end`].
pub fn start() -> Option<Instant> {
    enabled().then(Instant::now)
}

pub fn end(kind: Kind, started: Option<Instant>) {
    let Some(t) = started else { return };
    let us = t.elapsed().as_micros() as u64;
    let c = &COUNTERS[kind as usize];
    c.n.fetch_add(1, Relaxed);
    c.total_us.fetch_add(us, Relaxed);
    c.max_us.fetch_max(us, Relaxed);
}

/// Print and reset the counters (call about every 2 seconds).
pub fn report() {
    if !enabled() {
        return;
    }
    let mut line = String::from("perf (last ~2 s):");
    for (i, name) in NAMES.iter().enumerate() {
        let c = &COUNTERS[i];
        let n = c.n.swap(0, Relaxed);
        let total = c.total_us.swap(0, Relaxed);
        let max = c.max_us.swap(0, Relaxed);
        let avg = if n > 0 { total as f64 / n as f64 / 1000.0 } else { 0.0 };
        line.push_str(&format!("  {name}: {n}x avg {avg:.2} ms max {:.2} ms |", max as f64 / 1000.0));
    }
    eprintln!("{line}");
}
