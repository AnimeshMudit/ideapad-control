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
pub const MUTED: Color = Color::from_rgb8(0x9c, 0x96, 0x8e);
pub const FAINT: Color = Color::from_rgb8(0x6f, 0x6a, 0x63);
pub const AMBER: Color = Color::from_rgb8(0xf5, 0xa3, 0x12);
pub const ON_AMBER: Color = Color::from_rgb8(0x1c, 0x14, 0x05);
pub const GREEN: Color = Color::from_rgb8(0x3d, 0xdc, 0x97);
pub const BLUE: Color = Color::from_rgb8(0x86, 0xc9, 0xf4);
pub const PEACH: Color = Color::from_rgb8(0xf7, 0xb2, 0x6b);
pub const RED: Color = Color::from_rgb8(0xf0, 0x6a, 0x5e);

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
pub fn segment(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let (bg, fg) = if selected {
            (Some(Background::Color(AMBER)), ON_AMBER)
        } else {
            match status {
                button::Status::Hovered | button::Status::Pressed => (Some(Background::Color(HOVER)), TEXT),
                button::Status::Disabled => (None, FAINT),
                button::Status::Active => (None, TEXT),
            }
        };
        button::Style { background: bg, text_color: fg, border: Border { radius: 7.0.into(), ..Default::default() }, ..Default::default() }
    }
}

/// Top navigation tab.
pub fn nav(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if selected { Some(Background::Color(HOVER)) } else if hovered { Some(Background::Color(Color { a: 0.5, ..HOVER })) } else { None };
        button::Style {
            background: bg,
            text_color: if selected { TEXT } else { MUTED },
            border: Border { color: if selected { INSET_BORDER } else { Color::TRANSPARENT }, width: 1.0, radius: 8.0.into() },
            ..Default::default()
        }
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
        border: Border { radius: 6.0.into(), ..Default::default() },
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
