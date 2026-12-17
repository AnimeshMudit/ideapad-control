//! Plain-language explanations of the words the window uses.
//!
//! One catalogue feeds both the hover "?" next to a label and the glossary in Settings, so the two
//! can never disagree. Each entry says what the thing *is* and what it does for you, without
//! assuming you know what a governor or a sysfs file is.

use crate::theme::{self, col};
use crate::Message;
use iced::widget::{container, text, tooltip};
use iced::{Alignment, Element, Length};

pub struct Term {
    pub id: &'static str,
    /// The name as shown in the glossary.
    pub name: &'static str,
    pub plain: &'static str,
}

pub const TERMS: &[Term] = &[
    Term {
        id: "profile",
        name: "Power profile",
        plain: "How hard the laptop works. Power saver is quietest and lasts longest on battery; Balanced is a sensible middle; Performance is fastest, but uses more power and runs warmer.",
    },
    Term {
        id: "governor",
        name: "CPU speed policy (governor)",
        plain: "The rule the processor follows to pick its speed. \"performance\" keeps it high; \"powersave\" lets it drop when little is happening.",
    },
    Term {
        id: "energy-pref",
        name: "Speed or saving (energy preference)",
        plain: "A hint to the processor about whether to favour speed or saving power. It normally follows the power profile.",
    },
    Term {
        id: "platform-target",
        name: "Platform power mode",
        plain: "The laptop's own power setting (called amd-pmf on AMD machines). It follows the power profile and also limits how much power the chip may draw.",
    },
    Term {
        id: "charge-type",
        name: "Charging mode",
        plain: "Fast charges at full speed. Standard is gentler. Long life stops charging at about 60% to keep the battery healthy; it is the same switch as conservation mode.",
    },
    Term {
        id: "conservation",
        name: "Conservation mode",
        plain: "Stops charging at about 55 to 60% while the laptop is plugged in, which slows the battery's ageing. Useful if the laptop mostly stays on its charger.",
    },
    Term {
        id: "cpu-boost",
        name: "CPU boost",
        plain: "Lets the processor briefly run faster than its normal top speed. Turning it off runs cooler and quieter and saves battery, at a lower peak speed.",
    },
    Term {
        id: "kbd-backlight",
        name: "Keyboard backlight",
        plain: "Off, low or high. It is not remembered after a restart, and the Fn key changes it too.",
    },
    Term {
        id: "fn-lock",
        name: "Fn lock",
        plain: "When on, the F1 to F12 keys act as plain function keys and you hold Fn for volume, brightness and the other special functions. When off it is the other way round.",
    },
    Term {
        id: "usb-charging",
        name: "Always-on USB charging",
        plain: "Keeps the USB ports powered, so a phone can charge from the laptop even when the laptop is off.",
    },
    Term {
        id: "auto-power",
        name: "Auto power mode",
        plain: "Switches to maximum performance when you plug in, and puts your previous settings back when you unplug.",
    },
    Term {
        id: "battery-saver",
        name: "Battery saver",
        plain: "When the charge falls to the level you choose while unplugged, it switches to Power saver with CPU boost off. It ends when you plug in.",
    },
    Term {
        id: "health",
        name: "Battery capacity",
        plain: "How much energy the battery can hold now, compared with when it was new. A new battery can read a little above 100%; the number falls as it ages.",
    },
    Term {
        id: "cycles",
        name: "Charge cycles",
        plain: "One cycle is a full battery's worth of charging, added up over many partial charges. Laptop batteries are usually rated for several hundred.",
    },
    Term {
        id: "gpu-power",
        name: "Graphics power",
        plain: "How much power the graphics chip is using, in watts. It rises when something is drawing on the screen heavily.",
    },
    Term {
        id: "time-left",
        name: "Time left",
        plain: "An estimate from how much power the laptop has been using recently, so it changes as you work.",
    },
    Term {
        id: "history",
        name: "History",
        plain: "The background service records temperatures, power and charge every few seconds, even while this window is closed, and keeps a day of it for the charts and a month of usage.",
    },
    Term {
        id: "service",
        name: "Background service",
        plain: "A small program (ideapad-controld) that runs all the time. It makes the changes that need permission, remembers your settings, and records the history. This window talks to it.",
    },
    Term {
        id: "authorization",
        name: "Authorization",
        plain: "Changing hardware settings asks for your approval or password. Once given it is remembered for a few minutes, so you are not asked every time.",
    },
    Term {
        id: "preset",
        name: "Presets",
        plain: "A named set of settings applied together in one click. Settings this laptop does not have are skipped.",
    },
];

pub fn term(id: &str) -> Option<&'static Term> {
    TERMS.iter().find(|t| t.id == id)
}

/// A small round "?" that explains `id` when hovered. Nothing if there is no such term.
pub fn icon<'a>(id: &str) -> Option<Element<'a, Message>> {
    let t = term(id)?;
    let mark = container(text("?").size(theme::ty::CAPTION).color(col().muted)).width(Length::Fixed(18.0)).height(Length::Fixed(18.0)).center_x(Length::Fixed(18.0)).center_y(Length::Fixed(18.0)).style(theme::help_mark);
    let body = container(
        iced::widget::column![text(t.name).size(theme::ty::SMALL).color(col().amber), text(t.plain).size(theme::ty::SMALL).color(col().text)].spacing(4).max_width(320).align_x(Alignment::Start),
    )
    .padding([10, 12])
    .style(theme::tip);
    Some(tooltip(mark, body, tooltip::Position::Bottom).gap(6).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_term_is_complete_and_unique() {
        let mut ids: Vec<&str> = TERMS.iter().map(|t| t.id).collect();
        ids.sort_unstable();
        let n = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), n, "ids are unique");
        for t in TERMS {
            assert!(!t.id.is_empty() && !t.name.is_empty(), "{}", t.id);
            assert_eq!(t.plain, t.plain.trim(), "{}: stray spaces", t.id);
            assert!(t.plain.len() >= 40, "{}: too thin to explain anything", t.id);
            assert!(t.plain.len() <= 260, "{}: too long for a hover ({} chars)", t.id, t.plain.len());
            assert!(t.plain.ends_with('.'), "{}: a full sentence", t.id);
            assert!(!t.plain.contains('\n'), "{}", t.id);
        }
    }

    #[test]
    fn every_control_the_window_shows_has_an_explanation() {
        for id in ["profile", "charge-type", "conservation", "cpu-boost", "kbd-backlight", "fn-lock", "usb-charging", "auto-power", "battery-saver", "governor", "energy-pref", "platform-target", "health", "cycles"] {
            assert!(term(id).is_some(), "{id} needs an entry");
        }
    }

    #[test]
    fn explanations_do_not_lean_on_words_they_never_explain() {
        // A plain explanation may name a technical word, but only alongside what it means.
        for t in TERMS {
            for jargon in ["sysfs", "ACPI", "polkit", "D-Bus", "daemon"] {
                assert!(!t.plain.contains(jargon), "{}: '{jargon}' is not plain language", t.id);
            }
        }
    }

    #[test]
    fn lookups_work_and_unknown_ids_are_harmless() {
        assert!(term("conservation").unwrap().plain.contains("55 to 60"));
        assert!(term("nonsense").is_none());
        assert!(icon("nonsense").is_none());
        assert!(icon("profile").is_some());
    }
}
