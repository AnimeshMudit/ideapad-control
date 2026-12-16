//! Phase 1 backends. All read-only.

use crate::{Backend, Reading, Sysfs};

const DMI: &str = "/sys/class/dmi/id";
const BAT: &str = "/sys/class/power_supply";
const PROFILES: &str = "/sys/class/platform-profile";
const IDEAPAD: &str = "/sys/bus/platform/devices/VPC2004:00";
const CPUFREQ0: &str = "/sys/devices/system/cpu/cpu0/cpufreq";
const DRM: &str = "/sys/class/drm";
const HWMON: &str = "/sys/class/hwmon";

// ---------------------------------------------------------------- DMI
pub struct Dmi;
impl Backend for Dmi {
    fn name(&self) -> &'static str { "System" }
    fn detect(&self, fs: &Sysfs) -> bool { fs.exists(DMI) }
    fn read(&self, fs: &Sysfs) -> Vec<Reading> {
        let mut out = Vec::new();
        for (file, label) in [
            ("sys_vendor", "Vendor"),
            ("product_name", "Model code"),
            ("product_version", "Product"),
            ("bios_version", "BIOS"),
            ("bios_date", "BIOS date"),
        ] {
            if let Some(v) = fs.read(&format!("{DMI}/{file}")) {
                out.push(Reading::text("System", label, v));
            }
        }
        out
    }
}

// ------------------------------------------------------------ Battery
pub struct Battery;
impl Battery {
    fn bats(fs: &Sysfs) -> Vec<String> {
        fs.list(BAT)
            .into_iter()
            .filter(|n| fs.read(&format!("{BAT}/{n}/type")).as_deref() == Some("Battery"))
            .collect()
    }
}
impl Backend for Battery {
    fn name(&self) -> &'static str { "Battery" }
    fn detect(&self, fs: &Sysfs) -> bool { !Self::bats(fs).is_empty() }
    fn read(&self, fs: &Sysfs) -> Vec<Reading> {
        let mut out = Vec::new();
        for b in Self::bats(fs) {
            let p = |f: &str| format!("{BAT}/{b}/{f}");
            if let Some(v) = fs.read(&p("status")) { out.push(Reading::text("Battery", format!("{b} status"), v)); }
            if let Some(v) = fs.read_i64(&p("capacity")) { out.push(Reading::float("Battery", format!("{b} charge"), v as f64, "%")); }
            if let Some(v) = fs.read_i64(&p("cycle_count")) { out.push(Reading::int("Battery", format!("{b} cycles"), v)); }
            if let (Some(full), Some(design)) = (fs.read_i64(&p("energy_full")), fs.read_i64(&p("energy_full_design"))) {
                if design > 0 {
                    out.push(Reading::float("Battery", format!("{b} health"), full as f64 * 100.0 / design as f64, "%"));
                }
                out.push(Reading::float("Battery", format!("{b} full capacity"), full as f64 / 1e6, "Wh"));
                out.push(Reading::float("Battery", format!("{b} design capacity"), design as f64 / 1e6, "Wh"));
            }
            if let Some(uw) = fs.read_i64(&p("power_now")) { out.push(Reading::float("Battery", format!("{b} power draw"), uw as f64 / 1e6, "W")); }
            if let Some(v) = fs.read(&p("charge_types")) { out.push(Reading::text("Battery", format!("{b} charge types"), v)); }
            for t in ["charge_control_start_threshold", "charge_control_end_threshold"] {
                if let Some(v) = fs.read_i64(&p(t)) { out.push(Reading::int("Battery", format!("{b} {t}"), v)); }
            }
        }
        out
    }
}

// --------------------------------------------------- Platform profile
pub struct PlatformProfile;
impl Backend for PlatformProfile {
    fn name(&self) -> &'static str { "Platform profile" }
    fn detect(&self, fs: &Sysfs) -> bool { !fs.list(PROFILES).is_empty() }
    fn read(&self, fs: &Sysfs) -> Vec<Reading> {
        let mut out = Vec::new();
        for d in fs.list(PROFILES) {
            let name = fs.read(&format!("{PROFILES}/{d}/name")).unwrap_or_else(|| d.clone());
            if let Some(v) = fs.read(&format!("{PROFILES}/{d}/profile")) {
                out.push(Reading::text("Platform profile", format!("{name} profile"), v));
            }
            if let Some(v) = fs.read(&format!("{PROFILES}/{d}/choices")) {
                out.push(Reading::text("Platform profile", format!("{name} choices"), v));
            }
        }
        out
    }
}

// -------------------------------------------------------- ideapad_acpi
pub struct IdeapadAcpi;
impl Backend for IdeapadAcpi {
    fn name(&self) -> &'static str { "IdeaPad controls" }
    fn detect(&self, fs: &Sysfs) -> bool { fs.exists(IDEAPAD) }
    fn read(&self, fs: &Sysfs) -> Vec<Reading> {
        let mut out = Vec::new();
        for (file, label) in [
            ("conservation_mode", "Battery conservation mode"),
            ("fn_lock", "Fn lock"),
            ("usb_charging", "Always-on USB charging"),
            ("camera_power", "Camera power"),
        ] {
            if let Some(v) = fs.read(&format!("{IDEAPAD}/{file}")) {
                out.push(Reading::boolean("IdeaPad controls", label, v == "1"));
            }
        }
        if let Some(v) = fs.read_i64(&format!("{IDEAPAD}/fan_mode")) {
            out.push(Reading::int("IdeaPad controls", "Fan mode (raw)", v));
        }
        out
    }
}

// ---------------------------------------------------------------- CPU
pub struct Cpu;
impl Backend for Cpu {
    fn name(&self) -> &'static str { "CPU" }
    fn detect(&self, fs: &Sysfs) -> bool { fs.exists(CPUFREQ0) }
    fn read(&self, fs: &Sysfs) -> Vec<Reading> {
        let mut out = Vec::new();
        if let Some(v) = fs.read("/sys/devices/system/cpu/amd_pstate/status") { out.push(Reading::text("CPU", "amd-pstate mode", v)); }
        for (file, label) in [
            ("scaling_driver", "Scaling driver"),
            ("scaling_governor", "Governor"),
            ("energy_performance_preference", "Energy preference"),
        ] {
            if let Some(v) = fs.read(&format!("{CPUFREQ0}/{file}")) { out.push(Reading::text("CPU", label, v)); }
        }
        if let Some(v) = fs.read("/sys/devices/system/cpu/cpufreq/boost") { out.push(Reading::boolean("CPU", "Boost", v == "1")); }
        if let Some(khz) = fs.read_i64(&format!("{CPUFREQ0}/scaling_cur_freq")) {
            out.push(Reading::float("CPU", "cpu0 frequency", khz as f64 / 1000.0, "MHz"));
        }
        out
    }
}

// ------------------------------------------------------------- AMD GPU
pub struct AmdGpu;
impl AmdGpu {
    /// `/sys/class/drm/cardN/device` entries whose vendor is AMD (0x1002).
    fn devices(fs: &Sysfs) -> Vec<String> {
        fs.list(DRM)
            .into_iter()
            .filter(|n| n.starts_with("card") && !n.contains('-'))
            .map(|n| format!("{DRM}/{n}/device"))
            .filter(|d| fs.read(&format!("{d}/vendor")).as_deref() == Some("0x1002"))
            .collect()
    }
}
impl Backend for AmdGpu {
    fn name(&self) -> &'static str { "AMD GPU" }
    fn detect(&self, fs: &Sysfs) -> bool { !Self::devices(fs).is_empty() }
    fn read(&self, fs: &Sysfs) -> Vec<Reading> {
        let mut out = Vec::new();
        for d in Self::devices(fs) {
            if let Some(v) = fs.read(&format!("{d}/power_dpm_force_performance_level")) { out.push(Reading::text("AMD GPU", "DPM level", v)); }
            if let Some(v) = fs.read_i64(&format!("{d}/gpu_busy_percent")) { out.push(Reading::float("AMD GPU", "Load", v as f64, "%")); }
            if let Some(b) = fs.read_i64(&format!("{d}/mem_info_vram_total")) { out.push(Reading::float("AMD GPU", "VRAM", b as f64 / 1048576.0, "MiB")); }
            if let Some(b) = fs.read_i64(&format!("{d}/mem_info_gtt_total")) { out.push(Reading::float("AMD GPU", "GTT", b as f64 / 1048576.0, "MiB")); }
            // Active shader clock: the `*` line in pp_dpm_sclk, e.g. "1: 1073Mhz *"
            if let Some(s) = fs.read(&format!("{d}/pp_dpm_sclk")) {
                if let Some(mhz) = s.lines().find(|l| l.trim_end().ends_with('*')).and_then(parse_mhz) {
                    out.push(Reading::float("AMD GPU", "Shader clock (dpm)", mhz, "MHz"));
                }
            }
            // Allowed overclock range, from the `SCLK:` line under OD_RANGE.
            if let Some(s) = fs.read(&format!("{d}/pp_od_clk_voltage")) {
                if let Some(line) = s.lines().skip_while(|l| !l.starts_with("OD_RANGE")).find(|l| l.trim_start().starts_with("SCLK:")) {
                    let nums: Vec<f64> = line.split_whitespace().filter_map(parse_mhz_token).collect();
                    if let [lo, hi] = nums[..] {
                        out.push(Reading::text("AMD GPU", "Shader clock range", format!("{lo:.0}-{hi:.0} MHz")));
                    }
                }
            }
        }
        out
    }
}

fn parse_mhz_token(t: &str) -> Option<f64> {
    t.to_ascii_lowercase().strip_suffix("mhz")?.parse().ok()
}
fn parse_mhz(line: &str) -> Option<f64> {
    line.split_whitespace().find_map(parse_mhz_token)
}

// --------------------------------------------------------------- hwmon
pub struct Hwmon;
impl Backend for Hwmon {
    fn name(&self) -> &'static str { "Sensors" }
    fn detect(&self, fs: &Sysfs) -> bool { !fs.list(HWMON).is_empty() }
    fn read(&self, fs: &Sysfs) -> Vec<Reading> {
        let mut out = Vec::new();
        for h in fs.list(HWMON) {
            let base = format!("{HWMON}/{h}");
            let mut name = fs.read(&format!("{base}/name")).unwrap_or_else(|| h.clone());
            // Several chips can share a name (e.g. two DIMMs); keep labels unique.
            if fs.list(HWMON).iter().filter(|o| fs.read(&format!("{HWMON}/{o}/name")).as_deref() == Some(name.as_str())).count() > 1 {
                name = format!("{name}[{}]", h.trim_start_matches("hwmon"));
            }
            let files = fs.list(&base);
            let idx = |prefix: &str, suffix: &str| -> Vec<String> {
                files.iter().filter(|f| f.starts_with(prefix) && f.ends_with(suffix)).cloned().collect()
            };
            for f in idx("temp", "_input") {
                if let Some(m) = fs.read_i64(&format!("{base}/{f}")) {
                    let n = f.trim_end_matches("_input");
                    let label = fs.read(&format!("{base}/{n}_label")).unwrap_or_else(|| n.to_string());
                    out.push(Reading::float("Sensors", format!("{name} {label}"), m as f64 / 1000.0, "°C"));
                }
            }
            for f in idx("fan", "_input") {
                if let Some(rpm) = fs.read_i64(&format!("{base}/{f}")) {
                    out.push(Reading::int("Sensors", format!("{name} {}", f.trim_end_matches("_input")), rpm));
                }
            }
            // GPU package power is the only power1_average we surface.
            if name == "amdgpu" {
                if let Some(uw) = fs.read_i64(&format!("{base}/power1_average")) {
                    out.push(Reading::float("Sensors", "amdgpu package power", uw as f64 / 1e6, "W"));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
