//! Your own presets, kept in `<state dir>/presets` next to the saved settings.
//!
//! One preset per line: `name<TAB>id=value,id=value`. A name cannot hold a tab or any other
//! control character, and ids and values never contain `,` or `=`, so the format needs no
//! escaping. Anything that does not validate on load (a hand-edited file, a control that was
//! renamed in a newer version) is dropped rather than trusted.

use ideapad_control_core::presets::{builtins, clean_name, clean_steps, Preset};
use std::fs;
use std::io;
use std::path::PathBuf;

/// Most presets of your own; the list is shown on one screen.
pub const MAX_CUSTOM: usize = 20;

pub struct Store {
    path: Option<PathBuf>,
    custom: Vec<Preset>,
}

fn line(p: &Preset) -> String {
    let steps: Vec<String> = p.steps.iter().map(|(i, v)| format!("{i}={v}")).collect();
    format!("{}\t{}\n", p.name, steps.join(","))
}

fn parse(line: &str) -> Option<Preset> {
    let (name, rest) = line.split_once('\t')?;
    let steps: Vec<(String, String)> = rest.trim().split(',').filter_map(|s| s.split_once('=')).map(|(a, b)| (a.to_string(), b.to_string())).collect();
    Some(Preset { name: clean_name(name).ok()?, steps: clean_steps(&steps).ok()?, builtin: false })
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

impl Store {
    pub fn load(path: Option<PathBuf>) -> Self {
        let mut custom: Vec<Preset> = Vec::new();
        if let Some(text) = path.as_ref().and_then(|p| fs::read_to_string(p).ok()) {
            for p in text.lines().filter_map(parse) {
                let taken = builtins().iter().any(|b| same_name(&b.name, &p.name)) || custom.iter().any(|c| same_name(&c.name, &p.name));
                if !taken && custom.len() < MAX_CUSTOM {
                    custom.push(p);
                }
            }
        }
        Store { path, custom }
    }

    /// The built-in presets, then yours.
    pub fn all(&self) -> Vec<Preset> {
        builtins().into_iter().chain(self.custom.iter().cloned()).collect()
    }

    pub fn find(&self, name: &str) -> Option<Preset> {
        let name = name.trim();
        self.all().into_iter().find(|p| same_name(&p.name, name))
    }

    /// Add a preset, or replace yours of the same name (ignoring case). Returns what was stored.
    /// Nothing changes, in memory or on disk, if it cannot be written.
    pub fn save(&mut self, name: &str, steps: &[(String, String)]) -> Result<Preset, String> {
        let name = clean_name(name)?;
        let steps = clean_steps(steps)?;
        if builtins().iter().any(|b| same_name(&b.name, &name)) {
            return Err(format!("'{name}' is a built-in preset and cannot be replaced; pick another name"));
        }
        let preset = Preset { name, steps, builtin: false };
        let before = self.custom.clone();
        match self.custom.iter().position(|c| same_name(&c.name, &preset.name)) {
            Some(i) => self.custom[i] = preset.clone(),
            None if self.custom.len() >= MAX_CUSTOM => return Err(format!("you already have {MAX_CUSTOM} presets; delete one first")),
            None => self.custom.push(preset.clone()),
        }
        if let Err(e) = self.write() {
            self.custom = before;
            return Err(format!("could not save the preset: {e}"));
        }
        Ok(preset)
    }

    pub fn delete(&mut self, name: &str) -> Result<(), String> {
        let name = name.trim();
        if builtins().iter().any(|b| same_name(&b.name, name)) {
            return Err(format!("'{name}' is a built-in preset and cannot be deleted"));
        }
        let before = self.custom.clone();
        let Some(i) = self.custom.iter().position(|c| same_name(&c.name, name)) else {
            return Err(format!("no preset named '{name}'"));
        };
        self.custom.remove(i);
        if let Err(e) = self.write() {
            self.custom = before;
            return Err(format!("could not delete the preset: {e}"));
        }
        Ok(())
    }

    fn write(&self) -> io::Result<()> {
        let Some(p) = &self.path else { return Ok(()) };
        let body: String = self.custom.iter().map(line).collect();
        if let Some(dir) = p.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = p.with_extension("tmp");
        fs::write(&tmp, body)?;
        fs::rename(tmp, p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ideapad-presets-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_new_store_lists_only_the_builtins() {
        let s = Store::load(None);
        assert_eq!(s.all().len(), 3);
        assert!(s.all().iter().all(|p| p.builtin));
    }

    #[test]
    fn saving_adds_then_replaces_by_name_ignoring_case() {
        let mut s = Store::load(None);
        s.save("  Gaming ", &steps(&[("profile", "performance")])).unwrap();
        assert_eq!(s.find("gaming").unwrap().name, "Gaming");
        s.save("GAMING", &steps(&[("profile", "balanced"), ("cpu-boost", "on")])).unwrap();
        let all = s.all();
        assert_eq!(all.len(), 4, "replaced, not duplicated");
        assert_eq!(all[3].name, "GAMING");
        assert_eq!(all[3].steps, steps(&[("profile", "balanced"), ("cpu-boost", "on")]));
        assert!(!all[3].builtin);
    }

    #[test]
    fn builtin_names_are_protected_from_saving_and_deleting() {
        let mut s = Store::load(None);
        assert!(s.save("docked AT desk", &steps(&[("profile", "balanced")])).unwrap_err().contains("built-in"));
        assert!(s.delete("Docked at desk").unwrap_err().contains("built-in"));
        assert_eq!(s.all().len(), 3);
    }

    #[test]
    fn bad_names_and_steps_are_refused_and_change_nothing() {
        let mut s = Store::load(None);
        assert!(s.save("", &steps(&[("profile", "balanced")])).is_err());
        assert!(s.save("x", &steps(&[("profile", "turbo")])).is_err());
        assert!(s.save("x", &[]).is_err());
        assert!(s.save("a\tb", &steps(&[("profile", "balanced")])).is_err());
        assert_eq!(s.all().len(), 3);
    }

    #[test]
    fn deleting_removes_yours_and_unknown_names_are_an_error() {
        let mut s = Store::load(None);
        s.save("Mine", &steps(&[("fn-lock", "on")])).unwrap();
        s.delete(" mine ").unwrap();
        assert!(s.find("Mine").is_none());
        assert!(s.delete("Mine").unwrap_err().contains("no preset named"));
    }

    #[test]
    fn there_is_a_limit_on_how_many_you_can_keep_but_replacing_is_always_allowed() {
        let mut s = Store::load(None);
        for i in 0..MAX_CUSTOM {
            s.save(&format!("p{i}"), &steps(&[("fn-lock", "on")])).unwrap();
        }
        assert!(s.save("one too many", &steps(&[("fn-lock", "on")])).unwrap_err().contains("delete one first"));
        s.save("p3", &steps(&[("fn-lock", "off")])).unwrap();
        assert_eq!(s.all().len(), 3 + MAX_CUSTOM);
    }

    #[test]
    fn presets_survive_a_restart() {
        let d = dir("persist");
        let path = d.join("presets");
        {
            let mut s = Store::load(Some(path.clone()));
            s.save("Gaming", &steps(&[("profile", "performance"), ("cpu-boost", "on"), ("kbd-backlight", "off")])).unwrap();
            s.save("Café ☕", &steps(&[("fn-lock", "on")])).unwrap();
            s.delete("Café ☕").unwrap();
        }
        let s = Store::load(Some(path));
        let mine: Vec<_> = s.all().into_iter().filter(|p| !p.builtin).collect();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].name, "Gaming");
        assert_eq!(mine[0].steps, steps(&[("profile", "performance"), ("cpu-boost", "on"), ("kbd-backlight", "off")]));
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_damaged_or_hand_edited_file_loses_only_the_bad_lines() {
        let d = dir("damaged");
        let path = d.join("presets");
        fs::write(
            &path,
            "garbage with no tab\nGood\tprofile=balanced,cpu-boost=on\nBad value\tprofile=turbo\nBad id\tfan=max\nEmpty\t\nDocked at desk\tprofile=balanced\ngood\tfn-lock=on\n\tprofile=balanced\nSecond\tfn-lock=off\n",
        )
        .unwrap();
        let s = Store::load(Some(path));
        let names: Vec<_> = s.all().into_iter().filter(|p| !p.builtin).map(|p| p.name).collect();
        assert_eq!(names, ["Good", "Second"], "bad lines, a built-in's name and a repeated name are dropped");
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_failed_write_leaves_the_list_unchanged() {
        let d = dir("readonly");
        // A file where the directory should be: creating the parent fails.
        fs::write(d.join("blocker"), "x").unwrap();
        let mut s = Store::load(Some(d.join("blocker").join("presets")));
        assert!(s.save("Gaming", &steps(&[("profile", "performance")])).unwrap_err().contains("could not save"));
        assert!(s.find("Gaming").is_none(), "not kept in memory if it could not be stored");
        let _ = fs::remove_dir_all(d);
    }
}
