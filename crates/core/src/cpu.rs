//! Live processor readings for the Performance page and the clock test: every core's clock against
//! its limit, temperature, package power and the busiest programs. Reads only.

use crate::Sysfs;
use std::collections::HashMap;

const CPUS: &str = "/sys/devices/system/cpu";
const HWMON: &str = "/sys/class/hwmon";

/// One logical processor. Clocks are in MHz.
#[derive(Debug, Clone, PartialEq)]
pub struct Core {
    pub id: usize,
    pub now_mhz: f64,
    /// What the current power profile allows.
    pub limit_mhz: f64,
    /// What the chip can do at all.
    pub max_mhz: f64,
    /// Belongs to the fastest kind of core this chip has.
    pub fast: bool,
    /// First thread of its physical core.
    pub primary: bool,
}

/// Every online processor, in numeric order. Empty if the kernel exposes no clock scaling.
pub fn cores(fs: &Sysfs) -> Vec<Core> {
    let mut ids: Vec<usize> = fs.list(CPUS).iter().filter_map(|n| n.strip_prefix("cpu")?.parse().ok()).collect();
    ids.sort_unstable();
    let mut out: Vec<Core> = ids
        .into_iter()
        .filter_map(|id| {
            let dir = format!("{CPUS}/cpu{id}/cpufreq");
            let mhz = |f: &str| fs.read_i64(&format!("{dir}/{f}")).map(|k| k as f64 / 1000.0);
            let now_mhz = mhz("scaling_cur_freq")?;
            let limit_mhz = mhz("scaling_max_freq")?;
            let max_mhz = mhz("amd_pstate_max_freq").or_else(|| mhz("cpuinfo_max_freq")).unwrap_or(limit_mhz);
            let primary = fs
                .read(&format!("{CPUS}/cpu{id}/topology/thread_siblings_list"))
                .and_then(|l| l.split([',', '-']).next()?.parse::<usize>().ok())
                .is_none_or(|first| first == id);
            Some(Core { id, now_mhz, limit_mhz, max_mhz, fast: false, primary })
        })
        .collect();
    let best = out.iter().map(|c| c.max_mhz).fold(0.0, f64::max);
    for c in &mut out {
        c.fast = c.max_mhz >= best * 0.95;
    }
    out
}

fn hwmon(fs: &Sysfs, names: &[&str], files: &[&str]) -> Option<f64> {
    let chips = fs.list(HWMON);
    names.iter().find_map(|want| {
        let chip = chips.iter().find(|c| fs.read(&format!("{HWMON}/{c}/name")).as_deref() == Some(*want))?;
        files.iter().find_map(|f| fs.read_i64(&format!("{HWMON}/{chip}/{f}")).map(|v| v as f64))
    })
}

/// Processor temperature in °C.
pub fn temperature(fs: &Sysfs) -> Option<f64> {
    hwmon(fs, &["k10temp", "coretemp"], &["temp1_input"]).map(|v| v / 1000.0)
}

/// Power drawn by the chip (processor and built-in graphics) in watts, where the kernel reports it.
pub fn package_watts(fs: &Sysfs) -> Option<f64> {
    hwmon(fs, &["amdgpu"], &["power1_average", "power1_input"]).map(|v| v / 1_000_000.0)
}

/// CPU time used so far by every process: id -> (name, clock ticks).
pub type ProcSample = HashMap<u32, (String, u64)>;

/// Linux counts process time in these.
const TICKS_PER_SEC: f64 = 100.0;

pub fn proc_sample(fs: &Sysfs) -> ProcSample {
    fs.list("/proc")
        .iter()
        .filter_map(|n| {
            let pid: u32 = n.parse().ok()?;
            let stat = fs.read(&format!("/proc/{pid}/stat"))?;
            // "pid (name) state ..."; the name may itself hold spaces and brackets.
            let name = stat.get(stat.find('(')? + 1..stat.rfind(')')?)?.to_string();
            let rest: Vec<&str> = stat.get(stat.rfind(')')? + 1..)?.split_whitespace().collect();
            let used = rest.get(11)?.parse::<u64>().ok()? + rest.get(12)?.parse::<u64>().ok()?;
            Some((pid, (name, used)))
        })
        .collect()
}

/// The busiest programs between two samples `secs` apart: (name, percent of one core), with
/// processes of the same name added together.
pub fn busiest(before: &ProcSample, after: &ProcSample, secs: f64, count: usize) -> Vec<(String, f64)> {
    let mut total: HashMap<&str, u64> = HashMap::new();
    for (pid, (name, used)) in after {
        let Some((old_name, old)) = before.get(pid) else { continue };
        if old_name == name {
            *total.entry(name).or_default() += used.saturating_sub(*old);
        }
    }
    let mut out: Vec<(String, f64)> = total
        .into_iter()
        .map(|(n, t)| (n.to_string(), t as f64 / TICKS_PER_SEC / secs.max(0.001) * 100.0))
        .filter(|(_, p)| *p >= 0.5)
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out.truncate(count);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{put, Dir};

    #[test]
    fn cores_are_split_into_fast_and_compact_and_threads_into_primary_and_second() {
        let t = Dir::new();
        for (id, max, sib) in [(0, 5_090_000, "0,2"), (1, 3_500_000, "1,3"), (2, 5_090_000, "0,2"), (10, 3_500_000, "10")] {
            let d = format!("{CPUS}/cpu{id}");
            put(t.path(), &format!("{d}/cpufreq/scaling_cur_freq"), "2000000\n");
            put(t.path(), &format!("{d}/cpufreq/scaling_max_freq"), "2500000\n");
            put(t.path(), &format!("{d}/cpufreq/amd_pstate_max_freq"), &format!("{max}\n"));
            put(t.path(), &format!("{d}/topology/thread_siblings_list"), sib);
        }
        let c = cores(&Sysfs::with_root(t.path()));
        assert_eq!(c.iter().map(|c| c.id).collect::<Vec<_>>(), [0, 1, 2, 10]);
        assert_eq!(c.iter().map(|c| c.fast).collect::<Vec<_>>(), [true, false, true, false]);
        assert_eq!(c.iter().map(|c| c.primary).collect::<Vec<_>>(), [true, true, false, true]);
        assert_eq!((c[0].now_mhz, c[0].limit_mhz, c[0].max_mhz), (2000.0, 2500.0, 5090.0));
    }

    #[test]
    fn busiest_adds_up_processes_of_one_name_and_ignores_new_ones() {
        let s = |rows: &[(u32, &str, u64)]| rows.iter().map(|(p, n, t)| (*p, (n.to_string(), *t))).collect::<ProcSample>();
        let before = s(&[(1, "Discord", 100), (2, "Discord", 0), (3, "idle", 5)]);
        let after = s(&[(1, "Discord", 200), (2, "Discord", 100), (3, "idle", 5), (4, "new", 900)]);
        assert_eq!(busiest(&before, &after, 2.0, 5), [("Discord".to_string(), 100.0)]);
    }

    #[test]
    fn process_names_with_brackets_and_spaces_are_read_whole() {
        let t = Dir::new();
        put(t.path(), "/proc/42/stat", "42 (Web (x) Content) S 1 1 1 0 -1 0 0 0 0 0 30 12 0 0 20 0\n");
        assert_eq!(proc_sample(&Sysfs::with_root(t.path()))[&42], ("Web (x) Content".to_string(), 42));
    }
}
