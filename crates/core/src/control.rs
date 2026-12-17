//! Phase 2: validated, verified, revertible controls.
//!
//! Every control follows the same flow (see [`Control::apply`]):
//! parse -> detect -> read previous -> write -> read back -> restore on mismatch.
//! Callers never write to sysfs directly.

use crate::Sysfs;
use std::fmt;
use std::io;
use std::process::Command;

// ------------------------------------------------------------- errors

#[derive(Debug)]
pub enum Error {
    /// This machine doesn't expose the interface.
    Unsupported(&'static str),
    /// Input isn't one of the allowed values.
    Invalid { control: &'static str, got: String, allowed: &'static [&'static str] },
    /// The kernel refused the write for lack of privilege.
    Permission(String),
    Io(String),
    /// A helper program failed.
    Backend(String),
    /// Wrote a value but it didn't read back; `restored` says if rollback worked.
    Verify { expected: String, actual: String, restored: bool },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unsupported(c) => write!(f, "'{c}' is not supported on this machine"),
            Error::Invalid { control, got, allowed } => {
                write!(f, "'{got}' is not valid for '{control}' (allowed: {})", allowed.join(", "))
            }
            Error::Permission(p) => write!(f, "permission denied writing {p}; changing it needs the ideapad-controld service (or root)"),
            Error::Io(m) => write!(f, "I/O error: {m}"),
            Error::Backend(m) => write!(f, "{m}"),
            Error::Verify { expected, actual, restored } => write!(
                f,
                "wrote '{expected}' but read back '{actual}'; previous value {}",
                if *restored { "restored" } else { "could NOT be restored" }
            ),
        }
    }
}
impl std::error::Error for Error {}

pub(crate) fn map_io(path: &str, e: io::Error) -> Error {
    match e.kind() {
        io::ErrorKind::PermissionDenied => Error::Permission(path.to_string()),
        io::ErrorKind::NotFound => Error::Io(format!("{path} not found")),
        _ => Error::Io(format!("{path}: {e}")),
    }
}

// -------------------------------------------------------------- trait

/// What `apply` did.
#[derive(Debug, PartialEq, Eq)]
pub struct Applied {
    pub previous: String,
    pub current: String,
    /// False when the control already had the requested value (nothing written).
    pub changed: bool,
}

/// What `apply` *would* do, for `--dry-run`.
#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    pub control: &'static str,
    pub from: String,
    pub to: String,
    pub via: String,
}

pub trait Control {
    fn id(&self) -> &'static str;
    fn describe(&self) -> &'static str;
    /// Canonical values the control accepts.
    fn allowed(&self) -> &'static [&'static str];
    fn detect(&self, fs: &Sysfs) -> bool;
    fn current(&self, fs: &Sysfs) -> Result<String, Error>;
    /// The value to trust when checking a write took effect. Defaults to `current`; a control whose
    /// `current` is a fast shortcut overrides this with the authoritative (slower) source.
    fn verify_current(&self, fs: &Sysfs) -> Result<String, Error> {
        self.current(fs)
    }
    /// Normalise user input (aliases, case) to a canonical value, or reject it.
    fn parse(&self, input: &str) -> Result<String, Error>;
    /// Where/how the write happens, for dry-run output.
    fn via(&self) -> String;
    /// Should the daemon remember this setting and re-apply it at boot?
    /// Off for things another part of the system owns (e.g. the Fn key).
    fn persist(&self) -> bool { true }
    /// Raw write of a canonical value. Do not call directly; use `apply`.
    fn write(&self, fs: &Sysfs, canonical: &str) -> Result<(), Error>;
    /// The sysfs file `write` changes on this machine, if it writes one (the doctor checks the
    /// service is allowed to touch it). `None` for controls that go through another program.
    fn write_target(&self, _fs: &Sysfs) -> Option<String> {
        None
    }

    fn plan(&self, fs: &Sysfs, input: &str) -> Result<Plan, Error> {
        let to = self.parse(input)?;
        if !self.detect(fs) {
            return Err(Error::Unsupported(self.id()));
        }
        Ok(Plan { control: self.id(), from: self.current(fs)?, to, via: self.via() })
    }

    fn apply(&self, fs: &Sysfs, input: &str) -> Result<Applied, Error> {
        let to = self.parse(input)?;
        if !self.detect(fs) {
            return Err(Error::Unsupported(self.id()));
        }
        let previous = self.current(fs)?;
        if previous == to {
            return Ok(Applied { previous, current: to, changed: false });
        }
        self.write(fs, &to)?;
        let now = self.verify_current(fs)?;
        if now != to {
            let restored = self.write(fs, &previous).is_ok()
                && self.verify_current(fs).map(|c| c == previous).unwrap_or(false);
            return Err(Error::Verify { expected: to, actual: now, restored });
        }
        Ok(Applied { previous, current: now, changed: true })
    }
}

/// The sysfs-backed controls added after the first two. Shared by the CLI and daemon.
pub fn extra_controls() -> Vec<Box<dyn Control>> {
    vec![
        Box::new(more::BatteryChargeType),
        Box::new(more::CpuBoost),
        Box::new(more::KbdBacklight),
        Box::new(more::FnLock),
        Box::new(more::UsbCharging),
    ]
}

pub fn all_controls() -> Vec<Box<dyn Control>> {
    let mut v: Vec<Box<dyn Control>> = vec![Box::new(ConservationMode), Box::new(PowerProfile::new(Box::new(SystemRunner)))];
    v.extend(extra_controls());
    v
}

pub fn find_control(id: &str) -> Option<Box<dyn Control>> {
    all_controls().into_iter().find(|c| c.id() == id)
}

// ----------------------------------------------- conservation mode

use crate::platform::ideapad_file;

const CONSERVATION_ATTR: &str = "conservation_mode";

/// Lenovo battery conservation mode (caps charging around 55-60%) via `ideapad_acpi`.
pub struct ConservationMode;

impl Control for ConservationMode {
    fn id(&self) -> &'static str { "conservation" }
    fn describe(&self) -> &'static str { "Battery conservation mode (limits charge to extend battery lifespan)" }
    fn allowed(&self) -> &'static [&'static str] { &["on", "off"] }
    fn detect(&self, fs: &Sysfs) -> bool { ideapad_file(fs, CONSERVATION_ATTR).is_some() }

    fn current(&self, fs: &Sysfs) -> Result<String, Error> {
        let path = ideapad_file(fs, CONSERVATION_ATTR).ok_or(Error::Unsupported("conservation"))?;
        match fs.read(&path).as_deref() {
            Some("1") => Ok("on".into()),
            Some("0") => Ok("off".into()),
            Some(other) => Err(Error::Io(format!("unexpected value '{other}' in {path}"))),
            None => Err(Error::Io(format!("cannot read {path}"))),
        }
    }

    fn parse(&self, input: &str) -> Result<String, Error> {
        match input.trim().to_ascii_lowercase().as_str() {
            "on" | "1" | "true" | "enable" => Ok("on".into()),
            "off" | "0" | "false" | "disable" => Ok("off".into()),
            _ => Err(Error::Invalid { control: "conservation", got: input.into(), allowed: self.allowed() }),
        }
    }

    fn via(&self) -> String { format!("write to /sys/bus/platform/devices/VPC2004:*/{CONSERVATION_ATTR}") }

    fn write_target(&self, fs: &Sysfs) -> Option<String> { ideapad_file(fs, CONSERVATION_ATTR) }

    fn write(&self, fs: &Sysfs, canonical: &str) -> Result<(), Error> {
        let path = ideapad_file(fs, CONSERVATION_ATTR).ok_or(Error::Unsupported("conservation"))?;
        let raw = if canonical == "on" { "1" } else { "0" };
        fs.write(&path, raw).map_err(|e| map_io(&path, e))
    }
}

// ------------------------------------------------------ power profile

/// Runs a helper program. Abstracted so tests can mock it.
pub trait Runner {
    fn run(&self, program: &str, args: &[&str]) -> Result<String, String>;
}

pub struct SystemRunner;
impl Runner for SystemRunner {
    fn run(&self, program: &str, args: &[&str]) -> Result<String, String> {
        let out = Command::new(program).args(args).output().map_err(|e| format!("{program}: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            Err(format!("{program} {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()))
        }
    }
}

/// In-memory stand-in for `powerprofilesctl`. For `--dev` mode and demos only:
/// it never touches the real system.
pub struct FakeRunner {
    current: std::cell::RefCell<String>,
}

impl FakeRunner {
    pub fn new(initial: &str) -> Self {
        Self { current: std::cell::RefCell::new(initial.to_string()) }
    }
}

impl Runner for FakeRunner {
    fn run(&self, _program: &str, args: &[&str]) -> Result<String, String> {
        match args {
            ["get"] => Ok(self.current.borrow().clone()),
            ["set", p] => {
                *self.current.borrow_mut() = p.to_string();
                Ok(String::new())
            }
            other => Err(format!("fake runner: unexpected args {other:?}")),
        }
    }
}

/// Power profile through `power-profiles-daemon`, which already arbitrates the
/// kernel `platform_profile` providers. Shelling out is a Phase 2 stopgap;
/// Phase 3 replaces it with a direct D-Bus call (zbus).
///
/// Arguments are only ever drawn from the fixed allowed list, never raw input.
pub struct PowerProfile {
    runner: Box<dyn Runner>,
    /// `powerprofilesctl` has answered once. Asking costs a process spawn (~60 ms), and listing the
    /// controls happens every couple of seconds, so a positive answer is remembered.
    seen: std::cell::Cell<bool>,
}

/// What the kernel reports for the platform profile (the value power-profiles-daemon drives).
const PLATFORM_PROFILE: &str = "/sys/firmware/acpi/platform_profile";

impl PowerProfile {
    pub fn new(runner: Box<dyn Runner>) -> Self { Self { runner, seen: std::cell::Cell::new(false) } }

    fn ask_daemon(&self) -> Result<String, Error> {
        self.runner.run("powerprofilesctl", &["get"]).map_err(Error::Backend)
    }
}

impl Control for PowerProfile {
    fn id(&self) -> &'static str { "profile" }
    fn describe(&self) -> &'static str { "Power profile (power-saver / balanced / performance)" }
    fn allowed(&self) -> &'static [&'static str] { &["power-saver", "balanced", "performance"] }

    fn detect(&self, _fs: &Sysfs) -> bool {
        if self.seen.get() {
            return true;
        }
        let ok = self.runner.run("powerprofilesctl", &["get"]).is_ok();
        self.seen.set(ok);
        ok
    }

    /// Fast path: the kernel's platform profile, a file read instead of a process spawn. Anything it
    /// reports that we don't map (e.g. "custom" while two providers disagree) falls back to the daemon.
    fn current(&self, fs: &Sysfs) -> Result<String, Error> {
        if let Some(raw) = fs.read(PLATFORM_PROFILE) {
            if let Ok(canonical) = self.parse(raw.trim()) {
                return Ok(canonical);
            }
        }
        self.ask_daemon()
    }

    /// After a write, ask power-profiles-daemon itself: the kernel file is only a shortcut for reads.
    fn verify_current(&self, _fs: &Sysfs) -> Result<String, Error> {
        self.ask_daemon()
    }

    fn parse(&self, input: &str) -> Result<String, Error> {
        match input.trim().to_ascii_lowercase().as_str() {
            "power-saver" | "powersaver" | "low-power" | "saver" | "quiet" => Ok("power-saver".into()),
            "balanced" => Ok("balanced".into()),
            "performance" | "perf" => Ok("performance".into()),
            _ => Err(Error::Invalid { control: "profile", got: input.into(), allowed: self.allowed() }),
        }
    }

    fn via(&self) -> String { "powerprofilesctl set <profile>".into() }

    fn write(&self, fs: &Sysfs, canonical: &str) -> Result<(), Error> {
        // `canonical` always comes from `parse`, so it is one of `allowed()`.
        debug_assert!(self.allowed().contains(&canonical));
        self.runner.run("powerprofilesctl", &["set", canonical]).map(|_| ()).map_err(|msg| {
            // power-profiles-daemon's amd_pstate driver writes each CPU's `boost` file when it leaves
            // power-saver, and the kernel refuses (EINVAL) while boost is switched off globally.
            let boost_off = fs.read_i64("/sys/devices/system/cpu/cpufreq/boost") == Some(0);
            if boost_off && canonical != "power-saver" && msg.contains("boost") {
                Error::Backend(format!(
                    "can't switch to '{canonical}' while CPU boost is off (power-profiles-daemon needs it to apply that profile): turn CPU boost on first"
                ))
            } else {
                Error::Backend(msg)
            }
        })
    }
}

mod more;
#[cfg(test)]
mod tests;
