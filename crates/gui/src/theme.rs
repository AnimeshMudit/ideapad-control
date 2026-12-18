//! Colours and widget styles: a dark (warm near-black) and a light (warm paper) appearance, both with amber accents.

use std::sync::atomic::{AtomicBool, Ordering};

use iced::theme::Palette;
use iced::widget::{button, container};
use iced::{Background, Border, Color, Font, Theme};

/// Which colours the window uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Appearance {
    #[default]
    Dark,
    Light,
}

impl Appearance {
    pub const ALL: [(&'static str, Appearance); 2] = [("Dark", Appearance::Dark), ("Light", Appearance::Light)];
    /// The word kept on disk.
    pub fn name(self) -> &'static str {
        match self {
            Appearance::Dark => "dark",
            Appearance::Light => "light",
        }
    }
    pub fn from_name(name: &str) -> Option<Appearance> {
        match name {
            "dark" => Some(Appearance::Dark),
            "light" => Some(Appearance::Light),
            _ => None,
        }
    }
}

/// Every colour the window uses, for one appearance.
#[derive(Debug, Clone, Copy)]
pub struct Colors {
    /// Page background.
    pub bg: Color,
    /// Cards.
    pub panel: Color,
    pub panel_border: Color,
    /// Sunken areas inside cards (segmented controls, chips).
    pub inset: Color,
    pub inset_border: Color,
    pub hover: Color,
    /// Value boxes inside cards.
    pub tile: Color,
    pub text: Color,
    /// Secondary text.
    pub muted: Color,
    /// Tertiary text ("not set", hints): still readable, clearly below `muted`.
    pub faint: Color,
    /// The accent. Used as a fill (with `on_amber` text on it) and as text.
    pub amber: Color,
    pub on_amber: Color,
    pub green: Color,
    pub blue: Color,
    pub peach: Color,
    pub red: Color,
    /// Background and edge of the "needs attention" banner and warning pills.
    pub warn_bg: Color,
    pub warn_border: Color,
    /// Background and edge of the "all good" pill.
    pub ok_bg: Color,
    pub ok_border: Color,
    pub switch_off: Color,
    /// Chart grid lines.
    pub grid: Color,
    /// How dark the shadow under floating cards is.
    pub shadow: f32,
}

/// A warm near-black surface with amber accents. Secondary text is 7.6:1 on a card.
pub static DARK: Colors = Colors {
    bg: Color::from_rgb8(0x11, 0x10, 0x0f),
    panel: Color::from_rgb8(0x1b, 0x19, 0x17),
    panel_border: Color::from_rgb8(0x2c, 0x29, 0x26),
    inset: Color::from_rgb8(0x14, 0x13, 0x12),
    inset_border: Color::from_rgb8(0x2a, 0x27, 0x24),
    hover: Color::from_rgb8(0x26, 0x23, 0x20),
    tile: Color::from_rgb8(0x1f, 0x1d, 0x1a),
    text: Color::from_rgb8(0xed, 0xe9, 0xe4),
    muted: Color::from_rgb8(0xb0, 0xaa, 0xa1),
    faint: Color::from_rgb8(0x92, 0x8c, 0x84),
    amber: Color::from_rgb8(0xf5, 0xa3, 0x12),
    on_amber: Color::from_rgb8(0x1c, 0x14, 0x05),
    green: Color::from_rgb8(0x3d, 0xdc, 0x97),
    blue: Color::from_rgb8(0x86, 0xc9, 0xf4),
    peach: Color::from_rgb8(0xf7, 0xb2, 0x6b),
    red: Color::from_rgb8(0xf0, 0x6a, 0x5e),
    warn_bg: Color::from_rgb8(0x2a, 0x1d, 0x0c),
    warn_border: Color::from_rgb8(0x5a, 0x3d, 0x12),
    ok_bg: Color::from_rgb8(0x12, 0x25, 0x1c),
    ok_border: Color::from_rgb8(0x1e, 0x4a, 0x35),
    switch_off: Color::from_rgb8(0x2f, 0x2c, 0x29),
    grid: Color { r: 1.0, g: 1.0, b: 1.0, a: 0.10 },
    shadow: 0.55,
};

/// Warm paper with a deep amber accent (the bright amber is too pale to read as text on white).
pub static LIGHT: Colors = Colors {
    bg: Color::from_rgb8(0xf4, 0xf0, 0xe9),
    panel: Color::from_rgb8(0xff, 0xfd, 0xf9),
    panel_border: Color::from_rgb8(0xd8, 0xd0, 0xc3),
    inset: Color::from_rgb8(0xec, 0xe7, 0xde),
    inset_border: Color::from_rgb8(0xd3, 0xcb, 0xbd),
    hover: Color::from_rgb8(0xe4, 0xdd, 0xd1),
    tile: Color::from_rgb8(0xf3, 0xee, 0xe6),
    text: Color::from_rgb8(0x1d, 0x1a, 0x16),
    muted: Color::from_rgb8(0x57, 0x4f, 0x45),
    faint: Color::from_rgb8(0x67, 0x5f, 0x53),
    amber: Color::from_rgb8(0x8f, 0x52, 0x00),
    on_amber: Color::from_rgb8(0xff, 0xfa, 0xf0),
    green: Color::from_rgb8(0x0b, 0x6b, 0x42),
    blue: Color::from_rgb8(0x17, 0x5f, 0x94),
    peach: Color::from_rgb8(0x9a, 0x4a, 0x00),
    red: Color::from_rgb8(0xb3, 0x26, 0x1e),
    warn_bg: Color::from_rgb8(0xfb, 0xee, 0xd2),
    warn_border: Color::from_rgb8(0xe0, 0xb3, 0x6a),
    ok_bg: Color::from_rgb8(0xdf, 0xf3, 0xe8),
    ok_border: Color::from_rgb8(0x9f, 0xd4, 0xb6),
    switch_off: Color::from_rgb8(0xc9, 0xc1, 0xb4),
    grid: Color { r: 0.0, g: 0.0, b: 0.0, a: 0.10 },
    shadow: 0.18,
};

static LIGHT_ON: AtomicBool = AtomicBool::new(false);

/// Switch every style and colour to this appearance (takes effect on the next draw).
pub fn set_appearance(a: Appearance) {
    LIGHT_ON.store(a == Appearance::Light, Ordering::Relaxed);
}

#[cfg(test)]
pub fn appearance() -> Appearance {
    if LIGHT_ON.load(Ordering::Relaxed) {
        Appearance::Light
    } else {
        Appearance::Dark
    }
}

/// The colours in use right now.
pub fn col() -> &'static Colors {
    if LIGHT_ON.load(Ordering::Relaxed) {
        &LIGHT
    } else {
        &DARK
    }
}

/// The type scale. Everything the user has to read is at least `CAPTION`; hints and row text are
/// `SMALL`, body copy `BODY`. Use these instead of bare numbers so the scale stays one decision.
pub mod ty {
    pub const CAPTION: f32 = 12.0;
    pub const SMALL: f32 = 13.0;
    pub const BODY: f32 = 14.0;
    pub const LABEL: f32 = 15.0;
    pub const HEADING: f32 = 19.0;
    pub const TITLE: f32 = 30.0;
}

/// Used for numbers and values. Falls back to the default font if not installed.
pub const MONO: Font = Font::with_name("JetBrainsMono Nerd Font");

pub fn app() -> Theme {
    let c = col();
    Theme::custom(
        "IdeaPad Control".to_string(),
        Palette { background: c.bg, text: c.text, primary: c.amber, success: c.green, warning: c.peach, danger: c.red },
    )
}

fn border(color: Color, radius: f32) -> Border {
    Border { color, width: 1.0, radius: radius.into() }
}

pub fn panel(_: &Theme) -> container::Style {
    container::Style { background: Some(Background::Color(col().panel)), border: border(col().panel_border, 14.0), ..Default::default() }
}

pub fn inset(_: &Theme) -> container::Style {
    container::Style { background: Some(Background::Color(col().inset)), border: border(col().inset_border, 9.0), ..Default::default() }
}

/// The round "?" next to a label that explains it when hovered.
pub fn help_mark(_: &Theme) -> container::Style {
    container::Style { background: Some(Background::Color(col().inset)), border: border(col().inset_border, 99.0), ..Default::default() }
}

/// The card that appears when a "?" is hovered.
pub fn tip(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(col().panel)),
        border: border(col().warn_border, 10.0),
        shadow: iced::Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, col().shadow), offset: iced::Vector::new(0.0, 4.0), blur_radius: 14.0 },
        ..Default::default()
    }
}

/// The banner under the top bar that says something needs attention.
pub fn banner(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(col().warn_bg)),
        border: Border { color: col().warn_border, width: 1.0, radius: 0.0.into() },
        ..Default::default()
    }
}

/// A toast: a raised card outlined in the colour of what it says (amber waiting, green done, red failed).
pub fn toast(accent: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(col().panel)),
        border: border(accent, 10.0),
        shadow: iced::Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, col().shadow), offset: iced::Vector::new(0.0, 4.0), blur_radius: 14.0 },
        ..Default::default()
    }
}

/// Small rounded label, e.g. the product name chip.
pub fn chip(_: &Theme) -> container::Style {
    container::Style { background: Some(Background::Color(col().inset)), border: border(col().inset_border, 6.0), ..Default::default() }
}

pub fn pill_ok(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(col().ok_bg)),
        border: border(col().ok_border, 99.0),
        ..Default::default()
    }
}

pub fn pill_warn(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(col().warn_bg)),
        border: border(col().warn_border, 99.0),
        ..Default::default()
    }
}

pub fn line(_: &Theme) -> container::Style {
    container::Style { background: Some(Background::Color(col().panel_border)), ..Default::default() }
}

/// Tile inside a panel (the small value boxes).
pub fn tile(_: &Theme) -> container::Style {
    container::Style { background: Some(Background::Color(col().tile)), border: border(Color::TRANSPARENT, 8.0), ..Default::default() }
}

/// Linear blend of two colours (alpha included); `t` is clamped to 0..=1.
pub fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t, a: a.a + (b.a - a.a) * t }
}

/// Which look a sliding-pill control has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// An amber pill with dark text (settings choices and view switches).
    Accent,
    /// A quiet raised pill (the top-bar tabs).
    Tab,
}

/// The pill that slides behind the options. `alpha` fades it out when nothing is chosen.
pub fn pill(look: Look, alpha: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        let c = col();
        match look {
            Look::Accent => container::Style {
                background: Some(Background::Color(Color { a: alpha, ..c.amber })),
                border: Border { radius: 7.0.into(), ..Default::default() },
                ..Default::default()
            },
            Look::Tab => container::Style {
                background: Some(Background::Color(Color { a: alpha, ..c.hover })),
                border: Border { color: Color { a: alpha, ..c.inset_border }, width: 1.0, radius: 8.0.into() },
                ..Default::default()
            },
        }
    }
}

/// One option's button. It has no fill of its own (the pill is behind it); `t` is how selected it is, 0..=1,
/// so the text colour eases along with the pill.
pub fn pill_option(look: Look, t: f32) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let c = col();
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (idle, selected, radius) = match look {
            Look::Accent => (if matches!(status, button::Status::Disabled) { c.faint } else { c.text }, c.on_amber, 7.0),
            Look::Tab => (c.muted, c.text, 8.0),
        };
        let shown = if matches!(look, Look::Accent) && hovered { c.text } else { idle };
        let fill = if hovered { Some(Background::Color(Color { a: 0.5 * (1.0 - t), ..c.hover })) } else { None };
        button::Style { background: fill, text_color: mix(shown, selected, t), border: Border { radius: radius.into(), ..Default::default() }, ..Default::default() }
    }
}

/// Track of the sliding switch; `t` is 0 (off) to 1 (on).
pub fn switch_track(t: f32, enabled: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        let c = mix(col().switch_off, col().amber, t);
        let c = if enabled { c } else { Color { a: c.a * 0.5, ..c } };
        container::Style { background: Some(Background::Color(c)), border: Border { radius: 12.0.into(), ..Default::default() }, ..Default::default() }
    }
}

/// Knob of the sliding switch.
pub fn switch_knob(t: f32, enabled: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        let c = mix(col().faint, col().on_amber, t);
        let c = if enabled { c } else { Color { a: c.a * 0.6, ..c } };
        container::Style { background: Some(Background::Color(c)), border: Border { radius: 9.0.into(), ..Default::default() }, ..Default::default() }
    }
}

/// A button with no visuals of its own (the switch draws itself).
pub fn bare_button(_: &Theme, _: button::Status) -> button::Style {
    button::Style::default()
}

/// Page background laid over a freshly shown page and faded out: `alpha` 1 (hidden) to 0 (gone).
pub fn veil(alpha: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: (alpha > 0.003).then(|| Background::Color(Color { a: alpha.clamp(0.0, 1.0), ..col().bg })),
        ..Default::default()
    }
}

/// A clickable card (presets, pinned readings): panel look with an amber edge on hover.
pub fn card_button(_: &Theme, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let disabled = matches!(status, button::Status::Disabled);
    button::Style {
        background: Some(Background::Color(if hovered { col().hover } else { col().tile })),
        text_color: if disabled { col().faint } else { col().text },
        border: Border { color: if hovered { col().amber } else { col().panel_border }, width: 1.0, radius: 10.0.into() },
        ..Default::default()
    }
}

/// Plain row/link button with no chrome until hovered.
pub fn ghost(_: &Theme, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: hovered.then_some(Background::Color(col().hover)),
        text_color: col().text,
        // A faint outline so it still reads as a button when it is not hovered.
        border: Border { color: if hovered { col().panel_border } else { col().inset_border }, width: 1.0, radius: 6.0.into() },
        ..Default::default()
    }
}

/// Filter chips on the Sensors page.
pub fn chip_button(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: if selected { Some(Background::Color(col().amber)) } else { hovered.then_some(Background::Color(col().hover)) },
            // A button that cannot be pressed right now looks like it (a selected one is just the chosen option).
            text_color: if selected { col().on_amber } else if status == button::Status::Disabled { col().faint } else { col().text },
            border: Border { color: if selected { col().amber } else { col().panel_border }, width: 1.0, radius: 99.0.into() },
            ..Default::default()
        }
    }
}

/// A filled bar in a small bar chart.
pub fn bar_fill(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(col().green)),
        border: Border { radius: 3.0.into(), ..Border::default() },
        ..container::Style::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_button_that_cannot_be_pressed_looks_dimmed() {
        let style = chip_button(false);
        let on = style(&Theme::Dark, button::Status::Active).text_color;
        let off = style(&Theme::Dark, button::Status::Disabled).text_color;
        assert_ne!(on, off);
        assert_eq!(off, col().faint);
        // The chosen option of a group has nothing to press either, and must stay bright.
        assert_eq!(chip_button(true)(&Theme::Dark, button::Status::Disabled).text_color, col().on_amber);
    }

    fn lin(c: f32) -> f64 {
        let c = f64::from(c);
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    }

    fn luminance(c: Color) -> f64 {
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    }

    /// WCAG contrast ratio, 1 to 21.
    fn contrast(a: Color, b: Color) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    fn both() -> [(&'static str, &'static Colors); 2] {
        [("dark", &DARK), ("light", &LIGHT)]
    }

    #[test]
    fn reading_text_is_legible_on_every_surface_in_both_appearances() {
        for (name, c) in both() {
            let surfaces = [("page", c.bg), ("card", c.panel), ("inset", c.inset), ("hover", c.hover), ("tile", c.tile)];
            for (what, fg) in [("text", c.text), ("muted", c.muted), ("faint", c.faint)] {
                for (on, bg) in surfaces {
                    let r = contrast(fg, bg);
                    assert!(r >= 4.5, "{name}: {what} text on {on} is {r:.2}:1, needs 4.5:1");
                }
            }
        }
    }

    #[test]
    fn accent_colours_are_legible_as_text_in_both_appearances() {
        for (name, c) in both() {
            let surfaces = [("page", c.bg), ("card", c.panel), ("inset", c.inset), ("hover", c.hover), ("tile", c.tile)];
            for (what, fg) in [("amber", c.amber), ("green", c.green), ("blue", c.blue), ("peach", c.peach), ("red", c.red)] {
                for (on, bg) in surfaces {
                    let r = contrast(fg, bg);
                    assert!(r >= 4.5, "{name}: {what} on {on} is {r:.2}:1, needs 4.5:1");
                }
            }
            // The banner and the two pills carry text of their own colour on a tinted background.
            for (what, fg, bg) in [("amber on the banner", c.amber, c.warn_bg), ("peach on the warning pill", c.peach, c.warn_bg), ("text on the banner", c.text, c.warn_bg), ("green on the ok pill", c.green, c.ok_bg), ("text on the ok pill", c.text, c.ok_bg)] {
                let r = contrast(fg, bg);
                assert!(r >= 4.5, "{name}: {what} is {r:.2}:1, needs 4.5:1");
            }
        }
    }

    #[test]
    fn text_on_the_amber_fill_is_legible_in_both_appearances() {
        for (name, c) in both() {
            let r = contrast(c.on_amber, c.amber);
            assert!(r >= 4.5, "{name}: button text on amber is {r:.2}:1, needs 4.5:1");
        }
    }

    #[test]
    fn the_switch_and_its_edges_can_be_seen_in_both_appearances() {
        for (name, c) in both() {
            // Non-text parts need 3:1 against what they sit on; the knob sits on the off track.
            let r = contrast(c.faint, c.switch_off);
            assert!(r >= 3.0, "{name}: the knob on the off track is {r:.2}:1, needs 3:1");
            let r = contrast(c.on_amber, c.amber);
            assert!(r >= 3.0, "{name}: the knob on the on track is {r:.2}:1, needs 3:1");
        }
    }

    #[test]
    fn light_is_light_and_dark_is_dark() {
        assert!(luminance(LIGHT.bg) > 0.5 && luminance(LIGHT.text) < 0.1, "light: pale page, dark text");
        assert!(luminance(DARK.bg) < 0.05 && luminance(DARK.text) > 0.5, "dark: dark page, pale text");
        assert!(luminance(LIGHT.panel) > luminance(LIGHT.bg), "light cards sit above the page");
    }

    #[test]
    fn the_choice_switches_every_colour_and_back() {
        set_appearance(Appearance::Light);
        assert_eq!(appearance(), Appearance::Light);
        assert_eq!(col().bg, LIGHT.bg);
        set_appearance(Appearance::Dark);
        assert_eq!(appearance(), Appearance::Dark);
        assert_eq!(col().bg, DARK.bg);
        assert_eq!(Appearance::from_name(Appearance::Light.name()), Some(Appearance::Light));
        assert_eq!(Appearance::from_name("dark"), Some(Appearance::Dark));
        assert_eq!(Appearance::from_name("neon"), None);
    }
}
