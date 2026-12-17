//! Colours and widget styles: a warm near-black surface with amber accents.

use iced::theme::Palette;
use iced::widget::{button, container};
use iced::{Background, Border, Color, Font, Theme};

pub const BG: Color = Color::from_rgb8(0x11, 0x10, 0x0f);
pub const PANEL: Color = Color::from_rgb8(0x1b, 0x19, 0x17);
pub const PANEL_BORDER: Color = Color::from_rgb8(0x2c, 0x29, 0x26);
pub const INSET: Color = Color::from_rgb8(0x14, 0x13, 0x12);
pub const INSET_BORDER: Color = Color::from_rgb8(0x2a, 0x27, 0x24);
pub const HOVER: Color = Color::from_rgb8(0x26, 0x23, 0x20);
pub const TEXT: Color = Color::from_rgb8(0xed, 0xe9, 0xe4);
/// Secondary text: 7.6:1 on a card (the accessibility guideline asks for 4.5:1).
pub const MUTED: Color = Color::from_rgb8(0xb0, 0xaa, 0xa1);
/// Tertiary text ("not set", hints): 5.0:1 or better on every surface, still clearly below MUTED.
pub const FAINT: Color = Color::from_rgb8(0x92, 0x8c, 0x84);
pub const AMBER: Color = Color::from_rgb8(0xf5, 0xa3, 0x12);
pub const ON_AMBER: Color = Color::from_rgb8(0x1c, 0x14, 0x05);
pub const GREEN: Color = Color::from_rgb8(0x3d, 0xdc, 0x97);
pub const BLUE: Color = Color::from_rgb8(0x86, 0xc9, 0xf4);
pub const PEACH: Color = Color::from_rgb8(0xf7, 0xb2, 0x6b);
pub const RED: Color = Color::from_rgb8(0xf0, 0x6a, 0x5e);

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
    Theme::custom(
        "IdeaPad Control".to_string(),
        Palette { background: BG, text: TEXT, primary: AMBER, success: GREEN, warning: PEACH, danger: RED },
    )
}

fn border(color: Color, radius: f32) -> Border {
    Border { color, width: 1.0, radius: radius.into() }
}

pub fn panel(_: &Theme) -> container::Style {
    container::Style { background: Some(Background::Color(PANEL)), border: border(PANEL_BORDER, 14.0), ..Default::default() }
}

pub fn inset(_: &Theme) -> container::Style {
    container::Style { background: Some(Background::Color(INSET)), border: border(INSET_BORDER, 9.0), ..Default::default() }
}

/// The round "?" next to a label that explains it when hovered.
pub fn help_mark(_: &Theme) -> container::Style {
    container::Style { background: Some(Background::Color(INSET)), border: border(INSET_BORDER, 99.0), ..Default::default() }
}

/// The card that appears when a "?" is hovered.
pub fn tip(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(PANEL)),
        border: border(Color::from_rgb8(0x5a, 0x3d, 0x12), 10.0),
        shadow: iced::Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.55), offset: iced::Vector::new(0.0, 4.0), blur_radius: 14.0 },
        ..Default::default()
    }
}

/// The banner under the top bar that says something needs attention.
pub fn banner(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color::from_rgb8(0x2a, 0x1d, 0x0c))),
        border: Border { color: Color::from_rgb8(0x5a, 0x3d, 0x12), width: 1.0, radius: 0.0.into() },
        ..Default::default()
    }
}

/// A toast: a raised card outlined in the colour of what it says (amber waiting, green done, red failed).
pub fn toast(accent: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(PANEL)),
        border: border(accent, 10.0),
        shadow: iced::Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.55), offset: iced::Vector::new(0.0, 4.0), blur_radius: 14.0 },
        ..Default::default()
    }
}

/// Small rounded label, e.g. the product name chip.
pub fn chip(_: &Theme) -> container::Style {
    container::Style { background: Some(Background::Color(INSET)), border: border(INSET_BORDER, 6.0), ..Default::default() }
}

pub fn pill_ok(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color::from_rgb8(0x12, 0x25, 0x1c))),
        border: border(Color::from_rgb8(0x1e, 0x4a, 0x35), 99.0),
        ..Default::default()
    }
}

pub fn pill_warn(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color::from_rgb8(0x2a, 0x1d, 0x0c))),
        border: border(Color::from_rgb8(0x5a, 0x3d, 0x12), 99.0),
        ..Default::default()
    }
}

pub fn line(_: &Theme) -> container::Style {
    container::Style { background: Some(Background::Color(PANEL_BORDER)), ..Default::default() }
}

/// Tile inside a panel (the small value boxes).
pub fn tile(_: &Theme) -> container::Style {
    container::Style { background: Some(Background::Color(Color::from_rgb8(0x1f, 0x1d, 0x1a))), border: border(Color::TRANSPARENT, 8.0), ..Default::default() }
}

/// Segmented-control option: amber when selected, quiet otherwise.
/// Linear blend of two colours (alpha included); `t` is clamped to 0..=1.
pub fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t, a: a.a + (b.a - a.a) * t }
}

/// A segmented-control option. `t` is how selected it is, 0..=1, so the amber highlight can fade.
pub fn segment_glow(t: f32) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let clear = Color { a: 0.0, ..AMBER };
        let (idle_bg, idle_fg) = match status {
            button::Status::Hovered | button::Status::Pressed => (HOVER, TEXT),
            button::Status::Disabled => (clear, FAINT),
            button::Status::Active => (clear, TEXT),
        };
        button::Style {
            background: Some(Background::Color(mix(idle_bg, AMBER, t))),
            text_color: mix(idle_fg, ON_AMBER, t),
            border: Border { radius: 7.0.into(), ..Default::default() },
            ..Default::default()
        }
    }
}

/// A top-bar tab. `t` is how selected it is, 0..=1.
pub fn nav_glow(t: f32) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let idle_bg = if hovered { Color { a: 0.5, ..HOVER } } else { Color { a: 0.0, ..HOVER } };
        button::Style {
            background: Some(Background::Color(mix(idle_bg, HOVER, t))),
            text_color: mix(MUTED, TEXT, t),
            border: Border { color: mix(Color { a: 0.0, ..INSET_BORDER }, INSET_BORDER, t), width: 1.0, radius: 8.0.into() },
            ..Default::default()
        }
    }
}

const SWITCH_OFF: Color = Color::from_rgb8(0x2f, 0x2c, 0x29);

/// Track of the sliding switch; `t` is 0 (off) to 1 (on).
pub fn switch_track(t: f32, enabled: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        let c = mix(SWITCH_OFF, AMBER, t);
        let c = if enabled { c } else { Color { a: c.a * 0.5, ..c } };
        container::Style { background: Some(Background::Color(c)), border: Border { radius: 12.0.into(), ..Default::default() }, ..Default::default() }
    }
}

/// Knob of the sliding switch.
pub fn switch_knob(t: f32, enabled: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        let c = mix(FAINT, ON_AMBER, t);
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
        background: (alpha > 0.003).then(|| Background::Color(Color { a: alpha.clamp(0.0, 1.0), ..BG })),
        ..Default::default()
    }
}

/// A clickable card (presets, pinned readings): panel look with an amber edge on hover.
pub fn card_button(_: &Theme, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let disabled = matches!(status, button::Status::Disabled);
    button::Style {
        background: Some(Background::Color(if hovered { HOVER } else { Color::from_rgb8(0x1f, 0x1d, 0x1a) })),
        text_color: if disabled { FAINT } else { TEXT },
        border: Border { color: if hovered { AMBER } else { PANEL_BORDER }, width: 1.0, radius: 10.0.into() },
        ..Default::default()
    }
}

/// Plain row/link button with no chrome until hovered.
pub fn ghost(_: &Theme, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: hovered.then_some(Background::Color(HOVER)),
        text_color: TEXT,
        // A faint outline so it still reads as a button when it is not hovered.
        border: Border { color: if hovered { PANEL_BORDER } else { INSET_BORDER }, width: 1.0, radius: 6.0.into() },
        ..Default::default()
    }
}

/// Filter chips on the Sensors page.
pub fn chip_button(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: if selected { Some(Background::Color(AMBER)) } else { hovered.then_some(Background::Color(HOVER)) },
            text_color: if selected { ON_AMBER } else { TEXT },
            border: Border { color: if selected { AMBER } else { PANEL_BORDER }, width: 1.0, radius: 99.0.into() },
            ..Default::default()
        }
    }
}

/// A filled bar in a small bar chart.
pub fn bar_fill(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(GREEN)),
        border: Border { radius: 3.0.into(), ..Border::default() },
        ..container::Style::default()
    }
}
