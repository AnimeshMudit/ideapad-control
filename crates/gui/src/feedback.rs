//! Feedback: what just happened (toasts, with Undo for a changed control) and the confirmation card.
//!
//! The app's code sets `status` to a sentence wherever something happens. This module turns each new
//! sentence into a toast that is easy to see, says whether it worked, goes away by itself, and, for a
//! control that changed, offers to put the old value back.

use crate::theme::{self, col};
use crate::{App, Message};
use iced::widget::{button, column, container, row, space, stack, text};
use iced::{Alignment, Element, Length};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Waiting for something (usually the authorization prompt). Replaced by the outcome.
    Pending,
    Done,
    Failed,
}

/// Which kind of toast a status sentence is.
pub fn kind_of(status: &str) -> Kind {
    let s = status.trim();
    if s.ends_with('…') || s.starts_with("Waiting") {
        Kind::Pending
    } else if s.starts_with("Not ") || s.starts_with("Could not") || s.starts_with("Cannot") || s.contains("failed") || s.contains("not applied") {
        Kind::Failed
    } else {
        Kind::Done
    }
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub id: u64,
    pub text: String,
    pub kind: Kind,
    pub born: Instant,
    /// (control, previous value): pressing Undo sets it back.
    pub undo: Option<(String, String)>,
}

impl Toast {
    fn lifetime(&self) -> Duration {
        match self.kind {
            Kind::Done if self.undo.is_some() => Duration::from_secs(8),
            Kind::Done => Duration::from_secs(5),
            Kind::Failed => Duration::from_secs(10),
            // A stuck prompt should not leave this up for ever.
            Kind::Pending => Duration::from_secs(90),
        }
    }
}

/// At most this many toasts are shown at once; the oldest give way.
const MAX_SHOWN: usize = 3;

#[derive(Debug, Default)]
pub struct Toasts {
    list: Vec<Toast>,
    next: u64,
}

impl Toasts {
    pub fn all(&self) -> &[Toast] {
        &self.list
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Show `text`. A waiting toast is replaced by whatever comes next, since that is its outcome.
    pub fn push(&mut self, text: &str, undo: Option<(String, String)>, now: Instant) -> u64 {
        let kind = kind_of(text);
        self.list.retain(|t| t.kind != Kind::Pending);
        self.next += 1;
        let undo = if kind == Kind::Done { undo } else { None };
        self.list.push(Toast { id: self.next, text: text.to_string(), kind, born: now, undo });
        while self.list.len() > MAX_SHOWN {
            self.list.remove(0);
        }
        self.next
    }

    pub fn expire(&mut self, now: Instant) {
        self.list.retain(|t| now.saturating_duration_since(t.born) < t.lifetime());
    }

    pub fn dismiss(&mut self, id: u64) {
        self.list.retain(|t| t.id != id);
    }

    pub fn dismiss_all(&mut self) {
        self.list.clear();
    }

    /// The undo of a toast, removing the toast (an undo is used once).
    pub fn take_undo(&mut self, id: u64) -> Option<(String, String)> {
        let undo = self.list.iter().find(|t| t.id == id).and_then(|t| t.undo.clone());
        if undo.is_some() {
            self.dismiss(id);
        }
        undo
    }
}

/// A question to answer before something with a side effect the user may not expect.
#[derive(Debug, Clone)]
pub struct Confirm {
    pub title: String,
    pub body: String,
    pub yes: String,
    /// What to do on yes.
    pub then: Box<Message>,
}

/// An error as a sentence a person can act on. The raw text is written for programmers ("not authorized
/// for org.ideapadcontrol.set-control", "wrote 'on' but read back 'off'"); anything not recognised is
/// returned unchanged rather than guessed at.
pub fn friendly(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let has = |s: &str| lower.contains(s);
    let said = if has("not authorized") || has("authorization check unavailable") || has("authorization was cancelled") || has("dismissed") && has("authoriz") {
        "You did not authorize the change, or the authorization window was closed. Nothing was changed."
    } else if has("could not be restored") {
        "The laptop did not accept the change, and the previous setting could not be put back. Check that setting on the Controls page."
    } else if has("read back") {
        "The laptop did not accept the change, so the previous setting was kept."
    } else if has("permission denied") {
        "This needs permission the window does not have. Check that the background service is running (Settings, then Run the checks)."
    } else if has("is not supported on this machine") {
        "This laptop does not support that."
    } else if has("is not valid for") || has("not a valid") {
        "That value is not allowed for this setting."
    } else if has("worker thread is not running") {
        "The background service is having trouble. Run the checks in Settings."
    } else if has("serviceunknown") || has("namehasnoowner") || has("not provided by any .service") || has("could not connect") {
        "The background service is not running."
    } else if has("powerprofilesctl") && (has("not found") || has("no such file")) {
        "The system power profile service (power-profiles-daemon) is missing, so the power profile cannot be changed."
    } else {
        return raw.to_string();
    };
    said.to_string()
}

/// A preset that would turn on conservation mode (or the long-life charge limit, the same switch)
/// stops the battery charging at about 60 %. That is a deliberate choice, so it is asked about.
pub fn preset_needs_confirmation(steps: &[(String, String)]) -> bool {
    steps.iter().any(|(id, v)| (id == "conservation" && v == "on") || (id == "charge-type" && v == "long-life"))
}

impl App {
    /// The toast layer drawn over the page: stacked at the bottom right.
    pub fn overlay<'a>(&'a self, base: Element<'a, Message>) -> Element<'a, Message> {
        let mut layers = vec![base];
        if !self.toasts.is_empty() {
            let cards: Vec<Element<'a, Message>> = self.toasts.all().iter().map(toast_card).collect();
            layers.push(container(column(cards).spacing(8).width(Length::Fixed(380.0))).width(Length::Fill).height(Length::Fill).padding(20).align_x(Alignment::End).align_y(Alignment::End).into());
        }
        if let Some(c) = &self.confirm {
            layers.push(confirm_layer(c));
        }
        stack(layers).width(Length::Fill).height(Length::Fill).into()
    }
}

fn toast_card(t: &Toast) -> Element<'_, Message> {
    let accent = match t.kind {
        Kind::Pending => col().amber,
        Kind::Done => col().green,
        Kind::Failed => col().red,
    };
    let mark = match t.kind {
        Kind::Pending => "…",
        Kind::Done => "✓",
        Kind::Failed => "!",
    };
    let mut r = row![text(mark).size(theme::ty::BODY).color(accent), text(t.text.clone()).size(theme::ty::SMALL).color(col().text).width(Length::Fill)].spacing(10).align_y(Alignment::Center);
    if t.undo.is_some() {
        r = r.push(button(text("Undo").size(theme::ty::SMALL)).padding([5, 12]).style(theme::chip_button(false)).on_press(Message::Undo(t.id)));
    }
    if t.kind != Kind::Pending {
        r = r.push(button(text("✕").size(theme::ty::SMALL).color(col().muted)).padding([4, 8]).style(theme::ghost).on_press(Message::ToastDismiss(t.id)));
    }
    container(r).padding([10, 14]).width(Length::Fill).style(theme::toast(accent)).into()
}

fn confirm_layer(c: &Confirm) -> Element<'_, Message> {
    let card = container(
        column![
            text(c.title.clone()).size(theme::ty::HEADING),
            text(c.body.clone()).size(theme::ty::BODY).color(col().muted),
            row![
                space::horizontal(),
                button(text("Cancel").size(theme::ty::SMALL)).padding([8, 16]).style(theme::ghost).on_press(Message::ConfirmNo),
                button(text(c.yes.clone()).size(theme::ty::SMALL)).padding([8, 16]).style(theme::chip_button(true)).on_press(Message::ConfirmYes),
            ]
            .spacing(10),
        ]
        .spacing(14)
        .width(Length::Fixed(440.0)),
    )
    .padding(22)
    .style(theme::panel);
    container(card).width(Length::Fill).height(Length::Fill).center_x(Length::Fill).center_y(Length::Fill).style(theme::veil(0.6)).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t0() -> Instant {
        Instant::now()
    }

    #[test]
    fn raw_errors_become_sentences_a_person_can_act_on() {
        for (raw, must_contain) in [
            ("not authorized for org.ideapadcontrol.set-control", "did not authorize"),
            ("authorization check unavailable", "did not authorize"),
            ("wrote 'on' but read back 'off'; previous value restored", "previous setting was kept"),
            ("wrote 'on' but read back 'off'; previous value could NOT be restored", "could not be put back"),
            ("permission denied writing /sys/x/y; this needs root", "background service is running"),
            ("'conservation' is not supported on this machine", "does not support"),
            ("'x' is not valid for 'profile' (allowed: a, b)", "not allowed"),
            ("worker thread is not running", "having trouble"),
            ("org.freedesktop.DBus.Error.ServiceUnknown: The name is not activatable", "not running"),
            ("powerprofilesctl: No such file or directory", "power-profiles-daemon"),
        ] {
            let said = friendly(raw);
            assert!(said.contains(must_contain), "{raw:?} became {said:?}");
            assert!(!said.contains("org.") && !said.contains("sysfs"), "no leftover plumbing: {said}");
        }
        assert_eq!(friendly("something nobody has seen before"), "something nobody has seen before", "unknown text is passed through, not invented");
        assert_eq!(friendly(""), "");
    }

    #[test]
    fn a_status_sentence_is_classified() {
        assert_eq!(kind_of("Waiting for authorization…"), Kind::Pending);
        assert_eq!(kind_of("Reloading Hyprland…"), Kind::Pending);
        assert_eq!(kind_of("Not changed: authorization was cancelled"), Kind::Failed);
        assert_eq!(kind_of("Not saved: disk full"), Kind::Failed);
        assert_eq!(kind_of("Cannot switch that off: x"), Kind::Failed);
        assert_eq!(kind_of("Saved SUPER + J, but not applied to the running session yet (x)"), Kind::Failed);
        assert_eq!(kind_of("cpu-boost: on → off"), Kind::Done);
        assert_eq!(kind_of("Auto power mode on"), Kind::Done);
        assert_eq!(kind_of("Saved preset 'Gaming'"), Kind::Done);
    }

    #[test]
    fn an_outcome_replaces_the_waiting_toast() {
        let mut t = Toasts::default();
        let now = t0();
        t.push("Waiting for authorization…", None, now);
        assert_eq!(t.all().len(), 1);
        t.push("cpu-boost: on → off", Some(("cpu-boost".into(), "on".into())), now);
        assert_eq!(t.all().len(), 1, "the outcome took the waiting toast's place");
        assert_eq!(t.all()[0].kind, Kind::Done);
    }

    #[test]
    fn only_a_success_offers_undo() {
        let mut t = Toasts::default();
        let now = t0();
        t.push("Not changed: refused", Some(("x".into(), "y".into())), now);
        assert!(t.all()[0].undo.is_none(), "there is nothing to undo after a failure");
        t.push("x: a → b", Some(("x".into(), "a".into())), now);
        assert!(t.all().last().unwrap().undo.is_some());
    }

    #[test]
    fn undo_is_used_once_and_removes_its_toast() {
        let mut t = Toasts::default();
        let id = t.push("x: a → b", Some(("x".into(), "a".into())), t0());
        assert_eq!(t.take_undo(id), Some(("x".into(), "a".into())));
        assert!(t.is_empty());
        assert_eq!(t.take_undo(id), None);
        assert_eq!(t.take_undo(999), None);
    }

    #[test]
    fn toasts_expire_after_their_lifetime_and_failures_stay_longer() {
        let mut t = Toasts::default();
        let now = t0();
        t.push("Saved it", None, now);
        t.push("Not changed: no", None, now);
        t.expire(now + Duration::from_secs(4));
        assert_eq!(t.all().len(), 2);
        t.expire(now + Duration::from_secs(6));
        assert_eq!(t.all().len(), 1, "the success is gone, the failure is not");
        assert_eq!(t.all()[0].kind, Kind::Failed);
        t.expire(now + Duration::from_secs(11));
        assert!(t.is_empty());
    }

    #[test]
    fn an_undo_toast_gets_longer_to_act_on() {
        let mut t = Toasts::default();
        let now = t0();
        t.push("x: a → b", Some(("x".into(), "a".into())), now);
        t.expire(now + Duration::from_secs(6));
        assert_eq!(t.all().len(), 1);
        t.expire(now + Duration::from_secs(9));
        assert!(t.is_empty());
    }

    #[test]
    fn a_waiting_toast_does_not_hang_around_for_ever() {
        let mut t = Toasts::default();
        let now = t0();
        t.push("Waiting for authorization…", None, now);
        t.expire(now + Duration::from_secs(60));
        assert_eq!(t.all().len(), 1);
        t.expire(now + Duration::from_secs(91));
        assert!(t.is_empty());
    }

    #[test]
    fn no_more_than_three_are_shown_and_dismiss_works() {
        let mut t = Toasts::default();
        let now = t0();
        let ids: Vec<u64> = (0..5).map(|i| t.push(&format!("done {i}"), None, now)).collect();
        assert_eq!(t.all().len(), 3);
        assert_eq!(t.all()[0].text, "done 2", "the oldest gave way");
        t.dismiss(ids[3]);
        assert_eq!(t.all().len(), 2);
        t.dismiss_all();
        assert!(t.is_empty());
    }

    #[test]
    fn presets_that_stop_charging_at_sixty_percent_are_asked_about() {
        let s = |v: &[(&str, &str)]| v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        assert!(preset_needs_confirmation(&s(&[("profile", "balanced"), ("conservation", "on")])));
        assert!(preset_needs_confirmation(&s(&[("charge-type", "long-life")])));
        assert!(!preset_needs_confirmation(&s(&[("conservation", "off"), ("charge-type", "fast")])));
        assert!(!preset_needs_confirmation(&s(&[("profile", "performance"), ("cpu-boost", "on")])));
        assert!(!preset_needs_confirmation(&[]));
    }
}
