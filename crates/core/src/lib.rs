//! ideapad-control-core: read-only hardware backends for Linux laptops.
//!
//! Every backend reads through a [`Sysfs`] root so tests can point at a fake tree.

pub mod backends;
pub mod bench;
pub mod compat;
pub mod control;
pub mod cpu;
pub mod doctor;
pub mod history;
pub mod insights;
pub mod keybind_text;
pub mod keybinds;
pub mod platform;
pub mod presets;
pub mod roles;
pub mod sysinfo;
pub mod sysfs;
#[cfg(test)]
mod testutil;

pub use sysfs::Sysfs;

/// A single measured or reported value.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub group: &'static str,
    pub label: String,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Text(String),
    Int(i64),
    Float { v: f64, unit: &'static str },
    Bool(bool),
}

impl Reading {
    pub fn text(group: &'static str, label: impl Into<String>, v: impl Into<String>) -> Self {
        Self { group, label: label.into(), value: Value::Text(v.into()) }
    }
    pub fn int(group: &'static str, label: impl Into<String>, v: i64) -> Self {
        Self { group, label: label.into(), value: Value::Int(v) }
    }
    pub fn float(group: &'static str, label: impl Into<String>, v: f64, unit: &'static str) -> Self {
        Self { group, label: label.into(), value: Value::Float { v, unit } }
    }
    pub fn boolean(group: &'static str, label: impl Into<String>, v: bool) -> Self {
        Self { group, label: label.into(), value: Value::Bool(v) }
    }
}

/// A source of readings. Phase 1 backends are read-only; `apply`/`revert`
/// arrive in Phase 2 behind range checks.
pub trait Backend {
    fn name(&self) -> &'static str;
    /// Does this machine expose the interfaces this backend needs?
    fn detect(&self, fs: &Sysfs) -> bool;
    fn read(&self, fs: &Sysfs) -> Vec<Reading>;
}

/// All Phase 1 backends, in display order.
pub fn all_backends() -> Vec<Box<dyn Backend>> {
    use backends::*;
    vec![
        Box::new(Dmi),
        Box::new(Battery),
        Box::new(PlatformProfile),
        Box::new(IdeapadAcpi),
        Box::new(Cpu),
        Box::new(AmdGpu),
        Box::new(Hwmon),
    ]
}

/// Run every detected backend and collect `(backend name, readings)`.
pub fn collect(fs: &Sysfs) -> Vec<(&'static str, Vec<Reading>)> {
    all_backends()
        .into_iter()
        .filter(|b| b.detect(fs))
        .map(|b| (b.name(), b.read(fs)))
        .collect()
}
