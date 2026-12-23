//! `ideapad-control notify`: tell the user when an automatic rule changes their settings.
//!
//! The rules run in the root daemon, which has no desktop to post to, so this runs as the user,
//! asks the daemon what is applied every couple of seconds and notifies on a change.

use ideapad_control_client::{desktop_notify, Bus, Client};
use ideapad_control_core::presets::describe;
use std::process::ExitCode;
use std::thread::sleep;
use std::time::Duration;

/// The daemon looks at the charger this often too.
const EVERY: Duration = Duration::from_secs(2);

/// What the rules have applied, and the facts needed to word a message about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct State {
    max: bool,
    saver: bool,
    plugged: bool,
    saver_percent: u8,
}

/// The headline for going from `old` to `new`, or `None` if no mode changed.
fn headline(old: State, new: State) -> Option<String> {
    if (old.max, old.saver) == (new.max, new.saver) {
        return None;
    }
    Some(if new.max {
        "Charger connected: maximum performance".into()
    } else if new.saver {
        format!("Battery at {}% or lower: battery saver on", new.saver_percent)
    } else if old.max && !new.plugged {
        "Charger unplugged: your settings are back".into()
    } else if old.max {
        "Auto power mode off: your settings are back".into()
    } else if new.plugged {
        "Charger connected: battery saver off".into()
    } else {
        "Battery saver off: your settings are back".into()
    })
}

fn read(c: &Client) -> Option<State> {
    let (_, plugged, max) = c.auto_status().ok()?;
    let (_, saver_percent, saver) = c.saver_status().ok()?;
    Some(State { max, saver, plugged, saver_percent })
}

/// What is really applied now, read back rather than assumed from the rule.
fn applied(c: &Client) -> String {
    let Ok(rows) = c.list() else { return String::new() };
    let steps: Vec<(String, String)> = ["profile", "cpu-boost", "charge-type"]
        .iter()
        .filter_map(|id| rows.iter().find(|r| r.0 == *id && r.4))
        .map(|r| (r.0.clone(), r.3.clone()))
        .collect();
    describe(&steps)
}

pub fn run(bus: Bus) -> ExitCode {
    let mut client: Option<Client> = None;
    // The first reading is only the starting point: nothing has switched yet.
    let mut last: Option<State> = None;
    let mut shown = 0;
    loop {
        if client.is_none() {
            client = Client::connect(bus);
        }
        if let Some(c) = &client {
            if let Some(now) = read(c) {
                if let Some(title) = last.and_then(|old| headline(old, now)) {
                    // Each message replaces the one before, so plugging in and out does not stack them.
                    match desktop_notify(shown, &title, &applied(c)) {
                        Ok(id) => shown = id,
                        Err(e) => eprintln!("notify: could not show '{title}': {e}"),
                    }
                }
                last = Some(now);
            }
        }
        sleep(EVERY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(max: bool, saver: bool, plugged: bool) -> State {
        State { max, saver, plugged, saver_percent: 20 }
    }

    #[test]
    fn nothing_is_said_while_the_mode_stays_the_same() {
        assert_eq!(headline(state(false, false, false), state(false, false, true)), None);
        assert_eq!(headline(state(true, false, true), state(true, false, false)), None);
    }

    #[test]
    fn each_switch_has_its_own_headline() {
        let (off, max, saver) = (state(false, false, false), state(true, false, true), state(false, true, false));
        let says = |a, b| headline(a, b).unwrap();
        assert_eq!(says(off, max), "Charger connected: maximum performance");
        assert_eq!(says(saver, max), "Charger connected: maximum performance");
        assert_eq!(says(off, saver), "Battery at 20% or lower: battery saver on");
        assert_eq!(says(max, off), "Charger unplugged: your settings are back");
        assert_eq!(says(max, state(false, false, true)), "Auto power mode off: your settings are back");
        assert_eq!(says(saver, state(false, false, true)), "Charger connected: battery saver off");
        assert_eq!(says(saver, off), "Battery saver off: your settings are back");
    }
}
