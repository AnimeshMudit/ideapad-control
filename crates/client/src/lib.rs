//! D-Bus client for `ideapad-controld`. zbus 6 is async-only, so each call is driven
//! to completion with `zbus::block_on`; the CLI itself stays synchronous.

use zbus::{block_on, fdo::DBusProxy, Connection, Proxy};

const NAME: &str = "org.ideapadcontrol.Daemon1";
const PATH: &str = "/org/ideapadcontrol/Daemon1";

#[derive(Clone, Copy)]
pub enum Bus {
    System,
    Session,
}

/// (id, description, allowed values, current value, supported)
pub type ControlRow = (String, String, Vec<String>, String, bool);

/// (enabled, charger plugged in, maximum currently applied)
pub type AutoRow = (bool, bool, bool);

/// Battery saver: (enabled, level in percent, applied right now)
pub type SaverRow = (bool, u8, bool);

/// (hour start, profile, on battery, seconds, watt-hours): one hour of usage.
pub type UsageTuple = (u64, String, bool, f64, f64);

/// (name, built in, steps as (control, value)): one preset.
pub type PresetRow = (String, bool, Vec<(String, String)>);

/// What applying a preset did: (changed as (control, previous, current), skipped with reasons, already as wanted).
pub type PresetResult = (Vec<(String, String, String)>, Vec<String>, u32);

/// (timestamp, cpu °C, gpu °C, gpu W, battery %, battery W, charging). Missing values are NaN.
pub type SampleRow = (u64, f64, f64, f64, f64, f64, bool);

/// (timestamp, full capacity Wh, design capacity Wh, cycle count or -1)
pub type HealthRow = (u64, f64, f64, i64);

/// Show a desktop notification through the session's notification server.
/// `replaces` is the id of an earlier one to overwrite (0 for a new one); returns the new id.
pub fn desktop_notify(replaces: u32, summary: &str, body: &str) -> Result<u32, String> {
    const DEST: &str = "org.freedesktop.Notifications";
    block_on(async {
        let conn = Connection::session().await?;
        let proxy = Proxy::new(&conn, DEST, "/org/freedesktop/Notifications", DEST).await?;
        let actions: Vec<&str> = Vec::new();
        let hints: std::collections::HashMap<&str, zbus::Variant<'_>> = std::collections::HashMap::new();
        // -1: let the notification server pick how long it stays.
        proxy.call("Notify", &("IdeaPad Control", replaces, "ideapad-control", summary, body, actions, hints, -1i32)).await
    })
    .map_err(err_text)
}

#[derive(Debug)]
pub struct Client {
    proxy: Proxy<'static>,
}

/// Remote errors arrive as "org.freedesktop.DBus.Error.X: message"; show only the message.
fn err_text(e: zbus::Error) -> String {
    let text = match e {
        zbus::Error::MethodError(_, Some(desc), _) => desc,
        other => other.to_string(),
    };
    strip_dbus_prefix(&text).to_string()
}

fn strip_dbus_prefix(text: &str) -> &str {
    match text.strip_prefix("org.freedesktop.DBus.Error.").and_then(|r| r.split_once(": ")) {
        Some((_, msg)) => msg,
        None => text,
    }
}

impl Client {
    /// `None` if the bus is unreachable or no daemon owns the name,
    /// in which case the caller falls back to acting directly.
    pub fn connect(bus: Bus) -> Option<Self> {
        block_on(async {
            let conn = match bus {
                Bus::System => Connection::system().await,
                Bus::Session => Connection::session().await,
            }
            .ok()?;
            let owned = DBusProxy::new(&conn).await.ok()?.name_has_owner(NAME.try_into().ok()?).await.ok()?;
            if !owned {
                return None;
            }
            let proxy = Proxy::new(&conn, NAME, PATH, NAME).await.ok()?;
            Some(Self { proxy })
        })
    }

    pub fn list(&self) -> Result<Vec<ControlRow>, String> {
        block_on(self.proxy.call("List", &())).map_err(err_text)
    }

    /// Sensor history for the last `window_secs` (the daemon clamps it to 1 min .. 24 h).
    pub fn history(&self, window_secs: u64) -> Result<Vec<SampleRow>, String> {
        block_on(self.proxy.call("History", &(window_secs,))).map_err(err_text)
    }

    /// Hourly usage totals for the last 35 days, and the recent average draw in watts
    /// (NaN when not discharging).
    pub fn insights(&self) -> Result<(Vec<UsageTuple>, f64), String> {
        block_on(self.proxy.call("Insights", &())).map_err(err_text)
    }

    /// Built-in presets, then your own.
    pub fn presets(&self) -> Result<Vec<PresetRow>, String> {
        block_on(self.proxy.call("Presets", &())).map_err(err_text)
    }

    /// Create or replace one of your presets (needs authorization).
    pub fn preset_save(&self, name: &str, steps: &[(String, String)]) -> Result<(), String> {
        block_on(self.proxy.call("PresetSave", &(name, steps.to_vec()))).map_err(err_text)
    }

    /// Delete one of your presets (needs authorization).
    pub fn preset_delete(&self, name: &str) -> Result<(), String> {
        block_on(self.proxy.call("PresetDelete", &(name,))).map_err(err_text)
    }

    /// Apply a preset (needs authorization, asked once for the whole bundle).
    pub fn preset_apply(&self, name: &str) -> Result<PresetResult, String> {
        block_on(self.proxy.call("PresetApply", &(name,))).map_err(err_text)
    }

    /// Battery wear over time.
    pub fn health_history(&self) -> Result<Vec<HealthRow>, String> {
        block_on(self.proxy.call("HealthHistory", &())).map_err(err_text)
    }

    /// Dry run: (from, to, via).
    pub fn plan(&self, id: &str, value: &str) -> Result<(String, String, String), String> {
        block_on(self.proxy.call("Plan", &(id, value))).map_err(err_text)
    }

    /// (previous, current, changed)
    pub fn set(&self, id: &str, value: &str) -> Result<(String, String, bool), String> {
        block_on(self.proxy.call("Set", &(id, value))).map_err(err_text)
    }

    /// Auto power mode: (enabled, charger plugged in, maximum currently applied).
    pub fn auto_status(&self) -> Result<AutoRow, String> {
        block_on(self.proxy.call("AutoStatus", &())).map_err(err_text)
    }

    /// Battery saver: (enabled, level in percent, applied right now).
    pub fn saver_status(&self) -> Result<SaverRow, String> {
        block_on(self.proxy.call("SaverStatus", &())).map_err(err_text)
    }

    /// Turn the battery saver on or off; `percent` 0 keeps the current level, else 5..50. Needs authorisation.
    pub fn saver_set(&self, enabled: bool, percent: u8) -> Result<SaverRow, String> {
        block_on(self.proxy.call("SaverSet", &(enabled, percent))).map_err(err_text)
    }

    /// Turn auto power mode on or off. Needs authorisation. Returns the new status.
    pub fn auto_set(&self, enabled: bool) -> Result<AutoRow, String> {
        block_on(self.proxy.call("AutoSet", &(enabled,))).map_err(err_text)
    }
}

#[cfg(test)]
mod tests {
    use super::strip_dbus_prefix;

    #[test]
    fn strips_standard_dbus_error_prefix() {
        assert_eq!(strip_dbus_prefix("org.freedesktop.DBus.Error.InvalidArgs: 'x' is bad"), "'x' is bad");
        assert_eq!(strip_dbus_prefix("org.freedesktop.DBus.Error.AccessDenied: not authorized"), "not authorized");
    }

    #[test]
    fn leaves_other_text_alone() {
        assert_eq!(strip_dbus_prefix("connection refused"), "connection refused");
        assert_eq!(strip_dbus_prefix("org.example.Other: keep me"), "org.example.Other: keep me");
    }
}
