//! What to show when the background service is not running.
//!
//! The window used to signal that with a small pill in the corner while auto power mode, the battery
//! saver and the history all quietly stopped. Now a banner says so under the top bar, can find out why
//! (the same checks as `ideapad-control doctor`), and puts the usual fix on the clipboard.

use crate::theme::{self, col};
use crate::{blocking, App, Message};
use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{clipboard, Alignment, Element, Length, Task};
use ideapad_control_core::control::{all_controls, SystemRunner};
use ideapad_control_core::doctor::{self, Check, Daemon, Level};
use ideapad_control_core::Sysfs;

/// The command that fixes the common case: installed but stopped, or not enabled.
pub const START_COMMAND: &str = "sudo systemctl enable --now ideapad-controld.service";

/// Run the checks off the UI thread. `reachable`: whether this window currently talks to the daemon.
pub fn diagnose(reachable: bool) -> Task<Message> {
    Task::perform(
        blocking(move || {
            let daemon = if reachable { Daemon::Reachable } else { Daemon::Unreachable("this window could not reach it".into()) };
            doctor::diagnose(&Sysfs::system(), &SystemRunner, &daemon, &all_controls())
        }),
        Message::Diagnosed,
    )
}

/// The banner is shown once a connection attempt has failed (not while the first one is in flight).
pub fn show_banner(daemon_seen: bool, connected: bool) -> bool {
    daemon_seen && !connected
}

impl App {
    pub fn daemon_banner(&self) -> Option<Element<'_, Message>> {
        if !show_banner(self.daemon_seen, self.client.is_some()) {
            return None;
        }
        let find = button(text(if self.diag_busy { "Checking…" } else { "Find out why" }).size(theme::ty::SMALL)).padding([7, 14]).style(theme::chip_button(false));
        let find = if self.diag_busy { find } else { find.on_press(Message::Diagnose) };
        let copy = button(text("Copy the start command").size(theme::ty::SMALL)).padding([7, 14]).style(theme::ghost).on_press(Message::CopyFix);
        let mut body = column![
            row![
                text("!").size(theme::ty::HEADING).color(col().amber),
                column![
                    text("The background service is not running").size(theme::ty::LABEL).color(col().text),
                    text("Auto power mode, the battery saver and the history are off, and changes made here will not be applied until it is back.").size(theme::ty::SMALL).color(col().muted),
                ]
                .spacing(3)
                .width(Length::Fill),
                find,
                copy,
            ]
            .spacing(14)
            .align_y(Alignment::Center),
        ]
        .spacing(10);
        if let Some(checks) = &self.diag {
            body = body.push(checks_list(checks));
        }
        Some(container(body).padding([12, 20]).width(Length::Fill).style(theme::banner).into())
    }

    pub fn diag_update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Diagnose => {
                if self.diag_busy {
                    return Task::none();
                }
                self.diag_busy = true;
                diagnose(self.client.is_some())
            }
            Message::Diagnosed(checks) => {
                self.diag_busy = false;
                self.diag = Some(checks);
                Task::none()
            }
            Message::DiagClose => {
                self.diag = None;
                Task::none()
            }
            Message::CopyFix => {
                self.status = "Copied the start command; paste it in a terminal".into();
                clipboard::write(START_COMMAND.to_string())
            }
            _ => Task::none(),
        }
    }
}

pub fn checks_list(checks: &[Check]) -> Element<'_, Message> {
    let mut rows = column![].spacing(8);
    for c in checks {
        let (mark, color) = match c.level {
            Level::Ok => ("✓", col().green),
            Level::Warn => ("!", col().amber),
            Level::Fail => ("✗", col().red),
        };
        let mut words = column![text(format!("{}: {}", c.title, c.detail)).size(theme::ty::SMALL).color(col().text)].spacing(2);
        if let Some(fix) = &c.fix {
            words = words.push(text(format!("What to do: {fix}")).size(theme::ty::SMALL).color(col().muted));
        }
        rows = rows.push(row![text(mark).size(theme::ty::SMALL).color(color).width(Length::Fixed(16.0)), words.width(Length::Fill)].spacing(8));
    }
    let failing = checks.iter().filter(|c| c.level == Level::Fail).count();
    let summary = if failing == 0 { "No failures found; the service may just be starting.".to_string() } else { format!("{failing} thing(s) to fix:") };
    column![
        row![text(summary).size(theme::ty::SMALL).color(col().muted).width(Length::Fill), button(text("Close").size(theme::ty::SMALL)).padding([4, 10]).style(theme::ghost).on_press(Message::DiagClose), space::horizontal().width(0)]
            .align_y(Alignment::Center),
        container(scrollable(rows).width(Length::Fill)).max_height(240),
    ]
    .spacing(8)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_banner_waits_for_a_failed_attempt() {
        assert!(!show_banner(false, false), "while the first connection is still in flight");
        assert!(show_banner(true, false));
        assert!(!show_banner(true, true));
        assert!(!show_banner(false, true));
    }

    #[test]
    fn the_start_command_is_the_documented_one() {
        assert_eq!(START_COMMAND, "sudo systemctl enable --now ideapad-controld.service");
        assert!(!START_COMMAND.contains('\n'), "one line, safe to paste");
    }
}
