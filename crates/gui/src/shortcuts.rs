//! The Shortcuts page: Hyprland keyboard shortcuts for this app's actions.
//!
//! Your own Hyprland config is never edited. The shortcuts live in `~/.config/ideapad-control`
//! (see `ideapad_control_core::keybinds`) and are loaded by one line you add yourself; changes are
//! applied to the running session straight away.

use super::{blocking, divider, panel, App, Message};
use crate::pill::{segmented, Seg};
use crate::theme::{self, MONO, col};
use iced::keyboard::{key::Named, Key, Modifiers};
use iced::widget::{button, column, container, row, text, text_input, Id};
use iced::{clipboard, Alignment, Element, Length, Task};
use ideapad_control_core::control::SystemRunner;
use ideapad_control_core::keybinds::{self, Action, Config, Custom, Explained, HyprBind};
use std::path::PathBuf;

/// Everything the page shows, read from disk and from Hyprland in one go.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub config: Config,
    /// Hyprland's binds, or why they could not be read (not running, `hyprctl` missing).
    pub hypr: Result<Vec<HyprBind>, String>,
    /// What each of those binds does (same order): plain words, and the technical form.
    pub explained: Vec<Explained>,
    /// The config file that already loads the generated shortcuts, if any.
    pub connected: Option<PathBuf>,
}

/// What the editor is editing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Give a catalogue action its keys.
    Action(String),
    /// A custom bind: new (`None`) or the one currently on these keys.
    Custom(Option<String>),
}

#[derive(Debug, Clone)]
pub struct Editor {
    pub target: Target,
    pub keys: String,
    pub label: String,
    pub command: String,
    /// What this takes over, when it is replacing one of your own Hyprland binds. The keys are then
    /// fixed: it is that bind's key.
    pub replaces: String,
}

/// The two halves of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KbView {
    /// This app's actions and your own shortcuts: the ones you set.
    #[default]
    Mine,
    /// Every shortcut Hyprland has, explained.
    All,
}

#[derive(Default)]
pub struct State {
    pub view: KbView,
    pub loaded: Option<Loaded>,
    pub edit: Option<Editor>,
    /// When the editor was opened from a row of the "All shortcuts" list: which row, so the editor
    /// opens right there instead of in a panel of the other tab.
    pub at: Option<usize>,
    /// Listening for the next key combination instead of typing it.
    pub recording: bool,
    pub filter: String,
    /// Developer screenshots (`--demo shortcuts-*`): open an editor once the real shortcuts have loaded.
    pub demo: Option<String>,
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_absolute())
}

pub fn load() -> Loaded {
    let home = home();
    let hypr = keybinds::read_hypr_binds(&SystemRunner);
    let explained = match &hypr {
        Ok(list) => keybinds::explain_all(&SystemRunner, list, &keybinds::read_lua_source),
        Err(_) => Vec::new(),
    };
    Loaded {
        config: home.as_deref().map(keybinds::load).unwrap_or_default(),
        hypr,
        explained,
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

/// Does `haystack` contain what was typed in the search box (ignoring case and surrounding spaces)?
/// An empty search matches everything.
pub fn matches(haystack: &str, search: &str) -> bool {
    let s = search.trim();
    s.is_empty() || haystack.to_ascii_lowercase().contains(&s.to_ascii_lowercase())
}

// --------------------------------------------------------------- checking

/// What Hyprland says the bind at this position of its list does (falls back to its plain summary).
fn explain_at(loaded: &Loaded, index: usize, b: &HyprBind) -> Explained {
    loaded.explained.get(index).cloned().unwrap_or_else(|| {
        let s = b.summary();
        Explained { plain: s.clone(), technical: s }
    })
}

/// What is already on this combination in Hyprland (not counting this app's own binds), in words.
fn used_by(loaded: &Loaded, canonical: &str) -> Option<String> {
    let hypr = loaded.hypr.as_ref().ok()?;
    let hit = keybinds::conflicts(canonical, hypr).into_iter().next()?;
    let index = hypr.iter().position(|b| std::ptr::eq(b, hit))?;
    Some(explain_at(loaded, index, hit).plain)
}

/// What is wrong with binding `action` to `input`, if anything: not a valid combination, taken by
/// another shortcut of this app, or already used by something else in Hyprland.
pub fn problem(loaded: &Loaded, action: &str, input: &str) -> Option<String> {
    let canonical = match keybinds::parse_keys(input) {
        Ok(c) => c,
        Err(e) => return Some(e),
    };
    if let Err(e) = loaded.config.with_action(action, &canonical) {
        return Some(e);
    }
    used_by(loaded, &canonical).map(|w| format!("{canonical} is already used by: {w}. Use Change on its row in the list below to replace it."))
}

/// The same for the custom-shortcut editor.
pub fn custom_problem(loaded: &Loaded, editor: &Editor) -> Option<String> {
    let Target::Custom(editing) = &editor.target else { return None };
    let canonical = match keybinds::parse_keys(&editor.keys) {
        Ok(c) => c,
        Err(e) => return Some(e),
    };
    if editor.command.trim().is_empty() {
        return Some("Type the command to run".into());
    }
    let custom = match Custom::new(&canonical, &editor.label, &editor.command, &editor.replaces) {
        Ok(c) => c,
        Err(e) => return Some(e),
    };
    if let Err(e) = loaded.config.with_custom(custom, editing.as_deref()) {
        return Some(e);
    }
    if editor.replaces.is_empty() {
        if let Some(w) = used_by(loaded, &canonical) {
            return Some(format!("{canonical} is already used by: {w}. Use Change on its row in the list below to replace it."));
        }
    }
    None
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
        let binds = self.kb.loaded.as_ref().map(|l| l.config.binds.clone()).unwrap_or_default();
        keybinds::all_actions(&self.preset_names(), &binds)
    }

    /// Save a changed configuration, apply it to the running Hyprland, and say what happened.
    fn kb_commit(&mut self, change: impl FnOnce(&Config) -> Result<Config, String> + Send + 'static, done: String) -> Task<Message> {
        let (Some(home), Some(loaded)) = (home(), self.kb.loaded.clone()) else {
            self.status = "Could not find your home directory".into();
            return Task::none();
        };
        let all = self.actions();
        self.busy = true;
        Task::perform(
            blocking(move || {
                let new = change(&loaded.config)?;
                let (cli, gui) = programs();
                keybinds::save(&home, &new, &all, &cli, &gui).map_err(|e| format!("could not save: {e}"))?;
                Ok(match keybinds::apply_live(&SystemRunner, &loaded.config, &new, &keybinds::lua_path(&home)) {
                    Ok(()) => done,
                    Err(e) => format!("{done}, but not applied to the running session yet ({e})"),
                })
            }),
            Message::KbSaved,
        )
    }

    /// Developer screenshots: open an editor on the loaded shortcuts the way a click would.
    fn kb_demo(&mut self, name: &str) {
        let Some(l) = &self.kb.loaded else { return };
        let list = l.hypr.as_ref().ok().cloned().unwrap_or_default();
        // A real Hyprland bind that can be changed from here (not ours, a plain key combination).
        let manageable = list.iter().position(|b| !b.is_ours() && b.submap.is_empty() && keybinds::parse_keys(&b.keys_text()).is_ok());
        let customs = l.config.customs.iter().find(|c| !c.is_disable()).map(|c| c.keys.clone());
        match name {
            "change" => {
                self.kb.view = KbView::All;
                if let Some(i) = manageable {
                    let _ = self.kb_update(Message::KbChange(i));
                }
            }
            "clash" => {
                self.kb.view = KbView::Mine;
                if let Some(i) = manageable {
                    let keys = list[i].keys_text();
                    let _ = self.kb_update(Message::KbEdit("profile-cycle".into()));
                    let _ = self.kb_update(Message::KbInput(keys));
                }
            }
            "edit" => {
                self.kb.view = KbView::Mine;
                if let Some(keys) = customs {
                    let _ = self.kb_update(Message::KbEditCustom(keys));
                }
            }
            _ => {}
        }
    }

    fn kb_open(&mut self, editor: Editor) {
        self.kb.edit = Some(editor);
        self.kb.at = None;
        self.kb.recording = false;
    }

    pub fn kb_update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::KbLoaded(l) => {
                self.kb.loaded = Some(*l);
                if let Some(demo) = self.kb.demo.take() {
                    self.kb_demo(&demo);
                }
                Task::none()
            }
            Message::KbRefresh => Self::kb_load(),
            Message::KbView(v) => {
                // An open editor belongs to the tab it was opened in.
                if self.kb.view != v {
                    self.kb.edit = None;
                    self.kb.at = None;
                }
                self.kb.view = v;
                self.kb.recording = false;
                Task::none()
            }
            Message::KbEdit(action) => {
                let current = self.kb.loaded.as_ref().and_then(|l| l.config.binds.iter().find(|b| b.action == action)).map(|b| b.keys.clone()).unwrap_or_default();
                self.kb_open(Editor { target: Target::Action(action), keys: current, label: String::new(), command: String::new(), replaces: String::new() });
                Task::none()
            }
            Message::KbAdd => {
                self.kb_open(Editor { target: Target::Custom(None), keys: String::new(), label: String::new(), command: String::new(), replaces: String::new() });
                Task::none()
            }
            Message::KbEditCustom(keys) => {
                let found = self.kb.loaded.as_ref().and_then(|l| l.config.customs.iter().find(|c| c.keys == keys)).cloned();
                if let Some(c) = found {
                    self.kb_open(Editor { target: Target::Custom(Some(c.keys.clone())), keys: c.keys, label: c.label, command: c.command, replaces: c.replaces });
                }
                Task::none()
            }
            Message::KbChange(index) => {
                // Take over a bind from the list: its keys are fixed, you choose what it runs now.
                let Some(l) = &self.kb.loaded else { return Task::none() };
                let Some(b) = l.hypr.as_ref().ok().and_then(|h| h.get(index)) else { return Task::none() };
                let keys = b.keys_text();
                let replaces = explain_at(l, index, b).plain;
                let existing = l.config.customs.iter().find(|c| c.keys.eq_ignore_ascii_case(&keys)).cloned();
                let editing = existing.as_ref().map(|c| c.keys.clone());
                self.kb_open(Editor { target: Target::Custom(editing), keys, label: String::new(), command: existing.map(|c| c.command).unwrap_or_default(), replaces });
                self.kb.at = Some(index);
                Task::none()
            }
            Message::KbDisable(index) => {
                if self.busy {
                    return Task::none();
                }
                let Some(l) = &self.kb.loaded else { return Task::none() };
                let Some(b) = l.hypr.as_ref().ok().and_then(|h| h.get(index)) else { return Task::none() };
                let keys = b.keys_text();
                let replaces = explain_at(l, index, b).plain;
                let custom = match Custom::new(&keys, "", "", &replaces) {
                    Ok(c) => c,
                    Err(e) => {
                        self.status = format!("Cannot switch that off: {e}");
                        return Task::none();
                    }
                };
                self.kb_commit(move |cfg| cfg.with_custom(custom, Some(&keys)), "Shortcut switched off".into())
            }
            Message::KbCancel => {
                self.kb.edit = None;
                self.kb.at = None;
                self.kb.recording = false;
                Task::none()
            }
            Message::KbInput(s) => {
                if let Some(e) = &mut self.kb.edit {
                    e.keys = s;
                }
                Task::none()
            }
            Message::KbLabel(s) => {
                if let Some(e) = &mut self.kb.edit {
                    e.label = s;
                }
                Task::none()
            }
            Message::KbCommand(s) => {
                if let Some(e) = &mut self.kb.edit {
                    e.command = s;
                }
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
                if let (Some(c), Some(e)) = (combo(&key, mods), self.kb.edit.as_mut()) {
                    e.keys = c;
                    self.kb.recording = false;
                }
                Task::none()
            }
            Message::KbFilter(s) => {
                self.kb.filter = s;
                Task::none()
            }
            Message::KbSave => {
                let (Some(editor), Some(loaded)) = (self.kb.edit.clone(), self.kb.loaded.as_ref()) else { return Task::none() };
                if self.busy {
                    return Task::none();
                }
                match editor.target.clone() {
                    Target::Action(action) => {
                        if problem(loaded, &action, &editor.keys).is_some() {
                            return Task::none();
                        }
                        let done = format!("Saved {}", keybinds::parse_keys(&editor.keys).unwrap_or_default());
                        let keys = editor.keys;
                        self.kb_commit(move |cfg| cfg.with_action(&action, &keys), done)
                    }
                    Target::Custom(editing) => {
                        if custom_problem(loaded, &editor).is_some() {
                            return Task::none();
                        }
                        let Ok(canonical) = keybinds::parse_keys(&editor.keys) else { return Task::none() };
                        let Ok(custom) = Custom::new(&canonical, &editor.label, &editor.command, &editor.replaces) else { return Task::none() };
                        let done = format!("Saved {canonical}: {}", custom.label);
                        self.kb_commit(move |cfg| cfg.with_custom(custom, editing.as_deref()), done)
                    }
                }
            }
            Message::KbClear(action) => {
                if self.busy {
                    return Task::none();
                }
                self.kb_commit(move |cfg| Ok(cfg.without_action(&action)), "Shortcut removed".into())
            }
            Message::KbRemoveCustom(keys) => {
                if self.busy {
                    return Task::none();
                }
                let note = self.kb.loaded.as_ref().and_then(|l| l.config.customs.iter().find(|c| c.keys == keys)).filter(|c| !c.replaces.is_empty()).map(|_| " (the original returns at the next Hyprland reload)").unwrap_or("");
                self.kb_commit(move |cfg| Ok(cfg.without_custom(&keys)), format!("Shortcut removed{note}"))
            }
            Message::KbReload => {
                let (Some(home), Some(loaded)) = (home(), self.kb.loaded.clone()) else { return Task::none() };
                self.busy = true;
                self.status = "Reloading Hyprland…".into();
                Task::perform(
                    blocking(move || {
                        use ideapad_control_core::control::Runner;
                        SystemRunner.run("hyprctl", &["reload"]).map_err(|e| format!("hyprctl reload failed: {e}"))?;
                        // A reload drops anything that is not in your config: put this app's shortcuts back.
                        let again = keybinds::apply_live(&SystemRunner, &loaded.config, &loaded.config, &keybinds::lua_path(&home));
                        Ok(match again {
                            Ok(()) => "Hyprland reloaded; your shortcuts are applied again".to_string(),
                            Err(e) => format!("Hyprland reloaded, but your shortcuts could not be re-applied ({e})"),
                        })
                    }),
                    Message::KbSaved,
                )
            }
            Message::KbSaved(result) => {
                self.busy = false;
                match result {
                    Ok(msg) => {
                        self.status = msg;
                        self.kb.edit = None;
                        self.kb.at = None;
                        self.kb.recording = false;
                    }
                    Err(e) => self.status = format!("Not saved: {}", crate::feedback::friendly(&e)),
                }
                Self::kb_load()
            }
            Message::KbCopyLine => clipboard::write(keybinds::SETUP_LINE.to_string()),
            _ => Task::none(),
        }
    }

    // ------------------------------------------------------------------ view

    pub fn shortcuts_page(&self) -> Element<'_, Message> {
        let segs = [("My shortcuts", KbView::Mine), ("All shortcuts", KbView::All)]
            .iter()
            .map(|(label, view)| {
                let selected = self.kb.view == *view;
                Seg { label: (*label).to_string(), glow: self.glow("kbview", label, selected), press: (!selected).then_some(Message::KbView(*view)) }
            })
            .collect();
        let switch = container(segmented(segs, theme::ty::SMALL, 16.0, theme::Look::Accent)).padding(3).style(theme::inset);
        let title = row![
            column![
                text("Shortcuts").size(theme::ty::TITLE),
                text("Keyboard shortcuts in Hyprland. Your own Hyprland config is never edited.").size(theme::ty::SMALL).color(col().muted),
            ]
            .spacing(4)
            .width(Length::Fill),
            switch,
        ]
        .align_y(Alignment::Center);
        let search = text_input("Search shortcuts…  (press / to jump here)", &self.kb.filter).id(Id::new("shortcut-filter")).on_input(Message::KbFilter).padding([8, 12]).size(theme::ty::SMALL).width(Length::Fill);
        let Some(loaded) = &self.kb.loaded else {
            return column![title, text("Reading your shortcuts…").size(theme::ty::SMALL).color(col().faint)].spacing(18).into();
        };
        let body: Element<'_, Message> = match self.kb.view {
            KbView::Mine => column![self.kb_setup_panel(loaded), self.kb_actions_panel(loaded), self.kb_custom_panel(loaded)].spacing(16).into(),
            KbView::All => self.kb_all_panel(loaded),
        };
        column![title, search, body].spacing(16).into()
    }

    fn kb_setup_panel(&self, loaded: &Loaded) -> Element<'_, Message> {
        // Once it is set up, one quiet line is enough; the full explanation stays for when it is needed.
        if let (Some(f), Ok(_)) = (&loaded.connected, &loaded.hypr) {
            let reload = button(text("Reload Hyprland").size(theme::ty::SMALL)).padding([5, 10]).style(theme::ghost);
            let reload = if self.busy { reload } else { reload.on_press(Message::KbReload) };
            return row![text(format!("✓ Loaded at login by {}", f.display())).size(theme::ty::SMALL).color(col().green).width(Length::Fill), reload].spacing(10).align_y(Alignment::Center).into();
        }
        let state: Element<'_, Message> = match &loaded.connected {
            Some(f) => text(format!("✓ Loaded at login by {}", f.display())).size(theme::ty::SMALL).color(col().green).into(),
            None => column![
                text("Not loaded at login yet. Add this line to your Hyprland config once (for you that is usually ~/.config/caelestia/hypr-user.lua), so the shortcuts survive a restart:").size(theme::ty::SMALL).color(col().amber),
                row![
                    container(text(keybinds::SETUP_LINE).size(theme::ty::SMALL).font(MONO)).padding([8, 12]).style(theme::inset).width(Length::Fill),
                    button(text("Copy line").size(theme::ty::SMALL)).padding([8, 14]).style(theme::chip_button(false)).on_press(Message::KbCopyLine),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(8)
            .into(),
        };
        let reload = button(text("Reload Hyprland").size(theme::ty::SMALL)).padding([6, 12]).style(theme::ghost);
        let reload = if self.busy || loaded.hypr.is_err() { reload } else { reload.on_press(Message::KbReload) };
        let reach: Element<'_, Message> = match &loaded.hypr {
            Ok(_) => row![
                text("Hyprland answered, so changes apply to the running session immediately. A shortcut you remove that had taken over one of yours hands it back at the next reload.").size(theme::ty::SMALL).color(col().muted).width(Length::Fill),
                reload,
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .into(),
            Err(e) => text(format!("Hyprland could not be reached ({e}). Shortcuts are saved and apply once it loads them.")).size(theme::ty::SMALL).color(col().amber).into(),
        };
        panel(column![text("Setup").size(theme::ty::HEADING), state, reach].spacing(10))
    }

    fn kb_actions_panel(&self, loaded: &Loaded) -> Element<'_, Message> {
        let mut rows = column![
            text("This app's actions").size(theme::ty::HEADING),
            text("Pick an action and give it a key combination. Actions that change a setting ask for authorization the first time you press them (remembered for a few minutes).").size(theme::ty::SMALL).color(col().muted),
        ]
        .spacing(10);
        let f = self.kb.filter.trim().to_ascii_lowercase();
        let mut shown = 0;
        for a in self.actions() {
            let keys = loaded.config.binds.iter().find(|b| b.action == a.id).map(|b| b.keys.clone());
            let editing = matches!(&self.kb.edit, Some(e) if e.target == Target::Action(a.id.clone()));
            // The row being edited always stays; otherwise the search narrows the list.
            if !editing && !matches(&format!("{} {}", a.label, keys.clone().unwrap_or_default()), &f) {
                continue;
            }
            shown += 1;
            rows = rows.push(divider());
            rows = rows.push(if editing { self.kb_action_editor(loaded, &a) } else { self.kb_row(&a, keys) });
        }
        if shown == 0 {
            rows = rows.push(text(format!("No action matches \"{}\".", self.kb.filter.trim())).size(theme::ty::SMALL).color(col().faint));
        }
        panel(rows)
    }

    fn kb_row(&self, a: &Action, keys: Option<String>) -> Element<'_, Message> {
        let chip: Element<'_, Message> = match &keys {
            Some(k) => container(text(k.clone()).size(theme::ty::SMALL).font(MONO)).padding([4, 9]).style(theme::chip).into(),
            None => text("not set").size(theme::ty::SMALL).color(col().faint).into(),
        };
        let edit = button(text(if keys.is_some() { "Change" } else { "Set" }).size(theme::ty::SMALL)).padding([6, 12]).style(theme::chip_button(false));
        let edit = if self.busy { edit } else { edit.on_press(Message::KbEdit(a.id.clone())) };
        let mut r = row![text(a.label.clone()).size(theme::ty::BODY).width(Length::Fill), chip, edit].spacing(10).align_y(Alignment::Center);
        if keys.is_some() {
            let clear = button(text("✕").size(theme::ty::SMALL)).padding([6, 10]).style(theme::ghost);
            r = r.push(if self.busy { clear } else { clear.on_press(Message::KbClear(a.id.clone())) });
        }
        r.into()
    }

    /// The keys field with its Record button, shared by both editors.
    fn kb_keys_input<'a>(&'a self, keys: &'a str, locked: bool) -> Element<'a, Message> {
        if locked {
            return container(text(keys).size(theme::ty::SMALL).font(MONO)).padding([8, 12]).style(theme::chip).into();
        }
        let input = text_input("e.g. SUPER + F5", keys).on_input(Message::KbInput).on_submit(Message::KbSave).padding([8, 12]).size(theme::ty::SMALL).width(Length::Fill);
        let record = button(text(if self.kb.recording { "Press the keys… (Esc cancels)" } else { "Record" }).size(theme::ty::SMALL)).padding([8, 14]).style(theme::chip_button(self.kb.recording)).on_press(Message::KbRecord);
        row![input, record].spacing(8).align_y(Alignment::Center).into()
    }

    fn kb_action_editor(&self, loaded: &Loaded, a: &Action) -> Element<'_, Message> {
        let Some(e) = &self.kb.edit else { return column![].into() };
        let problem = if e.keys.trim().is_empty() { None } else { problem(loaded, &a.id, &e.keys) };
        let ok = !e.keys.trim().is_empty() && problem.is_none() && !self.busy;
        let save = button(text("Save").size(theme::ty::SMALL)).padding([8, 14]).style(theme::chip_button(false));
        let save = if ok { save.on_press(Message::KbSave) } else { save };
        let cancel = button(text("Cancel").size(theme::ty::SMALL)).padding([8, 12]).style(theme::ghost).on_press(Message::KbCancel);
        let hint = match problem {
            Some(p) => text(p).size(theme::ty::SMALL).color(col().amber),
            None => text("Type it (SUPER + F5, CTRL + ALT + G) or press Record. Combinations Hyprland already uses cannot be recorded, because it takes the keys first; type those.").size(theme::ty::SMALL).color(col().muted),
        };
        column![text(a.label.clone()).size(theme::ty::BODY), row![container(self.kb_keys_input(&e.keys, false)).width(Length::Fill), save, cancel].spacing(8).align_y(Alignment::Center), hint].spacing(8).into()
    }

    fn kb_custom_panel(&self, loaded: &Loaded) -> Element<'_, Message> {
        let adding = matches!(&self.kb.edit, Some(e) if matches!(e.target, Target::Custom(_)));
        let add = button(text("Add a shortcut").size(theme::ty::SMALL)).padding([8, 14]).style(theme::chip_button(false));
        let add = if self.busy || adding { add } else { add.on_press(Message::KbAdd) };
        let mut body = column![
            row![
                column![
                    text("Your own shortcuts").size(theme::ty::HEADING),
                    text("Run any command on a key, or take over a shortcut you already have (use Change or Switch off in the list below). Yours load after your Hyprland config, so they win; removing one hands the key back at the next reload.").size(theme::ty::SMALL).color(col().muted),
                ]
                .spacing(2)
                .width(Length::Fill),
                add,
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .spacing(10);
        if let Some(e) = self.kb.edit.as_ref().filter(|e| matches!(e.target, Target::Custom(_)) && self.kb.at.is_none()) {
            body = body.push(divider());
            body = body.push(self.kb_custom_editor(loaded, e));
        }
        if loaded.config.customs.is_empty() && !adding {
            body = body.push(text("Nothing here yet.").size(theme::ty::SMALL).color(col().faint));
        }
        let f = self.kb.filter.trim().to_ascii_lowercase();
        for c in loaded.config.customs.iter().filter(|c| matches(&format!("{} {} {} {}", c.label, c.keys, c.command, c.replaces), &f)) {
            body = body.push(divider());
            let mut info = if c.is_disable() {
                let was = if c.replaces.is_empty() { c.label.clone() } else { c.replaces.clone() };
                column![text(format!("Switched off: {was}")).size(theme::ty::BODY), text("nothing happens on these keys now").size(theme::ty::SMALL).color(col().muted)].spacing(2)
            } else {
                column![text(c.label.clone()).size(theme::ty::BODY), text(format!("runs: {}", c.command)).size(theme::ty::SMALL).font(MONO).color(col().muted)].spacing(2)
            };
            if !c.replaces.is_empty() && !c.is_disable() {
                info = info.push(text(format!("replaces: {}", c.replaces)).size(theme::ty::SMALL).color(col().amber));
            }
            let chip = container(text(c.keys.clone()).size(theme::ty::SMALL).font(MONO)).padding([4, 9]).style(theme::chip);
            let edit = button(text("Edit").size(theme::ty::SMALL)).padding([6, 12]).style(theme::chip_button(false));
            let edit = if self.busy || c.is_disable() { edit } else { edit.on_press(Message::KbEditCustom(c.keys.clone())) };
            let clear = button(text("✕").size(theme::ty::SMALL)).padding([6, 10]).style(theme::ghost);
            let clear = if self.busy { clear } else { clear.on_press(Message::KbRemoveCustom(c.keys.clone())) };
            let mut r = row![info.width(Length::Fill), chip].spacing(10).align_y(Alignment::Center);
            if !c.is_disable() {
                r = r.push(edit);
            }
            body = body.push(r.push(clear));
        }
        panel(body)
    }

    fn kb_custom_editor<'a>(&'a self, loaded: &Loaded, e: &'a Editor) -> Element<'a, Message> {
        let problem = if e.keys.trim().is_empty() && e.command.trim().is_empty() { None } else { custom_problem(loaded, e) };
        let ok = problem.is_none() && !e.keys.trim().is_empty() && !self.busy;
        let heading = if !e.replaces.is_empty() {
            format!("Replace {}", e.replaces)
        } else if matches!(&e.target, Target::Custom(Some(_))) {
            "Edit shortcut".to_string()
        } else {
            "New shortcut".to_string()
        };
        let save = button(text("Save").size(theme::ty::SMALL)).padding([8, 14]).style(theme::chip_button(false));
        let save = if ok { save.on_press(Message::KbSave) } else { save };
        let cancel = button(text("Cancel").size(theme::ty::SMALL)).padding([8, 12]).style(theme::ghost).on_press(Message::KbCancel);
        let name = text_input("Name (optional)", &e.label).on_input(Message::KbLabel).padding([8, 12]).size(theme::ty::SMALL).width(Length::Fill);
        let cmd = text_input("Command to run, e.g. app2unit -- firefox", &e.command).on_input(Message::KbCommand).on_submit(Message::KbSave).padding([8, 12]).size(theme::ty::SMALL).width(Length::Fill);
        let hint = match problem {
            Some(p) => text(p).size(theme::ty::SMALL).color(col().amber),
            None => text("The command runs as you, through a shell, when you press the keys. Type the keys or press Record; combinations Hyprland already uses cannot be recorded because it takes them first.").size(theme::ty::SMALL).color(col().muted),
        };
        column![
            text(heading).size(theme::ty::BODY).color(if e.replaces.is_empty() { col().text } else { col().amber }),
            row![text("Keys").size(theme::ty::SMALL).color(col().muted).width(Length::Fixed(70.0)), container(self.kb_keys_input(&e.keys, !e.replaces.is_empty())).width(Length::Fill)].spacing(8).align_y(Alignment::Center),
            row![text("Command").size(theme::ty::SMALL).color(col().muted).width(Length::Fixed(70.0)), cmd].spacing(8).align_y(Alignment::Center),
            row![text("Name").size(theme::ty::SMALL).color(col().muted).width(Length::Fixed(70.0)), name, save, cancel].spacing(8).align_y(Alignment::Center),
            hint,
        ]
        .spacing(8)
        .into()
    }

    fn kb_all_panel(&self, loaded: &Loaded) -> Element<'_, Message> {
        let mut body = column![
            row![
                column![text("All Hyprland shortcuts").size(theme::ty::HEADING), text("Everything Hyprland has bound right now, and what each one does (hover a line for the technical detail). Yours from this app are marked. Change replaces what a shortcut runs; Switch off removes it.").size(theme::ty::SMALL).color(col().muted)].spacing(2).width(Length::Fill),
                button(text("Refresh").size(theme::ty::SMALL)).padding([8, 14]).style(theme::chip_button(false)).on_press(Message::KbRefresh),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .spacing(10);
        match &loaded.hypr {
            Err(_) => body = body.push(text("Hyprland is not reachable, so its shortcuts cannot be listed.").size(theme::ty::SMALL).color(col().faint)),
            Ok(list) => {
                let f = self.kb.filter.trim().to_string();
                let shown: Vec<(usize, &HyprBind, Explained)> = list
                    .iter()
                    .enumerate()
                    .map(|(i, b)| (i, b, explain_at(loaded, i, b)))
                    .filter(|(_, b, what)| matches(&format!("{} {} {}", b.keys_text(), what.plain, what.technical), &f))
                    .collect();
                body = body.push(text(format!("{} of {}", shown.len().min(MAX_ROWS), list.len())).size(theme::ty::SMALL).color(col().muted));
                for (i, b, what) in shown.into_iter().take(MAX_ROWS) {
                    if let (Some(e), Some(at)) = (&self.kb.edit, self.kb.at) {
                        if at == i {
                            body = body.push(container(self.kb_custom_editor(loaded, e)).padding([10, 0]));
                            continue;
                        }
                    }
                    let ours = b.is_ours();
                    let color = if ours { col().amber } else { col().text };
                    let manageable = !ours && keybinds::parse_keys(&b.keys_text()).is_ok() && b.submap.is_empty();
                    let said: Element<'_, Message> = text(what.plain.clone()).size(theme::ty::SMALL).color(if ours { col().amber } else { col().text }).into();
                    // The technical form (what Hyprland itself reports) is one hover away.
                    let said: Element<'_, Message> = if what.technical != what.plain {
                        iced::widget::tooltip(said, container(text(what.technical.clone()).size(theme::ty::SMALL).font(MONO)).padding([6, 10]).style(theme::inset), iced::widget::tooltip::Position::Bottom).into()
                    } else {
                        said
                    };
                    let mut r = row![
                        text(b.keys_text()).size(theme::ty::SMALL).font(MONO).color(color).width(Length::Fixed(230.0)),
                        container(said).width(Length::Fill),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center);
                    if manageable {
                        let change = button(text("Change").size(theme::ty::SMALL)).padding([3, 9]).style(theme::chip_button(false));
                        let off = button(text("Switch off").size(theme::ty::SMALL)).padding([3, 9]).style(theme::ghost);
                        r = r.push(if self.busy { change } else { change.on_press(Message::KbChange(i)) });
                        r = r.push(if self.busy { off } else { off.on_press(Message::KbDisable(i)) });
                    }
                    body = body.push(r);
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
    fn the_search_ignores_case_and_surrounding_spaces_and_empty_matches_everything() {
        assert!(matches("Toggle CPU boost", "cpu"));
        assert!(matches("Toggle CPU boost", "  CPU BOOST  "));
        assert!(matches("anything", ""));
        assert!(matches("anything", "   "));
        assert!(!matches("Toggle CPU boost", "backlight"));
        assert!(matches("SUPER + J whatrust", "super + j"), "keys and commands are searched too");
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

    use ideapad_control_core::keybinds::Bind;

    fn loaded(binds: Vec<Bind>, hypr: Result<Vec<HyprBind>, String>) -> Loaded {
        Loaded { config: Config::from_binds(binds), hypr, explained: Vec::new(), connected: None }
    }

    fn bind(action: &str, keys: &str) -> Bind {
        Bind { action: action.into(), keys: keys.into() }
    }

    fn said(plain: &str, technical: &str) -> Explained {
        Explained { plain: plain.into(), technical: technical.into() }
    }

    fn editor(target: Target, keys: &str, command: &str, replaces: &str) -> Editor {
        Editor { target, keys: keys.into(), label: String::new(), command: command.into(), replaces: replaces.into() }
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
    fn a_conflict_names_what_the_other_shortcut_does_in_words() {
        let mut l = loaded(vec![], Ok(vec![hypr(64, "W", ""), hypr(64, "F9", "Lock screen")]));
        l.explained = vec![said("Open the web browser (Brave)", "Run: app2unit -- brave"), said("Lock screen", "Lock screen")];
        let e = problem(&l, "cpu-boost-toggle", "SUPER + W").unwrap();
        assert!(e.contains("already used by: Open the web browser (Brave)") && e.contains("Use Change"), "plain words, not the command: {e}");
    }

    #[test]
    fn a_new_custom_shortcut_is_checked_before_saving() {
        let mut l = loaded(vec![bind("profile-cycle", "SUPER + F5")], Ok(vec![hypr(64, "W", "")]));
        l.explained = vec![said("Open the web browser (Brave)", "Run: app2unit -- brave")];
        let new = |keys: &str, cmd: &str| editor(Target::Custom(None), keys, cmd, "");
        assert_eq!(custom_problem(&l, &new("SUPER + K", "whatrust")), None);
        assert!(custom_problem(&l, &new("SUPER + K", "  ")).unwrap().contains("Type the command"));
        assert!(custom_problem(&l, &new("K", "whatrust")).unwrap().contains("needs a modifier"));
        assert!(custom_problem(&l, &new("SUPER + F5", "x")).unwrap().contains("already used for profile-cycle"));
        let e = custom_problem(&l, &new("SUPER + W", "firefox")).unwrap();
        assert!(e.contains("already used by: Open the web browser (Brave)") && e.contains("Use Change"), "{e}");
        assert!(custom_problem(&l, &new("SUPER + K", "a\nb")).unwrap().contains("line breaks"));
    }

    #[test]
    fn replacing_one_of_your_own_binds_is_allowed_because_you_chose_it() {
        let mut l = loaded(vec![], Ok(vec![hypr(64, "W", "")]));
        l.explained = vec![said("Open the web browser (Brave)", "Run: app2unit -- brave")];
        let change = editor(Target::Custom(None), "SUPER + W", "app2unit -- firefox", "Run: app2unit -- brave");
        assert_eq!(custom_problem(&l, &change), None);
        // But not onto a combination this app already uses for something else.
        l.config = Config::default().with_action("profile-cycle", "SUPER + W").unwrap();
        assert!(custom_problem(&l, &change).unwrap().contains("already used for profile-cycle"));
    }

    #[test]
    fn editing_a_custom_shortcut_may_keep_or_move_its_keys() {
        let custom = Custom::new("SUPER + K", "WhatRust", "whatrust", "").unwrap();
        let mut l = loaded(vec![], Err("off".into()));
        l.config = Config::default().with_custom(custom, None).unwrap();
        let keep = editor(Target::Custom(Some("SUPER + K".into())), "SUPER + K", "whatrust --x", "");
        assert_eq!(custom_problem(&l, &keep), None);
        let moved = editor(Target::Custom(Some("SUPER + K".into())), "SUPER + J", "whatrust", "");
        assert_eq!(custom_problem(&l, &moved), None);
        let fresh = editor(Target::Custom(None), "SUPER + K", "other", "");
        assert!(custom_problem(&l, &fresh).unwrap().contains("already used for \"WhatRust\""));
    }

    #[test]
    fn with_hyprland_unreachable_only_this_apps_own_clashes_are_checked() {
        let l = loaded(vec![bind("profile-cycle", "SUPER + F5")], Err("not running".into()));
        assert_eq!(problem(&l, "cpu-boost-toggle", "SUPER + F9"), None);
        assert!(problem(&l, "cpu-boost-toggle", "SUPER + F5").is_some());
    }
}
