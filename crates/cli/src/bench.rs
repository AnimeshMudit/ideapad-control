//! `ideapad-control bench`: the clock test from a terminal. Needs no daemon and no root.

use ideapad_control_core::bench::{Load, Run};
use ideapad_control_core::Sysfs;
use std::io::{IsTerminal, Write};
use std::process::ExitCode;
use std::time::Duration;

pub const DEFAULT_SECS: u64 = 30;

/// `--load` and `--core` as one choice. `--core` only goes with a one-core load.
pub fn parse_load(load: Option<&str>, core: Option<usize>) -> Result<Load, String> {
    let load = match load {
        None if core.is_some() => Load::One(core),
        None | Some("one") => Load::One(core),
        Some("all") => Load::All,
        Some("fast") => Load::Fast,
        Some("compact") => Load::Compact,
        Some(other) => return Err(format!("bench: --load must be one, all, fast or compact, got '{other}'")),
    };
    if core.is_some() && !matches!(load, Load::One(_)) {
        return Err("bench: --core only goes with --load one".into());
    }
    Ok(load)
}

pub fn run(fs: &Sysfs, load: Load, secs: u64) -> ExitCode {
    let run = match Run::start(fs.clone(), load, secs) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("bench: {e}");
            return ExitCode::from(1);
        }
    };
    let cpus = run.targets.len();
    println!("{}, {secs} s, {cpus} processor{} (Ctrl+C stops)", load.label(), if cpus == 1 { "" } else { "s" });
    let live = std::io::stdout().is_terminal();
    let n = |v: Option<f64>| v.map_or("n/a".to_string(), |v| format!("{v:.0}"));
    while !run.finished() {
        std::thread::sleep(Duration::from_millis(500));
        if let Some(s) = run.latest().filter(|_| live) {
            print!("\r{:>4.0} s  {:.2} GHz  {} °C  {} W   ", run.elapsed(), s.mhz / 1000.0, n(s.temp_c), n(s.watts));
            let _ = std::io::stdout().flush();
        }
    }
    if live {
        print!("\r{:40}\r", "");
    }
    let Some(s) = run.summary() else {
        eprintln!("bench: no readings were taken");
        return ExitCode::from(1);
    };
    println!("limit:     {:.2} GHz", run.limit_mhz / 1000.0);
    println!("peak:      {:.2} GHz", s.peak_mhz / 1000.0);
    println!("settled:   {:.2} GHz  (last third of the run)", s.settled_mhz / 1000.0);
    println!("average:   {:.2} GHz", s.average_mhz / 1000.0);
    println!("hottest:   {} °C", n(s.hottest_c));
    println!("avg power: {} W  (whole chip)", n(s.average_watts));
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_and_core_flags_combine_sensibly() {
        assert_eq!(parse_load(None, None), Ok(Load::One(None)));
        assert_eq!(parse_load(None, Some(2)), Ok(Load::One(Some(2))));
        assert_eq!(parse_load(Some("all"), None), Ok(Load::All));
        assert!(parse_load(Some("all"), Some(2)).is_err());
        assert!(parse_load(Some("everything"), None).is_err());
    }
}
