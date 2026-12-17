//! The Settings page: this laptop, the health checks, the window's keys, what it remembers, and about.

use crate::daemon_help::checks_list;
use crate::theme::{self, col};
use crate::{panel, summary_row, App, Layout, Message};
use iced::widget::{button, column, row, space, text};
use iced::{Alignment, Element, Length};

/// A control's name as a person would say it (the daemon's ids are for programs).
pub fn control_label(id: &str) -> String {
    match id {
        "conservation" => "Battery conservation mode",
        "profile" => "Power profile",
        "charge-type" => "Charging mode",
        "cpu-boost" => "CPU boost",
        "kbd-backlight" => "Keyboard backlight",
        "fn-lock" => "Fn lock",
        "usb-charging" => "Always-on USB charging",
        other => return other.replace(['-', '_'], " "),
    }
    .to_string()
}

pub const KEYS: [(&str, &str); 4] = [
    ("Ctrl + 1 … 5", "Switch between the five pages"),
    ("/", "Jump to the filter box (Insights readings and Shortcuts)"),
    ("Esc", "Close what is open: a question, an editor, the checks, the notices"),
    ("Ctrl + 1 … 5 while recording", "Recorded as the shortcut instead (Esc stops recording)"),
];

impl App {
    pub fn settings_page(&self, lay: Layout) -> Element<'_, Message> {
        let title = column![
            text("Settings").size(theme::ty::TITLE),
            text("Health checks, this laptop, the window's keys, and what it remembers.").size(theme::ty::SMALL).color(col().muted),
        ]
        .spacing(4);
        let top: Element<'_, Message> = if lay.two_columns() {
            row![column![self.settings_checks(lay), self.settings_appearance(lay), self.settings_motion(lay)].spacing(16).width(Length::FillPortion(1)), column![self.settings_about(), self.settings_keys(), self.settings_state()].spacing(16).width(Length::FillPortion(1))].spacing(16).into()
        } else {
            column![self.settings_checks(lay), self.settings_appearance(lay), self.settings_motion(lay), self.settings_about(), self.settings_keys(), self.settings_state()].spacing(16).into()
        };
        column![title, top, self.glossary(), self.laptop_section(lay)].spacing(18).into()
    }

    fn settings_checks(&self, lay: Layout) -> Element<'_, Message> {
        let run = button(text(if self.diag_busy { "Checking…" } else { "Run the checks" }).size(theme::ty::SMALL)).padding([7, 14]).style(theme::chip_button(false));
        let run = if self.diag_busy { run } else { run.on_press(Message::Diagnose) };
        let mut body = column![lay.head("Health checks", "Is everything installed, running and allowed to do its job? The same checks as the ideapad-control doctor command.", run.into())].spacing(12);
        match &self.diag {
            Some(checks) => body = body.push(checks_list(checks)),
            None => body = body.push(text("Not run yet.").size(theme::ty::SMALL).color(col().faint)),
        }
        panel(body)
    }

    /// Dark or light colours.
    fn settings_appearance(&self, lay: Layout) -> Element<'_, Message> {
        let buttons: Vec<Element<'_, Message>> = theme::Appearance::ALL
            .iter()
            .map(|(label, a)| {
                let selected = self.appearance == *a;
                let b = button(text(*label).size(theme::ty::SMALL)).padding([7, 16]).style(theme::segment_glow(self.glow("appearance", label, selected)));
                if selected { b } else { b.on_press(Message::SetAppearance(*a)) }.into()
            })
            .collect();
        let switch = iced::widget::container(row(buttons).spacing(2)).padding(3).style(theme::inset);
        panel(lay.head("Appearance", "Dark is easier on the eyes in a dim room; Light reads better in daylight. Your choice is remembered.", switch.into()))
    }

    /// Whether pages and buttons fade, or change at once.
    fn settings_motion(&self, lay: Layout) -> Element<'_, Message> {
        let buttons: Vec<Element<'_, Message>> = crate::MOTION_CHOICES
            .iter()
            .map(|(label, reduced)| {
                let selected = self.reduce_motion == *reduced;
                let b = button(text(*label).size(theme::ty::SMALL)).padding([7, 16]).style(theme::segment_glow(self.glow("motion", label, selected)));
                if selected { b } else { b.on_press(Message::SetMotion(*reduced)) }.into()
            })
            .collect();
        let switch = iced::widget::container(row(buttons).spacing(2)).padding(3).style(theme::inset);
        panel(lay.head("Motion", "Reduced makes pages and buttons change at once instead of fading and sliding. The window uses no animation while nothing is changing either way.", switch.into()))
    }

    fn settings_about(&self) -> Element<'_, Message> {
        panel(
            column![
                text("About").size(theme::ty::HEADING),
                summary_row("Version", env!("CARGO_PKG_VERSION").to_string(), col().text),
                summary_row("Licence", "MIT".to_string(), col().text),
                summary_row("Project", "github.com/AnimeshMudit/ideapad-control".to_string(), col().text),
                summary_row("Settings kept by the service", "/var/lib/ideapad-control".to_string(), col().text),
                summary_row("Kept by this window", "~/.config/ideapad-control".to_string(), col().text),
                text("Not affiliated with Lenovo or AMD. It only talks to standard Linux kernel interfaces.").size(theme::ty::SMALL).color(col().muted),
            ]
            .spacing(10),
        )
    }

    fn settings_keys(&self) -> Element<'_, Message> {
        let mut c = column![text("Keys in this window").size(theme::ty::HEADING)].spacing(10);
        for (k, what) in KEYS.iter().take(3) {
            c = c.push(row![text(*k).size(theme::ty::SMALL).font(theme::MONO).width(Length::Fixed(110.0)), text(*what).size(theme::ty::SMALL).color(col().muted).width(Length::Fill)].spacing(10));
        }
        c = c.push(text("Shortcuts for the laptop itself (profile, CPU boost, backlight…) are set on the Shortcuts page.").size(theme::ty::SMALL).color(col().muted));
        panel(c)
    }

    /// Every term the window uses, explained: the same text as the hover "?", for anyone who cannot hover.
    fn glossary(&self) -> Element<'_, Message> {
        let mut c = column![
            text("What the words mean").size(theme::ty::HEADING),
            text("The same explanations as the \"?\" next to each setting.").size(theme::ty::SMALL).color(col().muted),
        ]
        .spacing(10);
        for t in crate::help::TERMS {
            c = c.push(column![text(t.name).size(theme::ty::SMALL).color(col().text), text(t.plain).size(theme::ty::SMALL).color(col().muted)].spacing(2));
        }
        panel(c)
    }

    fn settings_state(&self) -> Element<'_, Message> {
        let forget = button(text("Forget").size(theme::ty::SMALL)).padding([7, 14]).style(theme::ghost).on_press(Message::ForgetState);
        panel(
            row![
                column![
                    text("Remembered").size(theme::ty::HEADING),
                    text("The window reopens on the page you were on, with the readings you pinned, and does not repeat the first-run tips. Forgetting resets all three.").size(theme::ty::SMALL).color(col().muted),
                ]
                .spacing(4)
                .width(Length::Fill),
                space::horizontal().width(8),
                forget,
            ]
            .align_y(Alignment::Center),
        )
    }

    /// What this laptop is and which controls it supports (never serial numbers).
    fn laptop_section(&self, lay: Layout) -> Element<'_, Message> {
        let title = column![
            text("This laptop").size(theme::ty::HEADING + 3.0),
            text("What this machine is, and which controls it supports. Serial numbers are never shown.").size(theme::ty::SMALL).color(col().muted),
        ]
        .spacing(4);
        let group = |name: &'static str| -> Element<'_, Message> {
            let mut rows = column![text(name).size(theme::ty::HEADING)].spacing(12);
            for r in self.info.iter().filter(|r| r.group == name) {
                rows = rows.push(summary_row(r.label, r.value.clone(), col().text));
            }
            panel(rows)
        };
        let mut controls = column![
            text("Supported controls").size(theme::ty::HEADING),
            text("A control is offered only if this laptop's kernel exposes it.").size(theme::ty::SMALL).color(col().muted),
        ]
        .spacing(12);
        if self.controls.is_empty() {
            controls = controls.push(text("Start the background service to see this list.").size(theme::ty::SMALL).color(col().faint));
        }
        for c in &self.controls {
            let (word, color) = if c.4 { ("available", col().green) } else { ("not exposed", col().faint) };
            controls = controls.push(summary_row(control_label(&c.0), word.to_string(), color));
        }
        let left = column![group("Laptop"), group("System"), group("Battery")].spacing(16).width(Length::FillPortion(1));
        let right = column![panel(controls), group("Drivers")].spacing(16).width(Length::FillPortion(1));
        let body: Element<'_, Message> = if lay.two_columns() { row![left, right].spacing(16).into() } else { column![left, right].spacing(16).into() };
        column![title, body].spacing(14).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_have_names_a_person_would_use() {
        for (id, want) in [("kbd-backlight", "Keyboard backlight"), ("charge-type", "Charging mode"), ("conservation", "Battery conservation mode"), ("cpu-boost", "CPU boost"), ("usb-charging", "Always-on USB charging")] {
            assert_eq!(control_label(id), want);
        }
        assert_eq!(control_label("some-new_control"), "some new control", "an unknown id is at least made readable");
    }

    #[test]
    fn the_keys_listed_are_the_ones_the_window_handles() {
        assert!(KEYS.iter().any(|(k, _)| k.starts_with("Ctrl")) && KEYS.iter().any(|(k, _)| *k == "/") && KEYS.iter().any(|(k, _)| *k == "Esc"));
    }
}
