//! What the window remembers between runs: the page you were on and the readings you pinned.
//!
//! A few lines of text in `~/.config/ideapad-control/gui`. Best effort: if it cannot be read or
//! written the window just starts as it used to.

use std::path::{Path, PathBuf};

/// Names used on disk (and by the `--page` option).
pub const PAGE_NAMES: [&str; 5] = ["controls", "metrics", "sensors", "shortcuts", "laptop"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Saved {
    pub page: Option<String>,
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
            Some(("page", v)) if PAGE_NAMES.contains(&v) => s.page = Some(v.to_string()),
            Some(("pins", "saved")) => pins_saved = true,
            Some(("pin", v)) if !v.is_empty() && !v.chars().any(char::is_control) && v.chars().count() <= 120 && !pins.iter().any(|p| p == v) && pins.len() < 100 => pins.push(v.to_string()),
            _ => {}
        }
    }
    if pins_saved {
        s.pins = Some(pins);
    }
    s
}

pub fn render(page: &str, pins: &[String]) -> String {
    let mut out = format!("page={page}\npins=saved\n");
    for p in pins.iter().filter(|p| !p.chars().any(char::is_control)) {
        out.push_str(&format!("pin={p}\n"));
    }
    out
}

pub fn load(path: &Path) -> Saved {
    std::fs::read_to_string(path).map(|t| parse(&t)).unwrap_or_default()
}

pub fn save(path: &Path, page: &str, pins: &[String]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, render(page, pins))?;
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
        let s = parse(&render("shortcuts", &pins));
        assert_eq!(s, Saved { page: Some("shortcuts".into()), pins: Some(pins) });
    }

    #[test]
    fn clearing_every_pin_is_remembered_and_is_not_the_same_as_never_saving() {
        assert_eq!(parse(&render("controls", &[])).pins, Some(vec![]));
        assert_eq!(parse("page=controls\n").pins, None, "nothing about pins saved: use the defaults");
        assert_eq!(parse("").page, None);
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
        save(&p, "metrics", &["a".to_string()]).unwrap();
        save(&p, "sensors", &[]).unwrap();
        assert_eq!(load(&p), Saved { page: Some("sensors".into()), pins: Some(vec![]) });
        assert!(!p.with_extension("tmp").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_missing_or_unreadable_file_is_just_nothing_saved() {
        let d = scratch("missing");
        assert_eq!(load(&path(&d)), Saved::default());
    }
}
