//! The Shortcuts page: Hyprland keyboard shortcuts for this app's actions.
//!
//! Your own Hyprland config is never edited. The shortcuts live in `~/.config/ideapad-control`
//! (see `ideapad_control_core::keybinds`) and are loaded by one line you add yourself; changes are
//! applied to the running session straight away.

use super::{blocking, divider, panel, App, Message};
use crate::theme::{self, AMBER, FAINT, GREEN, MONO, MUTED, TEXT};
use iced::keyboard::{key::Named, Key, Modifiers};
use iced::widget::{button, column, container, row, text, text_input};
use iced::{clipboard, Alignment, Element, Length, Task};
use ideapad_control_core::control::SystemRunner;
use ideapad_control_core::keybinds::{self, Action, Bind, HyprBind};
use std::path::PathBuf;

/// Everything the page shows, read from disk and from Hyprland in one go.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub binds: Vec<Bind>,
    /// Hyprland's binds, or why they could not be read (not running, `hyprctl` missing).
    pub hypr: Result<Vec<HyprBind>, String>,
    /// The config file that already loads the generated shortcuts, if any.
    pub connected: Option<PathBuf>,
}

#[derive(Default)]
pub struct State {
    pub loaded: Option<Loaded>,
    /// The action being edited and the text typed for it.
    pub edit: Option<String>,
    pub input: String,
    /// Listening for the next key combination instead of typing it.
    pub recording: bool,
    pub filter: String,
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_absolute())
}

pub fn load() -> Loaded {
    let home = home();
    Loaded {
        binds: home.as_deref().map(keybinds::load).unwrap_or_default(),
        hypr: keybinds::read_hypr_binds(&SystemRunner),
        connected: home.as_deref().and_then(keybinds::connected_in),
    }
}

/// The window's own path and the command-line tool next to it, as the shortcuts should call them.
fn programs() -> (String, String) {
    let exe = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    let gui = exe.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "ideapad-control-gui".into());
    let cli = exe.as_ref().and_then(|p| p.parent().map(|d| d.join("ideapad-control"))).filter(|p| p.exists()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "ideapad-control".into());
    (cli, gui)
}

// ------------------------------------------------------------ key mapping

/// Hyprland's name for a key press, or `None` for a modifier on its own or a key it has no simple
/// name for here (type those instead).
pub fn key_name(key: &Key) -> Option<String> {
    match key {
        Key::Character(s) => {
            let mut chars = s.chars();
            let (c, rest) = (chars.next()?, chars.next());
            if rest.is_some() {
                return None;
            }
            match c {
                c if c.is_ascii_alphanumeric() => Some(c.to_ascii_uppercase().to_string()),
                ',' => Some("comma".into()),
                '.' => Some("period".into()),
                '-' => Some("minus".into()),
                '=' => Some("equal".into()),
                '/' => Some("slash".into()),
                ';' => Some("semicolon".into()),
                '`' => Some("grave".into()),
                _ => None,
            }
        }
        Key::Named(n) => named_key(*n),
        Key::Unidentified => None,
    }
}

fn named_key(n: Named) -> Option<String> {
    let d = format!("{n:?}");
    let name = match d.as_str() {
        "Enter" => "Return",
        "Escape" => "Escape",
        "Space" => "space",
        "Tab" => "Tab",
        "Backspace" => "BackSpace",
        "Delete" => "Delete",
        "Insert" => "Insert",
        "Home" => "Home",
        "End" => "End",
        "PageUp" => "Prior",
        "PageDown" => "Next",
        "PrintScreen" => "Print",
        "Pause" => "Pause",
        "ArrowLeft" => "Left",
        "ArrowRight" => "Right",
        "ArrowUp" => "Up",
        "ArrowDown" => "Down",
        f if f.len() <= 3 && f.starts_with('F') && f[1..].chars().all(|c| c.is_ascii_digit()) && f.len() > 1 => return Some(f.to_string()),
        _ => return None,
    };
    Some(name.to_string())
}

/// `SUPER + CTRL + F5` for what was pressed, or `None` while only modifiers are down.
pub fn combo(key: &Key, mods: Modifiers) -> Option<String> {
    let name = key_name(key)?;
    let mut parts: Vec<&str> = Vec::new();
    if mods.logo() {
        parts.push("SUPER");
    }
    if mods.control() {
        parts.push("CTRL");
    }
    if mods.alt() {
        parts.push("ALT");
    }
    if mods.shift() {
        parts.push("SHIFT");
    }
    parts.push(&name);
    Some(parts.join(" + "))
}

// --------------------------------------------------------------- checking

/// What is wrong with binding `action` to `input`, if anything: not a valid combination, taken by
/// another of this app's actions, or already used by something else in Hyprland.
pub fn problem(loaded: &Loaded, action: &str, input: &str) -> Option<String> {
    let canonical = match keybinds::parse_keys(input) {
        Ok(c) => c,
        Err(e) => return Some(e),
    };
    if let Err(e) = keybinds::with_bind(&loaded.binds, action, &canonical) {
        return Some(e);
    }
    if let Ok(hypr) = &loaded.hypr {
        if let Some(c) = keybinds::conflicts(&canonical, hypr).first() {
            return Some(format!("{canonical} is already used by: {}", describe(c)));
        }
    }
    None
}

fn describe(b: &HyprBind) -> String {
    b.summary()
}

// ----------------------------------------------------------------- updates

impl App {
    pub fn kb_load() -> Task<Message> {
        Task::perform(blocking(load), |l| Message::KbLoaded(Box::new(l)))
    }

    fn preset_names(&self) -> Vec<String> {
        self.presets.iter().map(|p| p.0.clone()).collect()
    }

    pub fn actions(&self) -> Vec<Action> {
        let binds = self.kb.loaded.as_ref().map(|l| l.binds.clone()).unwrap_or_default();
        keybinds::all_actions(&self.preset_names(), &binds)
    }

    /// Save a changed list, apply it to the running Hyprland, and say what happened.
    fn kb_commit(&mut self, change: impl FnOnce(&[Bind]) -> Result<Vec<Bind>, String> + Send + 'static, done: String) -> Task<Message> {
        let (Some(home), Some(loaded)) = (home(), self.kb.loaded.clone()) else {
            self.status = "Could not find your home directory".into();
            return Task::none();
        };
        let all = self.actions();
        self.busy = true;
        Task::perform(
            blocking(move || {
                let new = change(&loaded.binds)?;
                let (cli, gui) = programs();
                keybinds::save(&home, &new, &all, &cli, &gui).map_err(|e| format!("could not save: {e}"))?;
                Ok(match keybinds::apply_live(&SystemRunner, &loaded.binds, &new, &keybinds::lua_path(&home)) {
                    Ok(()) => done,
                    Err(e) => format!("{done}, but not applied to the running session yet ({e})"),
                })
            }),
            Message::KbSaved,
        )
    }

    pub fn kb_update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::KbLoaded(l) => {
                self.kb.loaded = Some(*l);
                Task::none()
            }
            Message::KbRefresh => Self::kb_load(),
            Message::KbEdit(action) => {
                let current = self.kb.loaded.as_ref().and_then(|l| l.binds.iter().find(|b| b.action == action)).map(|b| b.keys.clone()).unwrap_or_default();
                self.kb.edit = Some(action);
                self.kb.input = current;
                self.kb.recording = false;
                Task::none()
            }
            Message::KbCancel => {
                self.kb.edit = None;
                self.kb.recording = false;
                Task::none()
            }
            Message::KbInput(s) => {
                self.kb.input = s;
                Task::none()
            }
            Message::KbRecord => {
                self.kb.recording = !self.kb.recording;
                Task::none()
            }
            Message::KbKey(key, mods) => {
                if !self.kb.recording {
                    return Task::none();
                }
                if key == Key::Named(Named::Escape) && !mods.logo() && !mods.control() && !mods.alt() && !mods.shift() {
                    self.kb.recording = false;
                    return Task::none();
                }
                if let Some(c) = combo(&key, mods) {
                    self.kb.input = c;
                    self.kb.recording = false;
                }
                Task::none()
            }
            Message::KbFilter(s) => {
                self.kb.filter = s;
                Task::none()
            }
            Message::KbSave => {
                let (Some(action), Some(loaded)) = (self.kb.edit.clone(), self.kb.loaded.as_ref()) else { return Task::none() };
                if self.busy || problem(loaded, &action, &self.kb.input).is_some() {
                    return Task::none();
                }
                let keys = self.kb.input.clone();
                let done = format!("Saved {}", keybinds::parse_keys(&keys).unwrap_or_default());
                let a = action.clone();
                self.kb_commit(move |binds| keybinds::with_bind(binds, &a, &keys), done)
            }
            Message::KbClear(action) => {
                if self.busy {
                    return Task::none();
                }
                let a = action.clone();
                self.kb_commit(move |binds| Ok(keybinds::without_bind(binds, &a)), "Shortcut removed".into())
            }
            Message::KbSaved(result) => {
                self.busy = false;
                match result {
                    Ok(msg) => {
                        self.status = msg;
                        self.kb.edit = None;
                        self.kb.recording = false;
                    }
                    Err(e) => self.status = format!("Not saved: {e}"),
                }
                Self::kb_load()
            }
            Message::KbCopyLine => clipboard::write(keybinds::SETUP_LINE.to_string()),
            _ => Task::none(),
        }
    }

    // ------------------------------------------------------------------ view

    pub fn shortcuts_page(&self) -> Element<'_, Message> {
        let title = column![
            text("Shortcuts").size(30),
            text("Keyboard shortcuts for this app's actions, in Hyprland. They are kept in ~/.config/ideapad-control; your own Hyprland config is never edited.").size(13).color(MUTED),
        ]
        .spacing(4);
        let Some(loaded) = &self.kb.loaded else {
            return column![title, text("Reading your shortcuts…").size(13).color(FAINT)].spacing(18).into();
        };
        column![title, self.kb_setup_panel(loaded), self.kb_actions_panel(loaded), self.kb_all_panel(loaded)].spacing(16).into()
    }

    fn kb_setup_panel(&self, loaded: &Loaded) -> Element<'_, Message> {
        let state: Element<'_, Message> = match &loaded.connected {
            Some(f) => text(format!("✓ Loaded at login by {}", f.display())).size(13).color(GREEN).into(),
            None => column![
                text("Not loaded at login yet. Add this line to your Hyprland config once (for you that is usually ~/.config/caelestia/hypr-user.lua), so the shortcuts survive a restart:").size(13).color(AMBER),
                row![
                    container(text(keybinds::SETUP_LINE).size(12).font(MONO)).padding([8, 12]).style(theme::inset).width(Length::Fill),
                    button(text("Copy line").size(13)).padding([8, 14]).style(theme::chip_button(false)).on_press(Message::KbCopyLine),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(8)
            .into(),
        };
        let reach: Element<'_, Message> = match &loaded.hypr {
            Ok(_) => text("Hyprland answered, so changes apply to the running session immediately.").size(12).color(MUTED).into(),
            Err(e) => text(format!("Hyprland could not be reached ({e}). Shortcuts are saved and apply once it loads them.")).size(12).color(AMBER).into(),
        };
        panel(column![text("Setup").size(19), state, reach].spacing(10))
    }

    fn kb_actions_panel(&self, loaded: &Loaded) -> Element<'_, Message> {
        let mut rows = column![
            text("Your shortcuts").size(19),
            text("Pick an action and give it a key combination. Actions that change a setting ask for authorization the first time you press them (remembered for a few minutes).").size(12).color(MUTED),
        ]
        .spacing(10);
        for a in self.actions() {
            let keys = loaded.binds.iter().find(|b| b.action == a.id).map(|b| b.keys.clone());
            let editing = self.kb.edit.as_deref() == Some(a.id.as_str());
            rows = rows.push(divider());
            rows = rows.push(if editing { self.kb_editor(loaded, &a) } else { self.kb_row(&a, keys) });
        }
        panel(rows)
    }

    fn kb_row(&self, a: &Action, keys: Option<String>) -> Element<'_, Message> {
        let chip: Element<'_, Message> = match &keys {
            Some(k) => container(text(k.clone()).size(12).font(MONO)).padding([4, 9]).style(theme::chip).into(),
            None => text("not set").size(12).color(FAINT).into(),
        };
        let edit = button(text(if keys.is_some() { "Change" } else { "Set" }).size(13)).padding([6, 12]).style(theme::chip_button(false));
        let edit = if self.busy { edit } else { edit.on_press(Message::KbEdit(a.id.clone())) };
        let mut r = row![text(a.label.clone()).size(14).width(Length::Fill), chip, edit].spacing(10).align_y(Alignment::Center);
        if keys.is_some() {
            let clear = button(text("✕").size(13)).padding([6, 10]).style(theme::ghost);
            r = r.push(if self.busy { clear } else { clear.on_press(Message::KbClear(a.id.clone())) });
        }
        r.into()
    }

    fn kb_editor(&self, loaded: &Loaded, a: &Action) -> Element<'_, Message> {
        let problem = if self.kb.input.trim().is_empty() { None } else { problem(loaded, &a.id, &self.kb.input) };
        let ok = !self.kb.input.trim().is_empty() && problem.is_none() && !self.busy;
        let input = text_input("e.g. SUPER + F5", &self.kb.input).on_input(Message::KbInput).on_submit(Message::KbSave).padding([8, 12]).size(13).width(Length::Fill);
        let record = button(text(if self.kb.recording { "Press the keys… (Esc cancels)" } else { "Record" }).size(13)).padding([8, 14]).style(theme::chip_button(self.kb.recording)).on_press(Message::KbRecord);
        let save = button(text("Save").size(13)).padding([8, 14]).style(theme::chip_button(false));
        let save = if ok { save.on_press(Message::KbSave) } else { save };
        let cancel = button(text("Cancel").size(13)).padding([8, 12]).style(theme::ghost).on_press(Message::KbCancel);
        let mut c = column![
            text(a.label.clone()).size(14),
            row![input, record, save, cancel].spacing(8).align_y(Alignment::Center),
        ]
        .spacing(8);
        c = c.push(match problem {
            Some(p) => text(p).size(12).color(AMBER),
            None => text("Type it (SUPER + F5, CTRL + ALT + G) or press Record. Combinations Hyprland already uses cannot be recorded, because it takes the keys first; type those.").size(12).color(MUTED),
        });
        c.into()
    }

    fn kb_all_panel(&self, loaded: &Loaded) -> Element<'_, Message> {
        let mut body = column![
            row![
                column![text("All Hyprland shortcuts").size(19), text("Everything Hyprland has bound right now. Yours from this app are marked.").size(12).color(MUTED)].spacing(2).width(Length::Fill),
                text_input("Filter…", &self.kb.filter).on_input(Message::KbFilter).padding([8, 12]).size(13).width(Length::Fixed(220.0)),
                button(text("Refresh").size(13)).padding([8, 14]).style(theme::chip_button(false)).on_press(Message::KbRefresh),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .spacing(10);
        match &loaded.hypr {
            Err(_) => body = body.push(text("Hyprland is not reachable, so its shortcuts cannot be listed.").size(13).color(FAINT)),
            Ok(list) => {
                let f = self.kb.filter.trim().to_ascii_lowercase();
                let shown: Vec<&HyprBind> = list.iter().filter(|b| f.is_empty() || format!("{} {}", b.keys_text(), describe(b)).to_ascii_lowercase().contains(&f)).collect();
                body = body.push(text(format!("{} of {}", shown.len().min(MAX_ROWS), list.len())).size(12).color(MUTED));
                for b in shown.into_iter().take(MAX_ROWS) {
                    let color = if b.is_ours() { AMBER } else { TEXT };
                    body = body.push(row![text(b.keys_text()).size(12).font(MONO).color(color).width(Length::Fixed(230.0)), text(describe(b)).size(12).color(if b.is_ours() { AMBER } else { MUTED })].spacing(12));
                }
            }
        }
        panel(body)
    }
}

/// Hyprland setups can have hundreds of binds; the filter narrows them, this keeps the page light.
const MAX_ROWS: usize = 200;

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(s: &str) -> Key {
        Key::Character(s.into())
    }

    #[test]
    fn letters_digits_and_a_few_symbols_get_hyprlands_names() {
        assert_eq!(key_name(&ch("a")).as_deref(), Some("A"));
        assert_eq!(key_name(&ch("7")).as_deref(), Some("7"));
        assert_eq!(key_name(&ch(",")).as_deref(), Some("comma"));
        assert_eq!(key_name(&ch("`")).as_deref(), Some("grave"));
        assert_eq!(key_name(&ch("é")), None);
        assert_eq!(key_name(&ch("ab")), None);
        assert_eq!(key_name(&ch("")), None);
        assert_eq!(key_name(&Key::Unidentified), None);
    }

    #[test]
    fn named_keys_use_hyprlands_spelling() {
        for (n, want) in [
            (Named::F5, "F5"),
            (Named::F12, "F12"),
            (Named::Enter, "Return"),
            (Named::Space, "space"),
            (Named::Backspace, "BackSpace"),
            (Named::PageUp, "Prior"),
            (Named::PageDown, "Next"),
            (Named::ArrowLeft, "Left"),
            (Named::PrintScreen, "Print"),
        ] {
            assert_eq!(key_name(&Key::Named(n)).as_deref(), Some(want), "{n:?}");
        }
        for n in [Named::Control, Named::Shift, Named::Alt, Named::Super, Named::CapsLock] {
            assert_eq!(key_name(&Key::Named(n)), None, "{n:?} alone is not a shortcut");
        }
    }

    #[test]
    fn a_combination_is_written_in_the_canonical_order_and_parses_back() {
        let mods = Modifiers::SHIFT | Modifiers::LOGO | Modifiers::CTRL;
        let c = combo(&Key::Named(Named::F5), mods).unwrap();
        assert_eq!(c, "SUPER + CTRL + SHIFT + F5");
        assert_eq!(keybinds::parse_keys(&c).unwrap(), c);
        assert_eq!(combo(&Key::Named(Named::Shift), Modifiers::SHIFT), None, "only modifiers are down");
        assert_eq!(combo(&ch("g"), Modifiers::ALT).as_deref(), Some("ALT + G"));
    }

    fn loaded(binds: Vec<Bind>, hypr: Result<Vec<HyprBind>, String>) -> Loaded {
        Loaded { binds, hypr, connected: None }
    }

    fn bind(action: &str, keys: &str) -> Bind {
        Bind { action: action.into(), keys: keys.into() }
    }

    fn hypr(modmask: u32, key: &str, desc: &str) -> HyprBind {
        HyprBind { modmask, key: key.into(), description: desc.into(), dispatcher: "exec".into(), arg: "x".into(), submap: String::new() }
    }

    #[test]
    fn problems_are_explained_before_anything_is_saved() {
        let l = loaded(vec![bind("profile-cycle", "SUPER + F5")], Ok(vec![hypr(64, "F9", "Lock screen")]));
        assert_eq!(problem(&l, "cpu-boost-toggle", "SUPER + F6"), None);
        assert!(problem(&l, "cpu-boost-toggle", "F6").unwrap().contains("needs a modifier"));
        assert!(problem(&l, "cpu-boost-toggle", "SUPER + F5").unwrap().contains("already used for profile-cycle"));
        assert!(problem(&l, "cpu-boost-toggle", "super+f9").unwrap().contains("already used by: Lock screen"));
        assert_eq!(problem(&l, "profile-cycle", "SUPER + F5"), None, "keeping its own combination is fine");
        assert!(problem(&l, "cpu-boost-toggle", "").is_some());
    }

    #[test]
    fn with_hyprland_unreachable_only_this_apps_own_clashes_are_checked() {
        let l = loaded(vec![bind("profile-cycle", "SUPER + F5")], Err("not running".into()));
        assert_eq!(problem(&l, "cpu-boost-toggle", "SUPER + F9"), None);
        assert!(problem(&l, "cpu-boost-toggle", "SUPER + F5").is_some());
    }
}
