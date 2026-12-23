//! What the window remembers between runs: the page you were on and the readings you pinned.
//!
//! A few lines of text in `~/.config/ideapad-control/gui`. Best effort: if it cannot be read or
//! written the window just starts as it used to.

use std::path::{Path, PathBuf};

/// Names used on disk (and by the `--page` option).
pub const PAGE_NAMES: [&str; 6] = ["overview", "controls", "performance", "insights", "shortcuts", "settings"];

/// Which part of the Insights page was showing.
pub const VIEW_NAMES: [&str; 2] = ["charts", "readings"];

/// A page name as an older version (or `--page`) spelled it, as the page and Insights view it means.
pub fn canonical(name: &str) -> Option<(&'static str, Option<&'static str>)> {
    match name {
        "overview" => Some(("overview", None)),
        "controls" => Some(("controls", None)),
        "performance" => Some(("performance", None)),
        "insights" => Some(("insights", None)),
        "shortcuts" => Some(("shortcuts", None)),
        "settings" => Some(("settings", None)),
        // Pages that were merged into others.
        "metrics" => Some(("insights", Some("charts"))),
        "sensors" => Some(("insights", Some("readings"))),
        "laptop" => Some(("settings", None)),
        _ => None,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Saved {
    pub page: Option<String>,
    pub view: Option<String>,
    /// The first-run tips were dismissed.
    pub tips_done: bool,
    /// Pages and buttons change instantly instead of fading.
    pub motion_reduced: bool,
    /// Dark (the default) or light colours.
    pub appearance: crate::theme::Appearance,
    /// `None`: nothing was ever saved, so the defaults apply. `Some(empty)`: you cleared them.
    pub pins: Option<Vec<String>>,
}

pub fn path(home: &Path) -> PathBuf {
    home.join(".config/ideapad-control/gui")
}

pub fn default_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_absolute()).map(|h| path(&h))
}

pub fn parse(text: &str) -> Saved {
    let mut s = Saved::default();
    let mut pins: Vec<String> = Vec::new();
    let mut pins_saved = false;
    for line in text.lines() {
        match line.split_once('=') {
            Some(("page", v)) => {
                if let Some((page, view)) = canonical(v) {
                    s.page = Some(page.to_string());
                    if let Some(view) = view {
                        s.view.get_or_insert_with(|| view.to_string());
                    }
                }
            }
            Some(("view", v)) if VIEW_NAMES.contains(&v) => s.view = Some(v.to_string()),
            Some(("pins", "saved")) => pins_saved = true,
            Some(("tips", "done")) => s.tips_done = true,
            Some(("motion", "reduced")) => s.motion_reduced = true,
            Some(("theme", v)) => s.appearance = crate::theme::Appearance::from_name(v).unwrap_or_default(),
            Some(("pin", v)) if !v.is_empty() && !v.chars().any(char::is_control) && v.chars().count() <= 120 && !pins.iter().any(|p| p == v) && pins.len() < 100 => pins.push(v.to_string()),
            _ => {}
        }
    }
    if pins_saved {
        s.pins = Some(pins);
    }
    s
}

pub fn render(s: &Saved) -> String {
    let mut out = format!("page={}\nview={}\npins=saved\n", s.page.as_deref().unwrap_or("overview"), s.view.as_deref().unwrap_or("charts"));
    if s.tips_done {
        out.push_str("tips=done\n");
    }
    if s.motion_reduced {
        out.push_str("motion=reduced\n");
    }
    if s.appearance != crate::theme::Appearance::Dark {
        out.push_str(&format!("theme={}\n", s.appearance.name()));
    }
    for p in s.pins.iter().flatten().filter(|p| !p.chars().any(char::is_control)) {
        out.push_str(&format!("pin={p}\n"));
    }
    out
}

pub fn load(path: &Path) -> Saved {
    std::fs::read_to_string(path).map(|t| parse(&t)).unwrap_or_default()
}

pub fn save(path: &Path, saved: &Saved) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, render(saved))?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ideapad-ui-state-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn what_is_saved_is_what_comes_back() {
        let pins = vec!["BAT0 charge".to_string(), "cpu0 frequency".to_string()];
        let saved = Saved { page: Some("insights".into()), view: Some("readings".into()), tips_done: true, motion_reduced: true, appearance: crate::theme::Appearance::Light, pins: Some(pins) };
        assert_eq!(parse(&render(&saved)), saved);
        let plain = Saved { page: Some("controls".into()), view: Some("charts".into()), pins: Some(vec![]), ..Default::default() };
        let back = parse(&render(&plain));
        assert!(!back.tips_done && !back.motion_reduced, "tips stay on and motion stays full until chosen otherwise");
        assert_eq!(back.appearance, crate::theme::Appearance::Dark, "dark until chosen otherwise");
        assert_eq!(parse("theme=sepia\n").appearance, crate::theme::Appearance::Dark, "an unknown theme is ignored");
    }

    #[test]
    fn clearing_every_pin_is_remembered_and_is_not_the_same_as_never_saving() {
        assert_eq!(parse(&render(&Saved { page: Some("controls".into()), view: None, pins: Some(vec![]), ..Default::default() })).pins, Some(vec![]));
        assert_eq!(parse("page=controls\n").pins, None, "nothing about pins saved: use the defaults");
        assert_eq!(parse("").page, None);
    }

    #[test]
    fn pages_that_were_merged_are_still_understood() {
        let s = parse("page=sensors\n");
        assert_eq!((s.page.as_deref(), s.view.as_deref()), (Some("insights"), Some("readings")));
        let s = parse("page=metrics\n");
        assert_eq!((s.page.as_deref(), s.view.as_deref()), (Some("insights"), Some("charts")));
        assert_eq!(parse("page=laptop\n").page.as_deref(), Some("settings"));
        // An explicit view line beats the one implied by an old page name.
        assert_eq!(parse("page=sensors\nview=charts\n").view.as_deref(), Some("charts"));
        assert_eq!(parse("page=insights\nview=sideways\n").view, None, "an unknown view is ignored");
        assert_eq!(canonical("nowhere"), None);
    }

    #[test]
    fn a_hand_edited_file_cannot_do_harm() {
        let s = parse("page=../../etc\npage=nowhere\npins=saved\npin=\npin=ok\npin=ok\npin=a\u{7}b\nnonsense\npin==odd\n");
        assert_eq!(s.page, None, "only the known page names are accepted");
        assert_eq!(s.pins, Some(vec!["ok".to_string(), "=odd".to_string()]), "duplicates, empties and control characters are dropped");
        let many: String = (0..300).map(|i| format!("pin=p{i}\n")).collect();
        assert_eq!(parse(&format!("pins=saved\n{many}")).pins.unwrap().len(), 100);
        assert_eq!(parse(&format!("pins=saved\npin={}\n", "x".repeat(121))).pins, Some(vec![]));
    }

    #[test]
    fn saving_creates_the_folder_and_replaces_atomically() {
        let d = scratch("save");
        let p = path(&d);
        save(&p, &Saved { page: Some("controls".into()), view: Some("charts".into()), pins: Some(vec!["a".to_string()]), ..Default::default() }).unwrap();
        let second = Saved { page: Some("insights".into()), view: Some("readings".into()), tips_done: true, motion_reduced: false, appearance: crate::theme::Appearance::Light, pins: Some(vec![]) };
        save(&p, &second).unwrap();
        assert_eq!(load(&p), second);
        assert!(!p.with_extension("tmp").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_missing_or_unreadable_file_is_just_nothing_saved() {
        let d = scratch("missing");
        assert_eq!(load(&path(&d)), Saved::default());
    }
}
