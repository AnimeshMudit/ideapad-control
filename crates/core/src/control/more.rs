//! Additional sysfs-backed controls: battery charge type, CPU boost,
//! keyboard backlight and Fn lock. Same contract as the first two controls:
//! validate, write, read back (see `Control::apply`).

use super::{map_io, Control, Error};
use crate::platform::{boost_is_on, boost_switch, ideapad_file};
use crate::Sysfs;

const POWER_SUPPLY: &str = "/sys/class/power_supply";
const LEDS: &str = "/sys/class/leds";

fn parse_on_off(control: &'static str, allowed: &'static [&'static str], input: &str) -> Result<String, Error> {
    match input.trim().to_ascii_lowercase().as_str() {
        "on" | "1" | "true" | "enable" => Ok("on".into()),
        "off" | "0" | "false" | "disable" => Ok("off".into()),
        _ => Err(Error::Invalid { control, got: input.into(), allowed }),
    }
}

fn read_on_off(fs: &Sysfs, path: &str) -> Result<String, Error> {
    match fs.read(path).as_deref() {
        Some("1") => Ok("on".into()),
        Some("0") => Ok("off".into()),
        Some(other) => Err(Error::Io(format!("unexpected value '{other}' in {path}"))),
        None => Err(Error::Io(format!("cannot read {path}"))),
    }
}

fn write_on_off(fs: &Sysfs, path: &str, canonical: &str) -> Result<(), Error> {
    fs.write(path, if canonical == "on" { "1" } else { "0" }).map_err(|e| map_io(path, e))
}

// ------------------------------------------------------- charge type

/// Battery charge type (`charge_types` on the battery): Fast, Standard or Long Life.
/// The kernel lists the options with the active one in brackets: `[Fast] Standard Long_Life`.
pub struct BatteryChargeType;

impl BatteryChargeType {
    /// The first battery that exposes `charge_types`.
    fn path(fs: &Sysfs) -> Option<String> {
        fs.list(POWER_SUPPLY).into_iter().find_map(|n| {
            let base = format!("{POWER_SUPPLY}/{n}");
            let is_battery = fs.read(&format!("{base}/type")).as_deref() == Some("Battery");
            (is_battery && fs.exists(&format!("{base}/charge_types"))).then(|| format!("{base}/charge_types"))
        })
    }

    fn kernel_name(canonical: &str) -> &'static str {
        match canonical {
            "fast" => "Fast",
            "standard" => "Standard",
            _ => "Long_Life",
        }
    }
}

fn canon_charge(kernel: &str) -> String {
    kernel.to_ascii_lowercase().replace('_', "-")
}

impl Control for BatteryChargeType {
    fn id(&self) -> &'static str { "charge-type" }
    fn describe(&self) -> &'static str { "Battery charge type (fast / standard / long-life)" }
    fn allowed(&self) -> &'static [&'static str] { &["fast", "standard", "long-life"] }
    fn detect(&self, fs: &Sysfs) -> bool { Self::path(fs).is_some() }

    fn current(&self, fs: &Sysfs) -> Result<String, Error> {
        let p = Self::path(fs).ok_or(Error::Unsupported("charge-type"))?;
        let raw = fs.read(&p).ok_or_else(|| Error::Io(format!("cannot read {p}")))?;
        raw.split_whitespace()
            .find_map(|t| t.strip_prefix('[')?.strip_suffix(']'))
            .map(canon_charge)
            .ok_or_else(|| Error::Io(format!("no active charge type in '{raw}'")))
    }

    fn parse(&self, input: &str) -> Result<String, Error> {
        match input.trim().to_ascii_lowercase().as_str() {
            "fast" => Ok("fast".into()),
            "standard" => Ok("standard".into()),
            "long-life" | "long_life" | "longlife" | "long" => Ok("long-life".into()),
            _ => Err(Error::Invalid { control: "charge-type", got: input.into(), allowed: self.allowed() }),
        }
    }

    fn via(&self) -> String { format!("write to {POWER_SUPPLY}/<battery>/charge_types") }

    fn write_target(&self, fs: &Sysfs) -> Option<String> { Self::path(fs) }

    fn write(&self, fs: &Sysfs, canonical: &str) -> Result<(), Error> {
        let p = Self::path(fs).ok_or(Error::Unsupported("charge-type"))?;
        let kernel = Self::kernel_name(canonical);
        // Only write what the firmware actually offers on this machine.
        let offered = fs.read(&p).unwrap_or_default();
        let ok = offered.split_whitespace().any(|t| t.trim_matches(|c| c == '[' || c == ']') == kernel);
        if !ok {
            return Err(Error::Io(format!("'{kernel}' is not offered by this battery (offers: {offered})")));
        }
        fs.write(&p, kernel).map_err(|e| map_io(&p, e))
    }
}

// --------------------------------------------------------- CPU boost

/// CPU boost clocks on/off (`cpufreq/boost`). Off trades peak speed for heat and battery.
pub struct CpuBoost;

impl Control for CpuBoost {
    fn id(&self) -> &'static str { "cpu-boost" }
    fn describe(&self) -> &'static str { "CPU boost clocks (off = cooler and longer battery, slower peak speed)" }
    fn allowed(&self) -> &'static [&'static str] { &["on", "off"] }
    fn detect(&self, fs: &Sysfs) -> bool { boost_switch(fs).is_some() }
    fn current(&self, fs: &Sysfs) -> Result<String, Error> {
        let s = boost_switch(fs).ok_or(Error::Unsupported("cpu-boost"))?;
        match boost_is_on(fs) {
            Some(true) => Ok("on".into()),
            Some(false) => Ok("off".into()),
            None => Err(Error::Io(format!("unexpected value in {}", s.path))),
        }
    }
    fn parse(&self, input: &str) -> Result<String, Error> { parse_on_off("cpu-boost", self.allowed(), input) }
    fn via(&self) -> String { "write to /sys/devices/system/cpu/cpufreq/boost (or intel_pstate/no_turbo)".into() }
    fn write_target(&self, fs: &Sysfs) -> Option<String> { boost_switch(fs).map(|s| s.path.to_string()) }

    fn write(&self, fs: &Sysfs, canonical: &str) -> Result<(), Error> {
        let s = boost_switch(fs).ok_or(Error::Unsupported("cpu-boost"))?;
        // intel_pstate/no_turbo says "1" when boost is OFF.
        let on = canonical == "on";
        write_on_off(fs, s.path, if on != s.inverted { "on" } else { "off" })
    }
}

// ------------------------------------------------- keyboard backlight

/// Keyboard backlight: off / low / high. Not persisted: the Fn key owns it, and
/// re-applying an old level after every boot would fight the user.
pub struct KbdBacklight;

impl KbdBacklight {
    fn dir(fs: &Sysfs) -> Option<String> {
        fs.list(LEDS)
            .into_iter()
            .find(|n| n.ends_with("kbd_backlight"))
            .map(|n| format!("{LEDS}/{n}"))
    }
    fn level(canonical: &str) -> i64 {
        match canonical { "off" => 0, "low" => 1, _ => 2 }
    }
}

impl Control for KbdBacklight {
    fn id(&self) -> &'static str { "kbd-backlight" }
    fn describe(&self) -> &'static str { "Keyboard backlight (off / low / high)" }
    fn allowed(&self) -> &'static [&'static str] { &["off", "low", "high"] }
    fn detect(&self, fs: &Sysfs) -> bool { Self::dir(fs).is_some() }
    fn persist(&self) -> bool { false }

    fn current(&self, fs: &Sysfs) -> Result<String, Error> {
        let d = Self::dir(fs).ok_or(Error::Unsupported("kbd-backlight"))?;
        match fs.read_i64(&format!("{d}/brightness")) {
            Some(0) => Ok("off".into()),
            Some(1) => Ok("low".into()),
            Some(n) if n >= 2 => Ok("high".into()),
            _ => Err(Error::Io(format!("cannot read {d}/brightness"))),
        }
    }

    fn parse(&self, input: &str) -> Result<String, Error> {
        match input.trim().to_ascii_lowercase().as_str() {
            "off" | "0" => Ok("off".into()),
            "low" | "1" => Ok("low".into()),
            "high" | "2" | "max" => Ok("high".into()),
            _ => Err(Error::Invalid { control: "kbd-backlight", got: input.into(), allowed: self.allowed() }),
        }
    }

    fn via(&self) -> String { format!("write to {LEDS}/*kbd_backlight/brightness") }

    fn write_target(&self, fs: &Sysfs) -> Option<String> { Self::dir(fs).map(|d| format!("{d}/brightness")) }

    fn write(&self, fs: &Sysfs, canonical: &str) -> Result<(), Error> {
        let d = Self::dir(fs).ok_or(Error::Unsupported("kbd-backlight"))?;
        let want = Self::level(canonical);
        // Never exceed what the hardware reports as its maximum.
        let max = fs.read_i64(&format!("{d}/max_brightness")).unwrap_or(0);
        if want > max {
            return Err(Error::Io(format!("level '{canonical}' needs brightness {want} but this keyboard's maximum is {max}")));
        }
        let p = format!("{d}/brightness");
        fs.write(&p, &want.to_string()).map_err(|e| map_io(&p, e))
    }
}

// ----------------------------------------------------------- Fn lock

/// Fn lock: when on, the F-keys act as F1..F12 and media/hardware functions need Fn.
pub struct FnLock;

impl FnLock {
    fn path(fs: &Sysfs) -> Option<String> { ideapad_file(fs, "fn_lock") }
}

impl Control for FnLock {
    fn id(&self) -> &'static str { "fn-lock" }
    fn describe(&self) -> &'static str { "Fn lock (on = F1-F12 act as plain function keys)" }
    fn allowed(&self) -> &'static [&'static str] { &["on", "off"] }
    fn detect(&self, fs: &Sysfs) -> bool { Self::path(fs).is_some() }
    fn current(&self, fs: &Sysfs) -> Result<String, Error> { read_on_off(fs, &Self::path(fs).ok_or(Error::Unsupported("fn-lock"))?) }
    fn parse(&self, input: &str) -> Result<String, Error> { parse_on_off("fn-lock", self.allowed(), input) }
    fn via(&self) -> String { "write to /sys/bus/platform/devices/VPC2004:*/fn_lock".into() }
    fn write_target(&self, fs: &Sysfs) -> Option<String> { Self::path(fs) }

    fn write(&self, fs: &Sysfs, canonical: &str) -> Result<(), Error> {
        write_on_off(fs, &Self::path(fs).ok_or(Error::Unsupported("fn-lock"))?, canonical)
    }
}

// ------------------------------------------------------ USB charging

/// Always-on USB charging: when on, the USB ports keep powering devices while the laptop is off.
pub struct UsbCharging;

impl UsbCharging {
    fn path(fs: &Sysfs) -> Option<String> { ideapad_file(fs, "usb_charging") }
}

impl Control for UsbCharging {
    fn id(&self) -> &'static str { "usb-charging" }
    fn describe(&self) -> &'static str { "Always-on USB charging (ports keep powering devices while the laptop is off)" }
    fn allowed(&self) -> &'static [&'static str] { &["on", "off"] }
    fn detect(&self, fs: &Sysfs) -> bool { Self::path(fs).is_some() }
    fn current(&self, fs: &Sysfs) -> Result<String, Error> { read_on_off(fs, &Self::path(fs).ok_or(Error::Unsupported("usb-charging"))?) }
    fn parse(&self, input: &str) -> Result<String, Error> { parse_on_off("usb-charging", self.allowed(), input) }
    fn via(&self) -> String { "write to /sys/bus/platform/devices/VPC2004:*/usb_charging".into() }
    fn write_target(&self, fs: &Sysfs) -> Option<String> { Self::path(fs) }

    fn write(&self, fs: &Sysfs, canonical: &str) -> Result<(), Error> {
        write_on_off(fs, &Self::path(fs).ok_or(Error::Unsupported("usb-charging"))?, canonical)
    }
}
