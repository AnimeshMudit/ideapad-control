//! The switch for desktop notifications: whether the user service that posts them
//! (`ideapad-control notify`) is enabled. It is the user's own service, so no password is needed.

use crate::{blocking, App, Message};
use iced::Task;
use std::process::Command;

const UNIT: &str = "ideapad-control-notify.service";

/// What `systemctl --user is-enabled` printed, as on/off. `None`: the service is not installed.
fn parse(state: &str) -> Option<bool> {
    match state.trim() {
        "enabled" | "enabled-runtime" => Some(true),
        "disabled" => Some(false),
        _ => None,
    }
}

fn read() -> Option<bool> {
    let out = Command::new("systemctl").args(["--user", "is-enabled", UNIT]).output().ok()?;
    parse(&String::from_utf8_lossy(&out.stdout))
}

/// Enable and start it, or stop and disable it.
fn write(on: bool) -> Result<(), String> {
    let verb = if on { "enable" } else { "disable" };
    let out = Command::new("systemctl").args(["--user", verb, "--now", UNIT]).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    Loaded(Option<bool>),
    Set(bool),
    Done(Result<(), String>),
}

impl App {
    pub(crate) fn notify_load() -> Task<Message> {
        Task::perform(blocking(read), |s| Message::Notify(Msg::Loaded(s)))
    }

    pub(crate) fn notify_update(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Loaded(state) => self.notify = state,
            Msg::Set(on) => {
                // Show the new position at once; the reload afterwards corrects it if it did not take.
                self.notify = Some(on);
                return Task::perform(blocking(move || write(on)), |r| Message::Notify(Msg::Done(r)));
            }
            Msg::Done(result) => {
                if let Err(e) = result {
                    self.toasts.push(&format!("Not changed: {e}"), None, iced::time::Instant::now());
                }
                return Self::notify_load();
            }
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_known_state_is_a_switch_position() {
        assert_eq!(super::parse("enabled\n"), Some(true));
        assert_eq!(super::parse("disabled\n"), Some(false));
        assert_eq!(super::parse("not-found\n"), None);
        assert_eq!(super::parse(""), None);
    }
}
