//! The Overview page: how the laptop is doing, and the things you do most, on one screen.
//!
//! Everything here is a summary or a shortcut to something on another page; the controls themselves
//! stay on the Controls page, so there is one place to change each setting.

use crate::theme::{self, col};
use crate::{panel, stat_tile, App, Layout, Message, Page};
use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Element, Length};

/// How serious a note is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// Worth a look now.
    Warn,
    /// Good to know.
    Info,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub level: Level,
    pub text: String,
}

/// What the notes are worked out from.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub battery_pct: Option<f64>,
    pub discharging: bool,
    pub cpu_c: Option<f64>,
    /// Full capacity as a percentage of the design capacity.
    pub health_pct: Option<f64>,
    pub conservation_on: Option<bool>,
}

/// The first-run tips, one line each.
pub const TIPS: [&str; 4] = [
    "Change how the laptop behaves right here, or on the Controls page. Hover a ? anywhere for a plain explanation; Settings has the full list.",
    "The power profile is the quickest lever: Power saver lasts longest, Performance is fastest.",
    "Ctrl + 1 to 6 switch pages. On Shortcuts you can put any of this on a key and see what every shortcut does.",
    "Changes that need permission ask for your approval once. The notice that appears afterwards has an Undo.",
];

pub const LOW_BATTERY: f64 = 15.0;
pub const HOT_CPU: f64 = 90.0;
pub const WORN_BATTERY: f64 = 80.0;

/// The things on this laptop that deserve a look, most pressing first. Nothing is made up: each note
/// is a plain reading compared with a fixed limit.
pub fn attention(f: &Facts) -> Vec<Note> {
    let mut out = Vec::new();
    if let Some(p) = f.battery_pct.filter(|p| *p <= LOW_BATTERY && f.discharging) {
        out.push(Note { level: Level::Warn, text: format!("The battery is low ({p:.0}%) and not charging. Plug in soon.") });
    }
    if let Some(c) = f.cpu_c.filter(|c| *c >= HOT_CPU) {
        out.push(Note { level: Level::Warn, text: format!("The processor is very hot ({c:.0} °C). If this lasts, check the vents and what is running.") });
    }
    if let Some(h) = f.health_pct.filter(|h| *h < WORN_BATTERY) {
        out.push(Note { level: Level::Info, text: format!("The battery holds {h:.0}% of what it did when new, so it runs for less time than it used to.") });
    }
    if f.conservation_on == Some(true) {
        out.push(Note { level: Level::Info, text: "Conservation mode is on: charging stops at about 60% to keep the battery healthy.".into() });
    }
    out
}

/// One sentence on what a power profile means.
pub fn profile_blurb(profile: &str) -> &'static str {
    match profile {
        "power-saver" => "Quietest and coolest, with the longest battery life.",
        "balanced" => "A sensible middle: responsive, without wasting power.",
        "performance" => "Fastest, but it uses more power and runs warmer.",
        _ => "",
    }
}

pub fn profile_name(profile: &str) -> &'static str {
    match profile {
        "power-saver" => "Power saver",
        "balanced" => "Balanced",
        "performance" => "Performance",
        _ => "Unknown",
    }
}

impl App {
    fn facts(&self) -> Facts {
        let roles = self.roles();
        Facts {
            battery_pct: self.float(&roles.battery_label("charge")),
            discharging: self.discharging(),
            cpu_c: self.float(roles.cpu_temp_label()),
            health_pct: self.float(&roles.battery_label("health")),
            conservation_on: self.control("conservation").filter(|c| c.4).map(|c| c.3 == "on"),
        }
    }

    pub fn overview_page(&self, lay: Layout) -> Element<'_, Message> {
        let product = match self.reading("Product") {
            Some(ideapad_control_core::Value::Text(s)) => s.clone(),
            _ => "This laptop".into(),
        };
        let profile = self.control("profile").filter(|c| c.4).map(|c| c.3.clone()).unwrap_or_default();
        let source = if self.discharging() { "on battery" } else { "plugged in" };
        let subtitle = if profile.is_empty() { format!("{product} · {source}") } else { format!("{product} · {} profile · {source}", profile_name(&profile).to_lowercase()) };
        let title = column![text("Overview").size(theme::ty::TITLE), text(subtitle).size(theme::ty::SMALL).color(col().muted)].spacing(4);

        let mut main = column![].spacing(16);
        if !self.tips_done {
            main = main.push(self.overview_tips());
        }
        main = main.push(self.overview_now(lay));
        if let Some(notes) = self.overview_attention() {
            main = main.push(notes);
        }
        let main = main.push(self.overview_profile(lay, &profile));
        let side = column![self.presets_panel(), self.overview_automation()].spacing(16);
        let body: Element<'_, Message> = if lay.two_columns() {
            row![main.width(Length::FillPortion(5)), side.width(Length::FillPortion(3))].spacing(16).into()
        } else {
            column![main, side].spacing(16).into()
        };
        column![title, body].spacing(18).into()
    }

    /// A few lines for someone seeing the window for the first time. Dismissed once, remembered.
    fn overview_tips(&self) -> Element<'_, Message> {
        let tip = |what: &'static str| -> Element<'_, Message> {
            row![text("•").size(theme::ty::SMALL).color(col().amber).width(Length::Fixed(12.0)), text(what).size(theme::ty::SMALL).color(col().text).width(Length::Fill)].spacing(6).into()
        };
        let got_it = button(text("Got it").size(theme::ty::SMALL)).padding([6, 14]).style(theme::chip_button(true)).on_press(Message::DismissTips);
        panel(
            column![
                text("A few things worth knowing").size(theme::ty::HEADING),
                tip(TIPS[0]),
                tip(TIPS[1]),
                tip(TIPS[2]),
                tip(TIPS[3]),
                row![space::horizontal(), got_it],
            ]
            .spacing(8),
        )
    }

    /// Battery and temperatures: the "how is it doing right now" card.
    fn overview_now(&self, lay: Layout) -> Element<'_, Message> {
        let roles = self.roles();
        let fmt = |v: Option<f64>, unit: &str| v.map_or("n/a".to_string(), |v| format!("{v:.0} {unit}"));
        let charge = self.float(&roles.battery_label("charge")).map_or("n/a".to_string(), |v| format!("{v:.0}%"));
        let status = self.text_of(&roles.battery_label("status")).to_lowercase();
        let draw = self.float(&roles.battery_label("power draw")).map(|w| format!(" · {w:.1} W")).unwrap_or_default();
        let left = self.time_left().map(|t| format!(" · about {t} left")).unwrap_or_default();
        let history = button(text("View history").size(theme::ty::SMALL).color(col().amber)).padding([3, 6]).style(theme::ghost).on_press(Message::OpenCharts);
        let big = row![
            text(charge).size(theme::ty::TITLE + 12.0).font(theme::MONO).color(col().green),
            column![text("Battery").size(theme::ty::LABEL).color(col().text), text(format!("{status}{draw}{left}")).size(theme::ty::SMALL).color(col().muted)].spacing(3),
        ]
        .spacing(16)
        .align_y(Alignment::Center);
        let temps: Element<'_, Message> = {
            let tiles = vec![stat_tile("CPU temp", fmt(self.float(roles.cpu_temp_label()), "°C"), col().text), stat_tile("GPU temp", fmt(self.float(roles.gpu_temp_label()), "°C"), col().text)];
            if lay.main_inner() < 420.0 { column(tiles).spacing(10).into() } else { row(tiles).spacing(10).into() }
        };
        let mut card = column![row![text("Right now").size(theme::ty::HEADING), space::horizontal(), history].align_y(Alignment::Center), big, temps].spacing(14);
        // When all is well, say so in one line here; a card of its own appears only when there is something to report.
        if attention(&self.facts()).is_empty() {
            card = card.push(text("✓ Nothing needs attention").size(theme::ty::SMALL).color(col().green));
        }
        panel(card)
    }

    fn overview_profile(&self, lay: Layout, profile: &str) -> Element<'_, Message> {
        let blurb = profile_blurb(profile);
        let hint = if blurb.is_empty() { "Choose how hard the laptop works." } else { blurb };
        panel(lay.head_help("Power profile", "profile", hint, self.segmented("profile", &[("Power saver", "power-saver"), ("Balanced", "balanced"), ("Performance", "performance")])))
    }

    fn overview_attention(&self) -> Option<Element<'_, Message>> {
        let notes = attention(&self.facts());
        if notes.is_empty() {
            return None;
        }
        let mut body = column![text("Needs attention").size(theme::ty::HEADING)].spacing(10);
        for n in notes {
            let (mark, color) = match n.level {
                Level::Warn => ("!", col().red),
                Level::Info => ("i", col().peach),
            };
            body = body.push(row![text(mark).size(theme::ty::SMALL).color(color).width(Length::Fixed(14.0)), text(n.text).size(theme::ty::SMALL).color(col().text).width(Length::Fill)].spacing(8));
        }
        Some(panel(body))
    }

    /// Whether auto power mode and the battery saver are on, with a way to the page where they change.
    fn overview_automation(&self) -> Element<'_, Message> {
        let line = |name: &'static str, topic: &'static str, state: String, on: bool| -> Element<'_, Message> {
            let mut label = row![text(name).size(theme::ty::SMALL).color(col().muted)].spacing(6).align_y(Alignment::Center);
            if let Some(i) = crate::help::icon(topic) {
                label = label.push(i);
            }
            row![label.width(Length::Fill), text(state).size(theme::ty::SMALL).color(if on { col().green } else { col().faint })].align_y(Alignment::Center).into()
        };
        let auto = match self.auto {
            Some((true, plugged, active)) => (if active { "on, maximum applied".to_string() } else if plugged { "on".to_string() } else { "on, waiting for the charger".to_string() }, true),
            Some((false, ..)) => ("off".to_string(), false),
            None => ("not available".to_string(), false),
        };
        let saver = match self.saver {
            Some((true, percent, applied)) => (if applied { format!("on at {percent}%, active now") } else { format!("on at {percent}%") }, true),
            Some((false, ..)) => ("off".to_string(), false),
            None => ("not available".to_string(), false),
        };
        let change = button(text("Change on Controls").size(theme::ty::SMALL)).padding([6, 12]).style(theme::ghost).on_press(Message::Page(Page::Controls));
        panel(
            column![
                text("Automatic modes").size(theme::ty::HEADING),
                text("Maximum performance while plugged in, and a gentler profile when the battery runs low.").size(theme::ty::SMALL).color(col().muted),
                line("Auto power mode", "auto-power", auto.0, auto.1),
                line("Battery saver", "battery-saver", saver.0, saver.1),
                container(change).padding([4, 0]),
            ]
            .spacing(10),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        Facts { battery_pct: Some(60.0), discharging: true, cpu_c: Some(55.0), health_pct: Some(95.0), conservation_on: Some(false) }
    }

    #[test]
    fn the_tips_are_short_and_say_where_to_look() {
        assert_eq!(TIPS.len(), 4);
        for t in TIPS {
            assert!(t.len() <= 170 && t.ends_with('.'), "{t}");
        }
        assert!(TIPS[0].contains('?') && TIPS[2].contains("Ctrl"));
    }

    #[test]
    fn a_healthy_laptop_has_nothing_to_report() {
        assert!(attention(&facts()).is_empty());
        assert!(attention(&Facts::default()).is_empty(), "no readings, no notes");
    }

    #[test]
    fn a_low_battery_only_matters_while_it_is_draining() {
        let low = Facts { battery_pct: Some(12.0), ..facts() };
        let n = attention(&low);
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].level, Level::Warn);
        assert!(n[0].text.contains("12%") && n[0].text.contains("Plug in"));
        assert!(attention(&Facts { discharging: false, ..low.clone() }).is_empty(), "plugged in: no alarm");
        assert!(attention(&Facts { battery_pct: Some(15.0), ..facts() }).len() == 1, "the limit itself counts");
        assert!(attention(&Facts { battery_pct: Some(16.0), ..facts() }).is_empty());
    }

    #[test]
    fn heat_wear_and_conservation_are_reported_in_order_of_urgency() {
        let all = Facts { battery_pct: Some(10.0), cpu_c: Some(97.0), health_pct: Some(70.0), conservation_on: Some(true), ..facts() };
        let n = attention(&all);
        let levels: Vec<Level> = n.iter().map(|n| n.level).collect();
        assert_eq!(levels, vec![Level::Warn, Level::Warn, Level::Info, Level::Info], "warnings first");
        assert!(n[1].text.contains("97 °C"));
        assert!(n[2].text.contains("70%") && n[3].text.contains("Conservation mode is on"));
        assert!(attention(&Facts { cpu_c: Some(89.9), ..facts() }).is_empty() && attention(&Facts { cpu_c: Some(90.0), ..facts() }).len() == 1);
        assert!(attention(&Facts { health_pct: Some(80.0), ..facts() }).is_empty(), "exactly at the limit is not worn");
    }

    #[test]
    fn a_battery_reading_above_one_hundred_percent_is_not_a_problem() {
        assert!(attention(&Facts { health_pct: Some(101.3), ..facts() }).is_empty());
    }

    #[test]
    fn profiles_have_plain_names_and_explanations() {
        for p in ["power-saver", "balanced", "performance"] {
            assert!(!profile_blurb(p).is_empty() && profile_name(p) != "Unknown");
        }
        assert_eq!(profile_blurb("x"), "");
        assert_eq!(profile_name("x"), "Unknown");
        assert!(profile_blurb("performance").contains("warmer"));
    }
}
