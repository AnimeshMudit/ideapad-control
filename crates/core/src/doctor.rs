//! `ideapad-control doctor`: find out why a control is missing or refused, in plain words.
//!
//! Read-only and run as you. It checks that the pieces are installed, that the service runs and is
//! reachable, and, the failure that tests cannot see, that the service's sandbox lets it write the
//! files the detected controls write. Everything it looks at comes in through [`Sysfs`], a
//! [`Runner`] and the answer the command line got from the daemon, so tests can fake all three.

use crate::control::{Control, Runner};
use crate::platform::ideapad_dir;
use crate::Sysfs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    /// Something is missing but the app still works for the rest.
    Warn,
    /// A control or the whole service cannot work until this is fixed.
    Fail,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub level: Level,
    pub title: String,
    pub detail: String,
    /// What to do about it, when there is something to do.
    pub fix: Option<String>,
}

/// What the command line learned by asking the daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Daemon {
    Reachable,
    Unreachable(String),
}

pub const SERVICE: &str = "ideapad-controld";
/// Where each installed piece can be (the installer and the package use different places).
const UNIT: &[&str] = &["/etc/systemd/system/ideapad-controld.service", "/usr/lib/systemd/system/ideapad-controld.service"];
const BUS_POLICY: &[&str] = &["/etc/dbus-1/system.d/org.ideapadcontrol.Daemon1.conf", "/usr/share/dbus-1/system.d/org.ideapadcontrol.Daemon1.conf"];
const POLKIT: &[&str] = &["/usr/share/polkit-1/actions/org.ideapadcontrol.policy", "/etc/polkit-1/actions/org.ideapadcontrol.policy"];

fn boot_enabled(unit_file_state: &str) -> Check {
    match unit_file_state {
        "enabled" | "enabled-runtime" | "static" | "alias" => ok("Starts at boot", "enabled, and no start problem logged this boot"),
        other => check(Level::Warn, "Starts at boot", format!("the service is not enabled ({other}), so it only runs when started by hand"), Some("sudo systemctl enable --now ideapad-controld.service")),
    }
}

fn check(level: Level, title: &str, detail: impl Into<String>, fix: Option<&str>) -> Check {
    Check { level, title: title.to_string(), detail: detail.into(), fix: fix.map(str::to_string) }
}

fn ok(title: &str, detail: impl Into<String>) -> Check {
    check(Level::Ok, title, detail, None)
}

/// `Key=value` lines from `systemctl show`.
fn property<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
}

/// A path with symlinks followed, as the service's mount namespace sees it, shown relative to the
/// fake root in tests. Paths that do not exist are returned unchanged.
fn resolve(fs: &Sysfs, p: &str) -> String {
    let full = fs.path(p);
    match std::fs::canonicalize(&full) {
        Ok(real) => match real.strip_prefix(std::fs::canonicalize(fs.root()).unwrap_or_else(|_| fs.root().to_path_buf())) {
            Ok(rel) => format!("/{}", rel.display()),
            Err(_) => real.display().to_string(),
        },
        Err(_) => p.to_string(),
    }
}

/// Is `target` inside one of the writable `allowed` locations (both with symlinks followed)?
fn covered(fs: &Sysfs, target: &str, allowed: &[String]) -> Option<String> {
    let target = resolve(fs, target);
    allowed.iter().find(|a| Path::new(&target).starts_with(resolve(fs, a))).cloned()
}

pub fn diagnose(fs: &Sysfs, runner: &dyn Runner, daemon: &Daemon, controls: &[Box<dyn Control>]) -> Vec<Check> {
    let mut out = Vec::new();

    // 1. The installed pieces.
    let pieces = [("systemd service file", UNIT), ("D-Bus policy", BUS_POLICY), ("polkit action", POLKIT)];
    let missing: Vec<&str> = pieces.iter().filter(|(_, paths)| !paths.iter().any(|p| fs.exists(p))).map(|(n, _)| *n).collect();
    if missing.is_empty() {
        out.push(ok("Installed files", "service file, D-Bus policy and polkit action are in place"));
    } else {
        out.push(check(
            Level::Fail,
            "Installed files",
            format!("missing: {}", missing.join(", ")),
            Some("install the package, or run packaging/install.sh from the source folder with sudo"),
        ));
    }

    // 2. The service.
    let state = runner.run("systemctl", &["show", SERVICE, "-p", "LoadState", "-p", "ActiveState", "-p", "UnitFileState"]).unwrap_or_default();
    let (load, active) = (property(&state, "LoadState").unwrap_or("unknown"), property(&state, "ActiveState").unwrap_or("unknown"));
    if load == "not-found" {
        out.push(check(Level::Fail, "Service", "systemd does not know the service", Some("install it (see above), then run: sudo systemctl daemon-reload")));
    } else if active == "active" {
        out.push(ok("Service", "ideapad-controld is running"));
    } else {
        out.push(check(Level::Fail, "Service", format!("ideapad-controld is {active}"), Some("sudo systemctl enable --now ideapad-controld.service, then: journalctl -u ideapad-controld -n 30")));
    }

    // 2b. Does it start at boot? A start job systemd had to throw away leaves no trace except a line
    // in the journal, and the service simply is not running after every reboot.
    if load != "not-found" {
        let enabled = property(&state, "UnitFileState").unwrap_or("unknown");
        let journal = runner.run("journalctl", &["-b", "--no-pager", "-o", "cat", "--grep", "ordering cycle"]);
        match journal {
            Ok(text) => {
                let dropped = text.lines().find(|l| l.contains(SERVICE));
                // The log line outlives the fix: it stays until the next boot. Only call it a failure
                // while the loaded unit still orders itself after power-profiles-daemon.
                let still_ordered = runner.run("systemctl", &["show", SERVICE, "-p", "After"]).map(|o| o.contains("power-profiles-daemon.service")).unwrap_or(true);
                match dropped {
                    Some(line) if !still_ordered => out.push(check(
                        Level::Warn,
                        "Starts at boot",
                        format!("this boot's start job was dropped for an ordering cycle ({}), but the installed service file no longer has the cause", line.trim()),
                        Some("reboot once and run ideapad-control doctor again to confirm it now starts by itself"),
                    )),
                    Some(line) => out.push(check(
                        Level::Fail,
                        "Starts at boot",
                        format!("systemd dropped the service's start job this boot to break an ordering cycle: {}", line.trim()),
                        Some("the service file orders itself after power-profiles-daemon; use a version whose unit has no After=power-profiles-daemon.service (0.1.5 or later), or delete that line from /etc/systemd/system/ideapad-controld.service, then: sudo systemctl daemon-reload && sudo systemctl start ideapad-controld"),
                    )),
                    None => out.push(boot_enabled(enabled)),
                }
            }
            // journalctl exits 1 with no message when nothing matched.
            Err(e) if e.trim_end().ends_with(':') => out.push(boot_enabled(enabled)),
            Err(e) => out.push(check(Level::Warn, "Starts at boot", format!("could not read the boot log, so a start problem would not show here ({e})"), Some("run as a user in the systemd-journal group, or: journalctl -b -u ideapad-controld"))),
        }
    }

    // 3. Reaching it over D-Bus.
    match daemon {
        Daemon::Reachable => out.push(ok("Daemon answers", "the window and command line can reach it over D-Bus")),
        Daemon::Unreachable(why) => out.push(check(
            Level::Fail,
            "Daemon answers",
            format!("could not talk to it: {why}"),
            Some("if the service is running, the D-Bus policy may not be loaded: sudo systemctl reload dbus.service"),
        )),
    }

    // 4. Kernel support.
    let modules = fs.read("/proc/modules").unwrap_or_default();
    let driver = modules.lines().any(|l| l.split_whitespace().next() == Some("ideapad_laptop"));
    match (ideapad_dir(fs), driver) {
        (Some(_), _) => out.push(ok("IdeaPad driver", "the kernel exposes the IdeaPad platform device")),
        (None, true) => out.push(check(Level::Warn, "IdeaPad driver", "ideapad_laptop is loaded but created no VPC2004 device", Some("this model may need a newer kernel; run: ideapad-control report"))),
        (None, false) => out.push(check(
            Level::Warn,
            "IdeaPad driver",
            "ideapad_laptop is not loaded, so conservation mode, Fn lock and USB charging are not offered",
            Some("sudo modprobe ideapad_laptop (other controls still work)"),
        )),
    }

    // 5. The profile service.
    match runner.run("powerprofilesctl", &["get"]) {
        Ok(p) => out.push(ok("Power profiles", format!("power-profiles-daemon answers (current: {p})"))),
        Err(e) => out.push(check(
            Level::Warn,
            "Power profiles",
            format!("power-profiles-daemon did not answer: {e}"),
            Some("install and start it: sudo systemctl enable --now power-profiles-daemon.service (the power profile control needs it)"),
        )),
    }

    // 6. The sandbox: may the service write what each detected control writes?
    let rw = runner.run("systemctl", &["show", SERVICE, "-p", "ReadWritePaths"]).unwrap_or_default();
    let allowed: Vec<String> = property(&rw, "ReadWritePaths").unwrap_or("").split_whitespace().map(|p| p.trim_start_matches(['-', '+']).to_string()).collect();
    let detected: Vec<(&'static str, String)> = controls.iter().filter(|c| c.detect(fs)).filter_map(|c| c.write_target(fs).map(|t| (c.id(), t))).collect();
    if load == "not-found" || allowed.is_empty() {
        out.push(check(Level::Warn, "Service sandbox", "could not read the service's write allow-list, so writes were not checked", None));
    } else if detected.is_empty() {
        out.push(ok("Service sandbox", "no detected control writes a file"));
    } else {
        let mut blocked = Vec::new();
        for (id, target) in &detected {
            if covered(fs, target, &allowed).is_none() {
                blocked.push(format!("{id} writes {}", resolve(fs, target)));
            }
        }
        if blocked.is_empty() {
            out.push(ok("Service sandbox", format!("the service may write all {} detected controls' files", detected.len())));
        } else {
            out.push(check(
                Level::Fail,
                "Service sandbox",
                format!("the service is not allowed to write: {}", blocked.join("; ")),
                Some("add those locations to ReadWritePaths in ideapad-controld.service, then sudo systemctl daemon-reload && sudo systemctl restart ideapad-controld; and please open an issue with the output of: ideapad-control report"),
            ));
        }
    }

    // 7. Controls that were detected but cannot be read.
    let unreadable: Vec<String> = controls.iter().filter(|c| c.detect(fs)).filter_map(|c| c.current(fs).err().map(|e| format!("{}: {e}", c.id()))).collect();
    if unreadable.is_empty() {
        let n = controls.iter().filter(|c| c.detect(fs)).count();
        out.push(ok("Controls", format!("{n} controls detected and readable")));
    } else {
        out.push(check(Level::Warn, "Controls", format!("detected but unreadable: {}", unreadable.join("; ")), Some("run: ideapad-control report and open an issue")));
    }
    out
}

/// Process exit status: 1 if anything failed.
pub fn has_failure(checks: &[Check]) -> bool {
    checks.iter().any(|c| c.level == Level::Fail)
}

pub fn render(checks: &[Check]) -> String {
    let mut s = String::new();
    for c in checks {
        let tag = match c.level {
            Level::Ok => "  ok  ",
            Level::Warn => " warn ",
            Level::Fail => " FAIL ",
        };
        s.push_str(&format!("[{tag}] {}: {}\n", c.title, c.detail));
        if let Some(f) = &c.fix {
            s.push_str(&format!("         fix: {f}\n"));
        }
    }
    let (f, w) = (checks.iter().filter(|c| c.level == Level::Fail).count(), checks.iter().filter(|c| c.level == Level::Warn).count());
    s.push_str(&match (f, w) {
        (0, 0) => "\nAll checks passed.\n".to_string(),
        (0, w) => format!("\nNo failures, {w} warning(s).\n"),
        (f, w) => format!("\n{f} problem(s) need fixing, {w} warning(s).\n"),
    });
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::{extra_controls, ConservationMode};
    use crate::testutil::{put, Dir};

    struct Fake {
        load: &'static str,
        active: &'static str,
        rw: String,
        ppd: Result<String, String>,
        enabled: &'static str,
        after: &'static str,
        journal: Result<String, String>,
    }

    impl Runner for Fake {
        fn run(&self, program: &str, args: &[&str]) -> Result<String, String> {
            match (program, args) {
                ("systemctl", ["show", _, "-p", "LoadState", "-p", "ActiveState", "-p", "UnitFileState"]) => Ok(format!("LoadState={}\nActiveState={}\nUnitFileState={}", self.load, self.active, self.enabled)),
                ("systemctl", ["show", _, "-p", "After"]) => Ok(format!("After={}", self.after)),
                ("journalctl", ["-b", "--no-pager", "-o", "cat", "--grep", "ordering cycle"]) => self.journal.clone(),
                ("systemctl", ["show", _, "-p", "ReadWritePaths"]) => Ok(format!("ReadWritePaths={}", self.rw)),
                ("powerprofilesctl", ["get"]) => self.ppd.clone(),
                other => Err(format!("unexpected {other:?}")),
            }
        }
    }

    const RW_0_3: &str = "-/sys/bus/platform/devices/VPC2004:00 -/sys/bus/platform/devices/VPC2004:01 -/sys/class/power_supply/BAT0 -/sys/class/power_supply/BAT1 -/sys/devices/system/cpu/cpufreq -/sys/devices/system/cpu/intel_pstate";
    const RW_OLD: &str = "-/sys/bus/platform/devices/VPC2004:00 -/sys/class/power_supply/BAT0 -/sys/class/power_supply/BAT1 -/sys/devices/system/cpu/cpufreq";

    fn fake(rw: &str) -> Fake {
        Fake { load: "loaded", active: "active", rw: rw.to_string(), ppd: Ok("balanced".into()), enabled: "enabled", after: "dbus.service basic.target", journal: Err("journalctl -b --grep ordering cycle: ".into()) }
    }

    fn controls() -> Vec<Box<dyn Control>> {
        let mut v: Vec<Box<dyn Control>> = vec![Box::new(ConservationMode)];
        v.extend(extra_controls());
        v
    }

    /// An installed machine whose IdeaPad device is numbered `n`, with an AMD boost file.
    fn machine(n: &str) -> Dir {
        let d = Dir::new();
        let r = d.path();
        for f in [UNIT[0], BUS_POLICY[0], POLKIT[0]] {
            put(r, f, "x\n");
        }
        put(r, "/proc/modules", "ideapad_laptop 1 0 - Live 0x0\n");
        for a in ["conservation_mode", "fn_lock", "usb_charging"] {
            put(r, &format!("/sys/bus/platform/devices/VPC2004:{n}/{a}"), "0\n");
        }
        put(r, "/sys/class/power_supply/BAT0/type", "Battery\n");
        put(r, "/sys/class/power_supply/BAT0/charge_types", "[Fast] Standard Long_Life\n");
        put(r, "/sys/devices/system/cpu/cpufreq/boost", "1\n");
        d
    }

    fn run(d: &Dir, f: &Fake, daemon: &Daemon) -> Vec<Check> {
        diagnose(&Sysfs::with_root(d.path()), f, daemon, &controls())
    }

    fn level<'a>(checks: &'a [Check], title: &str) -> &'a Check {
        checks.iter().find(|c| c.title == title).unwrap_or_else(|| panic!("no check {title}: {checks:?}"))
    }

    #[test]
    fn a_healthy_machine_passes_everything() {
        let d = machine("00");
        let c = run(&d, &fake(RW_0_3), &Daemon::Reachable);
        assert!(c.iter().all(|c| c.level == Level::Ok), "{}", render(&c));
        assert!(!has_failure(&c));
        assert!(render(&c).ends_with("All checks passed.\n"));
    }

    #[test]
    fn the_030_bug_is_caught_a_device_the_service_may_not_write() {
        // IdeaPad numbered :01 but a service file that only knows :00 (what 0.1.3 shipped).
        let d = machine("01");
        let c = run(&d, &fake(RW_OLD), &Daemon::Reachable);
        let s = level(&c, "Service sandbox");
        assert_eq!(s.level, Level::Fail);
        for id in ["conservation", "fn-lock", "usb-charging"] {
            assert!(s.detail.contains(&format!("{id} writes /sys/bus/platform/devices/VPC2004:01/")), "{}", s.detail);
        }
        assert!(s.fix.as_deref().unwrap().contains("ReadWritePaths"));
        assert!(has_failure(&c));
    }

    #[test]
    fn an_intel_boost_switch_the_service_may_not_write_is_caught() {
        let d = Dir::new();
        for f in [UNIT[0], BUS_POLICY[0], POLKIT[0]] {
            put(d.path(), f, "x\n");
        }
        put(d.path(), "/sys/devices/system/cpu/intel_pstate/no_turbo", "0\n");
        let c = run(&d, &fake(RW_OLD), &Daemon::Reachable);
        let s = level(&c, "Service sandbox");
        assert_eq!(s.level, Level::Fail);
        assert!(s.detail.contains("cpu-boost writes /sys/devices/system/cpu/intel_pstate/no_turbo"), "{}", s.detail);
        assert!(!run(&d, &fake(RW_0_3), &Daemon::Reachable).iter().any(|c| c.title == "Service sandbox" && c.level == Level::Fail));
    }

    #[test]
    fn symlinked_sysfs_paths_are_compared_by_where_they_really_are() {
        // Like a real /sys: the bus and class paths are links into /sys/devices.
        let d = Dir::new();
        let r = d.path();
        for f in [UNIT[0], BUS_POLICY[0], POLKIT[0]] {
            put(r, f, "x\n");
        }
        put(r, "/sys/devices/platform/VPC2004:00/conservation_mode", "0\n");
        put(r, "/sys/devices/platform/VPC2004:00/leds/platform::kbd_backlight/brightness", "0\n");
        put(r, "/sys/devices/platform/VPC2004:00/leds/platform::kbd_backlight/max_brightness", "2\n");
        std::fs::create_dir_all(r.join("sys/bus/platform/devices")).unwrap();
        std::fs::create_dir_all(r.join("sys/class/leds")).unwrap();
        std::os::unix::fs::symlink("../../../devices/platform/VPC2004:00", r.join("sys/bus/platform/devices/VPC2004:00")).unwrap();
        std::os::unix::fs::symlink("../../devices/platform/VPC2004:00/leds/platform::kbd_backlight", r.join("sys/class/leds/platform::kbd_backlight")).unwrap();
        let c = run(&d, &fake("-/sys/bus/platform/devices/VPC2004:00"), &Daemon::Reachable);
        let s = level(&c, "Service sandbox");
        assert_eq!(s.level, Level::Ok, "{}", s.detail);
        assert!(s.detail.contains("2 detected controls"), "{}", s.detail);
        // Allowing only some other device leaves both blocked.
        let c = run(&d, &fake("-/sys/bus/platform/devices/VPC2004:09"), &Daemon::Reachable);
        assert_eq!(level(&c, "Service sandbox").level, Level::Fail);
    }

    #[test]
    fn a_machine_with_nothing_installed_says_what_to_do() {
        let d = Dir::new();
        let f = Fake { load: "not-found", active: "inactive", rw: String::new(), ppd: Err("not found".into()), ..fake("") };
        let c = run(&d, &f, &Daemon::Unreachable("no such name".into()));
        assert_eq!(level(&c, "Installed files").level, Level::Fail);
        assert!(level(&c, "Installed files").detail.contains("service file, D-Bus policy, polkit action"));
        assert_eq!(level(&c, "Service").level, Level::Fail);
        assert_eq!(level(&c, "Daemon answers").level, Level::Fail);
        assert_eq!(level(&c, "Service sandbox").level, Level::Warn, "cannot check what is not installed");
        assert!(render(&c).contains("fix: install the package"));
        assert!(has_failure(&c));
    }

    #[test]
    fn the_boot_cycle_that_kept_the_service_from_starting_is_caught() {
        // The real journal line from the laptop this was found on.
        let line = "multi-user.target: Job ideapad-controld.service/start deleted to break ordering cycle starting with multi-user.target/start";
        let d = machine("00");
        let f = Fake { active: "inactive", after: "dbus.service power-profiles-daemon.service", journal: Ok(format!("something else\n{line}\n")), ..fake(RW_0_3) };
        let c = run(&d, &f, &Daemon::Unreachable("no daemon".into()));
        let b = level(&c, "Starts at boot");
        assert_eq!(b.level, Level::Fail);
        assert!(b.detail.contains("deleted to break ordering cycle"), "{}", b.detail);
        assert!(b.fix.as_deref().unwrap().contains("After=power-profiles-daemon.service"));
        // A cycle that does not involve this service is not ours to report.
        let f = Fake { journal: Ok("multi-user.target: Job other.service/start deleted to break ordering cycle".into()), ..fake(RW_0_3) };
        assert_eq!(level(&run(&d, &f, &Daemon::Reachable), "Starts at boot").level, Level::Ok);
    }

    #[test]
    fn after_the_fix_the_old_boot_log_line_is_only_a_warning_until_the_next_reboot() {
        let line = "multi-user.target: Found ordering cycle: ideapad-controld.service/start after power-profiles-daemon.service/start";
        let d = machine("00");
        // The unit now loaded no longer has the cause, the service is running, but this boot's log still has the line.
        let f = Fake { journal: Ok(line.into()), ..fake(RW_0_3) };
        let c = run(&d, &f, &Daemon::Reachable);
        let b = level(&c, "Starts at boot");
        assert_eq!(b.level, Level::Warn);
        assert!(b.fix.as_deref().unwrap().contains("reboot"), "{:?}", b.fix);
        assert!(!has_failure(&c), "a fixed problem must not keep failing the doctor");
    }

    #[test]
    fn a_service_that_is_not_enabled_is_a_warning() {
        let d = machine("00");
        let f = Fake { enabled: "disabled", ..fake(RW_0_3) };
        let b = level(&run(&d, &f, &Daemon::Reachable), "Starts at boot").clone();
        assert_eq!(b.level, Level::Warn);
        assert!(b.detail.contains("disabled"));
    }

    #[test]
    fn an_unreadable_boot_log_is_admitted_rather_than_taken_as_all_clear() {
        let d = machine("00");
        let f = Fake { journal: Err("journalctl -b: Hint: You are currently not seeing messages from other users and the system.".into()), ..fake(RW_0_3) };
        let b = level(&run(&d, &f, &Daemon::Reachable), "Starts at boot").clone();
        assert_eq!(b.level, Level::Warn);
        assert!(b.detail.contains("could not read the boot log"));
    }

    #[test]
    fn a_stopped_service_and_an_unreachable_daemon_are_reported_separately() {
        let d = machine("00");
        let f = Fake { active: "failed", ..fake(RW_0_3) };
        let c = run(&d, &f, &Daemon::Unreachable("access denied".into()));
        assert!(level(&c, "Service").detail.contains("failed"));
        assert!(level(&c, "Daemon answers").detail.contains("access denied"));
        assert!(level(&c, "Service").fix.as_deref().unwrap().contains("journalctl"));
    }

    #[test]
    fn a_running_service_that_cannot_be_reached_points_at_the_bus_policy() {
        let d = machine("00");
        let c = run(&d, &fake(RW_0_3), &Daemon::Unreachable("timeout".into()));
        assert_eq!(level(&c, "Service").level, Level::Ok);
        assert!(level(&c, "Daemon answers").fix.as_deref().unwrap().contains("reload dbus"));
    }

    #[test]
    fn a_missing_power_profiles_daemon_is_a_warning_not_a_failure() {
        let d = machine("00");
        let f = Fake { ppd: Err("powerprofilesctl: not found".into()), ..fake(RW_0_3) };
        let c = run(&d, &f, &Daemon::Reachable);
        assert_eq!(level(&c, "Power profiles").level, Level::Warn);
        assert!(!has_failure(&c));
        assert!(render(&c).contains("No failures, 1 warning(s)."));
    }

    #[test]
    fn a_laptop_without_the_ideapad_driver_is_explained() {
        let d = Dir::new();
        for f in [UNIT[0], BUS_POLICY[0], POLKIT[0]] {
            put(d.path(), f, "x\n");
        }
        let c = run(&d, &fake(RW_0_3), &Daemon::Reachable);
        assert!(level(&c, "IdeaPad driver").detail.contains("not loaded"));
        put(d.path(), "/proc/modules", "ideapad_laptop 1 0 - Live 0x0\n");
        let c = run(&d, &fake(RW_0_3), &Daemon::Reachable);
        assert!(level(&c, "IdeaPad driver").detail.contains("created no VPC2004 device"));
    }

    #[test]
    fn an_unreadable_allow_list_is_a_warning_because_nothing_can_be_concluded() {
        let d = machine("00");
        let c = run(&d, &fake(""), &Daemon::Reachable);
        assert_eq!(level(&c, "Service sandbox").level, Level::Warn);
    }

    #[test]
    fn a_control_that_is_detected_but_unreadable_is_reported() {
        let d = machine("00");
        put(d.path(), "/sys/bus/platform/devices/VPC2004:00/fn_lock", "garbage\n");
        let c = run(&d, &fake(RW_0_3), &Daemon::Reachable);
        let s = level(&c, "Controls");
        assert_eq!(s.level, Level::Warn);
        assert!(s.detail.contains("fn-lock"), "{}", s.detail);
    }

    #[test]
    fn render_lists_the_fix_under_each_problem() {
        let c = vec![ok("A", "fine"), check(Level::Fail, "B", "broken", Some("do this"))];
        assert_eq!(render(&c), "[  ok  ] A: fine\n[ FAIL ] B: broken\n         fix: do this\n\n1 problem(s) need fixing, 0 warning(s).\n");
    }
}
