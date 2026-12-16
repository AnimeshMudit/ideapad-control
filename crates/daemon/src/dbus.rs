//! The D-Bus surface: `org.ideapadcontrol.Daemon1` at `/org/ideapadcontrol/Daemon1`.
//!
//! Reads (List/Get/Plan) are open to any local user. `Set` is gated by polkit
//! action `org.ideapadcontrol.set-control`, checked against the *caller's* bus name,
//! and fails closed: if polkit can't be asked, the answer is no.

use crate::history::Recorder;
use crate::service::SvcError;
use crate::usage::Usage;
use crate::worker::Worker;
use std::collections::HashMap;
use std::sync::Arc;
use ideapad_control_core::control::Error as ControlError;
use zbus::fdo;
use zbus::Variant;

pub const BUS_NAME: &str = "org.ideapadcontrol.Daemon1";
pub const OBJECT_PATH: &str = "/org/ideapadcontrol/Daemon1";
const POLKIT_ACTION: &str = "org.ideapadcontrol.set-control";

/// How `Set` calls are authorised.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Auth {
    /// Ask polkit (production).
    Polkit,
    /// Allow everything. Only constructed by `--dev` on a private session bus.
    AllowAll,
}

pub struct Iface {
    pub worker: Arc<Worker>,
    pub auth: Auth,
    pub recorder: Arc<Recorder>,
    pub usage: Arc<Usage>,
}

/// (timestamp, cpu °C, gpu °C, gpu W, battery %, battery W, charging). Missing values are NaN.
type SampleRow = (u64, f64, f64, f64, f64, f64, bool);
/// (timestamp, full capacity Wh, design capacity Wh, cycle count; -1 if unknown)
type HealthRow = (u64, f64, f64, i64);

/// (hour start, profile, on battery, seconds, watt-hours): hourly usage totals.
type UsageRow = (u64, String, bool, f64, f64);

/// (name, built in, steps as (control, value)): one preset.
type PresetRow = (String, bool, Vec<(String, String)>);
/// (changed as (control, previous, current), skipped with reasons, already as wanted).
type PresetResult = (Vec<(String, String, String)>, Vec<String>, u32);

/// Charts never need more than this many points; keeps replies small.
const MAX_HISTORY_POINTS: usize = 600;

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// (id, description, allowed values, current value, supported here)
type ControlRow = (String, String, Vec<String>, String, bool);

fn to_fdo(e: SvcError) -> fdo::Error {
    match e {
        SvcError::Failed(_) => fdo::Error::Failed(e.to_string()),
        SvcError::UnknownControl(_) | SvcError::BadArgument(_) => fdo::Error::InvalidArgs(e.to_string()),
        SvcError::Control(ControlError::Invalid { .. }) => fdo::Error::InvalidArgs(e.to_string()),
        SvcError::Control(ControlError::Unsupported(_)) => fdo::Error::NotSupported(e.to_string()),
        SvcError::Control(ControlError::Permission(_)) => fdo::Error::AccessDenied(e.to_string()),
        SvcError::Control(_) => fdo::Error::Failed(e.to_string()),
    }
}

fn worker_gone() -> fdo::Error {
    fdo::Error::Failed("worker thread is not running".into())
}

async fn polkit_allows(conn: &zbus::Connection, sender: &str) -> Result<bool, zbus::Error> {
    let authority = zbus::Proxy::new(
        conn,
        "org.freedesktop.PolicyKit1",
        "/org/freedesktop/PolicyKit1/Authority",
        "org.freedesktop.PolicyKit1.Authority",
    )
    .await?;

    let mut subject_details: HashMap<&str, Variant<'_>> = HashMap::new();
    subject_details.insert("name", Variant::from(sender));
    let subject = ("system-bus-name", subject_details);
    let details: HashMap<&str, &str> = HashMap::new();
    const ALLOW_USER_INTERACTION: u32 = 1;

    let (authorized, _is_challenge, _details): (bool, bool, HashMap<String, String>) = authority
        .call("CheckAuthorization", &(subject, POLKIT_ACTION, details, ALLOW_USER_INTERACTION, ""))
        .await?;
    Ok(authorized)
}

#[zbus::interface(name = "org.ideapadcontrol.Daemon1")]
impl Iface {
    /// All controls: (id, description, allowed values, current value, supported).
    async fn list(&self) -> fdo::Result<Vec<ControlRow>> {
        let rows = self
            .worker
            .call(|s| {
                s.list()
                    .into_iter()
                    .map(|c| (c.id, c.description, c.allowed, c.current, c.supported))
                    .collect::<Vec<_>>()
            })
            .ok_or_else(worker_gone)?;
        Ok(rows)
    }

    async fn get(&self, id: String) -> fdo::Result<String> {
        self.worker.call(move |s| s.get(&id)).ok_or_else(worker_gone)?.map_err(to_fdo)
    }

    /// Dry run: (from, to, via). Writes nothing.
    async fn plan(&self, id: String, value: String) -> fdo::Result<(String, String, String)> {
        let p = self.worker.call(move |s| s.plan(&id, &value)).ok_or_else(worker_gone)?.map_err(to_fdo)?;
        Ok((p.from, p.to, p.via))
    }

    /// Sensor history for the last `window_secs` (clamped to 1 minute .. 24 hours),
    /// averaged down to at most 600 points. Read-only.
    async fn history(&self, window_secs: u64) -> Vec<SampleRow> {
        let window = window_secs.clamp(60, crate::history::RETENTION_SECS);
        self.recorder
            .history(unix_now(), window, MAX_HISTORY_POINTS)
            .into_iter()
            .map(|s| (s.ts, s.cpu_c, s.gpu_c, s.gpu_w, s.bat_pct, s.bat_w, s.charging))
            .collect()
    }

    /// Hourly usage totals for the last 35 days plus the recent average draw in watts (NaN when
    /// not discharging). Read-only.
    async fn insights(&self) -> (Vec<UsageRow>, f64) {
        let rows = self.usage.rows().into_iter().map(|r| (r.hour, r.profile, r.on_battery, r.secs, r.wh)).collect();
        (rows, self.usage.recent_discharge_watts(unix_now()))
    }

    /// Battery wear over time: one point per change (or per day). Read-only.
    async fn health_history(&self) -> Vec<HealthRow> {
        self.recorder.health().into_iter().map(|h| (h.ts, h.full_wh, h.design_wh, h.cycles)).collect()
    }

    /// Apply a setting: returns (previous, current, changed). Needs polkit authorisation.
    async fn set(
        &self,
        id: String,
        value: String,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> fdo::Result<(String, String, bool)> {
        self.authorize(&hdr, conn).await?;
        // {:?} escapes newlines/control chars so a caller cannot forge log lines.
        eprintln!("ideapad-controld: set {id:?}={value:?} (requested by {})", hdr.sender().map(|s| s.as_str()).unwrap_or("?"));
        let a = self.worker.call(move |s| s.set(&id, &value)).ok_or_else(worker_gone)?.map_err(to_fdo)?;
        Ok((a.previous, a.current, a.changed))
    }

    /// Built-in presets, then your own. Read-only.
    async fn presets(&self) -> fdo::Result<Vec<PresetRow>> {
        let all = self.worker.call(|s| s.presets()).ok_or_else(worker_gone)?;
        Ok(all.into_iter().map(|p| (p.name, p.builtin, p.steps)).collect())
    }

    /// Create or replace one of your presets. Needs polkit authorisation.
    async fn preset_save(
        &self,
        name: String,
        steps: Vec<(String, String)>,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> fdo::Result<()> {
        self.authorize(&hdr, conn).await?;
        eprintln!("ideapad-controld: save preset {name:?} (requested by {})", hdr.sender().map(|s| s.as_str()).unwrap_or("?"));
        self.worker.call(move |s| s.preset_save(&name, &steps)).ok_or_else(worker_gone)?.map(|_| ()).map_err(to_fdo)
    }

    /// Delete one of your presets. Needs polkit authorisation.
    async fn preset_delete(
        &self,
        name: String,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> fdo::Result<()> {
        self.authorize(&hdr, conn).await?;
        eprintln!("ideapad-controld: delete preset {name:?} (requested by {})", hdr.sender().map(|s| s.as_str()).unwrap_or("?"));
        self.worker.call(move |s| s.preset_delete(&name)).ok_or_else(worker_gone)?.map_err(to_fdo)
    }

    /// Apply a preset (one authorisation for the whole bundle).
    async fn preset_apply(
        &self,
        name: String,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> fdo::Result<PresetResult> {
        self.authorize(&hdr, conn).await?;
        eprintln!("ideapad-controld: apply preset {name:?} (requested by {})", hdr.sender().map(|s| s.as_str()).unwrap_or("?"));
        let o = self.worker.call(move |s| s.preset_apply(&name)).ok_or_else(worker_gone)?.map_err(to_fdo)?;
        for (id, from, to) in &o.changed {
            eprintln!("ideapad-controld: preset: {id}: {from} -> {to}");
        }
        Ok((o.changed, o.skipped, o.unchanged))
    }

    /// Auto power mode: (enabled, charger plugged in, maximum currently applied). Read-only.
    async fn auto_status(&self) -> fdo::Result<(bool, bool, bool)> {
        let s = self.worker.call(|s| s.auto_status()).ok_or_else(worker_gone)?;
        Ok((s.enabled, s.plugged, s.active))
    }

    /// Turn auto power mode on or off. Needs polkit authorisation. Returns the new status.
    async fn auto_set(
        &self,
        enabled: bool,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> fdo::Result<(bool, bool, bool)> {
        self.authorize(&hdr, conn).await?;
        eprintln!("ideapad-controld: auto power {} (requested by {})", if enabled { "on" } else { "off" }, hdr.sender().map(|s| s.as_str()).unwrap_or("?"));
        let (log, s) = self
            .worker
            .call(move |s| {
                let log = s.auto_set_enabled(enabled);
                (log, s.auto_status())
            })
            .ok_or_else(worker_gone)?;
        log.iter().for_each(|l| eprintln!("ideapad-controld: auto: {l}"));
        Ok((s.enabled, s.plugged, s.active))
    }

    /// Battery saver: (enabled, level in percent, applied right now). Read-only.
    async fn saver_status(&self) -> fdo::Result<(bool, u8, bool)> {
        let s = self.worker.call(|s| s.auto_status()).ok_or_else(worker_gone)?;
        Ok((s.saver_enabled, s.saver_percent, s.saver_active))
    }

    /// Turn the battery saver on or off. `percent` 0 keeps the current level, otherwise 5..50.
    /// Needs polkit authorisation. Returns the new status.
    async fn saver_set(
        &self,
        enabled: bool,
        percent: u8,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> fdo::Result<(bool, u8, bool)> {
        self.authorize(&hdr, conn).await?;
        let level = if percent == 0 { "keeping the current level".to_string() } else { format!("level {percent}%") };
        eprintln!(
            "ideapad-controld: battery saver {}, {level} (requested by {})",
            if enabled { "on" } else { "off" },
            hdr.sender().map(|s| s.as_str()).unwrap_or("?")
        );
        let level = (percent != 0).then_some(percent);
        let (log, s) = self
            .worker
            .call(move |s| s.auto_set_saver(enabled, level).map(|log| (log, s.auto_status())))
            .ok_or_else(worker_gone)?
            .map_err(to_fdo)?;
        log.iter().for_each(|l| eprintln!("ideapad-controld: auto: {l}"));
        Ok((s.saver_enabled, s.saver_percent, s.saver_active))
    }
}

impl Iface {
    /// Fails closed: if polkit can't be asked, the answer is no.
    async fn authorize(&self, hdr: &zbus::message::Header<'_>, conn: &zbus::Connection) -> fdo::Result<()> {
        if self.auth != Auth::Polkit {
            return Ok(());
        }
        let sender = hdr.sender().ok_or_else(|| fdo::Error::AccessDenied("caller has no bus name".into()))?.to_string();
        match polkit_allows(conn, &sender).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(fdo::Error::AccessDenied(format!("not authorized for {POLKIT_ACTION}"))),
            Err(e) => {
                eprintln!("ideapad-controld: polkit check failed, denying: {e}");
                Err(fdo::Error::AccessDenied("authorization check unavailable".into()))
            }
        }
    }
}
