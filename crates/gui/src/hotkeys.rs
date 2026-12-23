//! Keys the window itself understands (as opposed to shortcuts for the laptop, which are Hyprland's).
//!
//! Only keys that no text field took reach this, so typing in a field is never hijacked.

use iced::keyboard::{key::Named, Key, Modifiers};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hot {
    /// Ctrl+1 to Ctrl+6: the page at this position of the tab bar.
    Page(usize),
    /// Close whatever is open: a question, an editor, the checks list, then the toasts.
    Escape,
    /// `/`: jump to the filter box of the page, if it has one.
    Search,
}

pub fn hotkey(key: &Key, mods: Modifiers) -> Option<Hot> {
    let plain = !mods.control() && !mods.alt() && !mods.logo();
    match key {
        Key::Named(Named::Escape) if plain && !mods.shift() => Some(Hot::Escape),
        Key::Character(c) if mods.control() && !mods.alt() && !mods.logo() && !mods.shift() => {
            let n = c.chars().next().and_then(|c| c.to_digit(10))? as usize;
            (c.chars().count() == 1 && (1..=6).contains(&n)).then(|| Hot::Page(n - 1))
        }
        Key::Character(c) if plain && c.as_str() == "/" => Some(Hot::Search),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(s: &str) -> Key {
        Key::Character(s.into())
    }

    #[test]
    fn control_and_a_digit_picks_a_page() {
        for (d, i) in [("1", 0), ("2", 1), ("3", 2), ("4", 3), ("5", 4), ("6", 5)] {
            assert_eq!(hotkey(&ch(d), Modifiers::CTRL), Some(Hot::Page(i)));
        }
        assert_eq!(hotkey(&ch("7"), Modifiers::CTRL), None, "there are six pages");
        assert_eq!(hotkey(&ch("0"), Modifiers::CTRL), None);
        assert_eq!(hotkey(&ch("1"), Modifiers::empty()), None, "a bare digit is just a digit");
        assert_eq!(hotkey(&ch("1"), Modifiers::CTRL | Modifiers::ALT), None, "other combinations belong to Hyprland");
        assert_eq!(hotkey(&ch("1"), Modifiers::LOGO), None);
        assert_eq!(hotkey(&ch("12"), Modifiers::CTRL), None);
    }

    #[test]
    fn escape_and_slash_only_when_nothing_else_is_held() {
        assert_eq!(hotkey(&Key::Named(Named::Escape), Modifiers::empty()), Some(Hot::Escape));
        assert_eq!(hotkey(&Key::Named(Named::Escape), Modifiers::CTRL), None);
        assert_eq!(hotkey(&ch("/"), Modifiers::empty()), Some(Hot::Search));
        assert_eq!(hotkey(&ch("/"), Modifiers::CTRL), None);
        assert_eq!(hotkey(&ch("a"), Modifiers::empty()), None);
        assert_eq!(hotkey(&Key::Named(Named::F1), Modifiers::empty()), None);
        assert_eq!(hotkey(&Key::Unidentified, Modifiers::empty()), None);
    }
}
