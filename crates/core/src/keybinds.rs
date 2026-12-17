//! Keyboard shortcuts for this app's actions, for Hyprland.
//!
//! The app does not edit your Hyprland config. It keeps its own list of binds
//! (`~/.config/ideapad-control/keybinds`), writes them as a small Lua file Hyprland can load
//! (`~/.config/ideapad-control/hyprland-binds.lua`), and applies changes to the running session with
//! `hyprctl eval`. You add one guarded line to your own config once so the file loads at login.
//!
//! Everything here is pure (text in, text out) except the few functions that touch the two files;
//! the Hyprland side goes through [`Runner`] so tests never need a compositor.

use crate::control::Runner;
use crate::keybind_text as text;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// The line to add to your own Hyprland config. `pcall` makes a missing file harmless.
pub const SETUP_LINE: &str = r#"pcall(dofile, os.getenv("HOME") .. "/.config/ideapad-control/hyprland-binds.lua")"#;
/// What marks a config file as already loading the generated file.
pub const SETUP_MARK: &str = "ideapad-control/hyprland-binds.lua";
/// Prefix of every description the generated binds carry, so they can be told apart from yours.
pub const DESCRIPTION_PREFIX: &str = "IdeaPad Control: ";

// ------------------------------------------------------------------ actions

/// What a bind runs: the command-line tool with these arguments, or the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cmd {
    Cli(Vec<String>),
    Gui,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub id: String,
    pub label: String,
    pub cmd: Cmd,
    /// Changes hardware settings, so the first press asks for authorization.
    pub hardware: bool,
}

fn cli(id: &str, label: &str, args: &[&str], hardware: bool) -> Action {
    Action { id: id.into(), label: label.into(), cmd: Cmd::Cli(args.iter().map(|s| s.to_string()).collect()), hardware }
}

/// Every action a key can be bound to. Battery conservation mode is deliberately not here: it is
/// a setting to choose on purpose, never one to flip with a stray key press.
pub fn actions(presets: &[String]) -> Vec<Action> {
    let mut v = vec![
        cli("profile-power-saver", "Power saver profile", &["set", "profile", "power-saver"], true),
        cli("profile-balanced", "Balanced profile", &["set", "profile", "balanced"], true),
        cli("profile-performance", "Performance profile", &["set", "profile", "performance"], true),
        cli("profile-cycle", "Next power profile", &["cycle", "profile"], true),
        cli("cpu-boost-toggle", "Toggle CPU boost", &["toggle", "cpu-boost"], true),
        cli("kbd-backlight-cycle", "Next keyboard backlight level", &["cycle", "kbd-backlight"], true),
        cli("fn-lock-toggle", "Toggle Fn lock", &["toggle", "fn-lock"], true),
        cli("usb-charging-toggle", "Toggle always-on USB charging", &["toggle", "usb-charging"], true),
        cli("charge-fast", "Fast charging", &["set", "charge-type", "fast"], true),
        cli("charge-standard", "Standard charging", &["set", "charge-type", "standard"], true),
        cli("auto-toggle", "Toggle auto power mode", &["toggle", "auto"], true),
        Action { id: "window-open".into(), label: "Open the IdeaPad Control window".into(), cmd: Cmd::Gui, hardware: false },
    ];
    for p in presets {
        v.push(cli(&format!("preset:{p}"), &format!("Preset: {p}"), &["preset", "apply", p], true));
    }
    v
}

/// The catalogue plus an action for every saved preset bind whose preset is not in `presets`
/// (for example while the daemon is not running), so a save never silently drops those binds.
pub fn all_actions(presets: &[String], binds: &[Bind]) -> Vec<Action> {
    let mut v = actions(presets);
    for b in binds {
        if let Some(name) = b.action.strip_prefix("preset:") {
            if !v.iter().any(|a| a.id == b.action) {
                v.push(cli(&b.action, &format!("Preset: {name}"), &["preset", "apply", name], true));
            }
        }
    }
    v
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Flip an on/off control.
    Toggle,
    /// Move to the next allowed value, wrapping round.
    Cycle,
}

/// The value a toggle or cycle press should set.
pub fn next_value(step: Step, allowed: &[String], current: &str) -> Result<String, String> {
    match step {
        Step::Toggle => {
            let on_off = allowed.len() == 2 && allowed.iter().any(|v| v == "on") && allowed.iter().any(|v| v == "off");
            if on_off {
                Ok(if current == "on" { "off" } else { "on" }.to_string())
            } else {
                Err(format!("this is not an on/off control (values: {}); use `cycle` instead", allowed.join(", ")))
            }
        }
        Step::Cycle => {
            if allowed.is_empty() {
                return Err("this control has no values to cycle through".into());
            }
            let next = allowed.iter().position(|v| v == current).map(|i| (i + 1) % allowed.len()).unwrap_or(0);
            Ok(allowed[next].clone())
        }
    }
}

// --------------------------------------------------------------------- keys

const MODS: [(&str, u32); 4] = [("SUPER", 64), ("CTRL", 4), ("ALT", 8), ("SHIFT", 1)];

fn mod_name(token: &str) -> Option<&'static str> {
    match token.to_ascii_lowercase().as_str() {
        "super" | "win" | "windows" | "meta" | "mod4" | "logo" => Some("SUPER"),
        "ctrl" | "control" => Some("CTRL"),
        "alt" | "mod1" => Some("ALT"),
        "shift" => Some("SHIFT"),
        _ => None,
    }
}

/// Names Hyprland spells one particular way (matched ignoring case), with common aliases.
const NAMED_KEYS: &[(&str, &str)] = &[
    ("return", "Return"), ("enter", "Return"), ("escape", "Escape"), ("esc", "Escape"), ("space", "space"), ("tab", "Tab"),
    ("backspace", "BackSpace"), ("delete", "Delete"), ("del", "Delete"), ("insert", "Insert"), ("home", "Home"), ("end", "End"),
    ("prior", "Prior"), ("pageup", "Prior"), ("next", "Next"), ("pagedown", "Next"), ("left", "Left"), ("right", "Right"),
    ("up", "Up"), ("down", "Down"), ("print", "Print"), ("pause", "Pause"), ("comma", "comma"), ("period", "period"),
    ("minus", "minus"), ("equal", "equal"), ("slash", "slash"), ("semicolon", "semicolon"), ("grave", "grave"),
];

/// A key name in the spelling Hyprland uses: one letter in capitals, `F5`-style function keys,
/// the common named keys, and the `XF86` prefix of media keys. Anything else is kept as typed.
fn canonical_key(token: &str) -> String {
    let lower = token.to_ascii_lowercase();
    if token.len() == 1 {
        return token.to_ascii_uppercase();
    }
    if lower.strip_prefix('f').is_some_and(|n| !n.is_empty() && n.len() <= 2 && n.chars().all(|c| c.is_ascii_digit())) {
        return format!("F{}", &lower[1..]);
    }
    if let Some((_, name)) = NAMED_KEYS.iter().find(|(k, _)| *k == lower) {
        return name.to_string();
    }
    match lower.strip_prefix("xf86") {
        Some(_) => format!("XF86{}", &token[4..]),
        None => token.to_string(),
    }
}

/// Turn what someone typed (`super+f5`, `Ctrl + Alt + Return`) into the canonical form
/// (`SUPER + F5`). A plain key without a modifier is refused unless it is a media key (`XF86...`),
/// because a bind on a bare letter would take that key away from every program.
pub fn parse_keys(input: &str) -> Result<String, String> {
    let mut mods: Vec<&'static str> = Vec::new();
    let mut key: Option<String> = None;
    for token in input.split('+').map(str::trim) {
        if token.is_empty() {
            return Err("empty part in the key combination (use e.g. SUPER + F5)".into());
        }
        if let Some(m) = mod_name(token) {
            if mods.contains(&m) {
                return Err(format!("{m} appears twice"));
            }
            mods.push(m);
        } else if key.is_some() {
            return Err(format!("'{token}': only one non-modifier key is allowed"));
        } else if token.len() > 40 || !token.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("'{token}' is not a key name (letters, digits and _ only, like F5, Return or XF86AudioMute)"));
        } else {
            key = Some(canonical_key(token));
        }
    }
    let key = key.ok_or("no key given (modifiers alone cannot be bound)")?;
    if mods.is_empty() && !key.to_ascii_uppercase().starts_with("XF86") {
        return Err(format!("'{key}' needs a modifier (SUPER, CTRL, ALT or SHIFT), or it would stop working everywhere else"));
    }
    mods.sort_by_key(|m| MODS.iter().position(|(n, _)| n == m));
    let mut out = mods.join(" + ");
    if !out.is_empty() {
        out.push_str(" + ");
    }
    out.push_str(&key);
    Ok(out)
}

/// The modifier bits Hyprland reports for a canonical key string, and the key part.
pub fn split_keys(canonical: &str) -> (u32, String) {
    let mut mask = 0;
    let mut key = String::new();
    for t in canonical.split('+').map(str::trim) {
        match MODS.iter().find(|(n, _)| *n == t) {
            Some((_, bit)) => mask |= bit,
            None => key = t.to_string(),
        }
    }
    (mask, key)
}

// -------------------------------------------------------------------- store

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bind {
    pub action: String,
    /// Canonical, as produced by [`parse_keys`].
    pub keys: String,
}

/// `action<TAB>keys` per line. Malformed lines, unknown key syntax and repeated actions are dropped
/// (the first wins), so a hand-edited file can never produce something unsafe.
pub fn parse_store(text: &str) -> Vec<Bind> {
    let mut out: Vec<Bind> = Vec::new();
    for line in text.lines() {
        let Some((action, keys)) = line.split_once('\t') else { continue };
        let Ok(keys) = parse_keys(keys) else { continue };
        if action.is_empty() || action.chars().any(char::is_control) || out.iter().any(|b| b.action == action) {
            continue;
        }
        out.push(Bind { action: action.to_string(), keys });
    }
    out
}

pub fn render_store(binds: &[Bind]) -> String {
    binds.iter().map(|b| format!("{}\t{}\n", b.action, b.keys)).collect()
}

/// Add or replace the bind for `action`. Refuses a key combination already used by another of
/// this app's actions.
pub fn with_bind(binds: &[Bind], action: &str, keys: &str) -> Result<Vec<Bind>, String> {
    let keys = parse_keys(keys)?;
    if let Some(other) = binds.iter().find(|b| b.action != action && b.keys.eq_ignore_ascii_case(&keys)) {
        return Err(format!("{keys} is already used for {}", other.action));
    }
    let mut out: Vec<Bind> = binds.iter().filter(|b| b.action != action).cloned().collect();
    out.push(Bind { action: action.to_string(), keys });
    Ok(out)
}

pub fn without_bind(binds: &[Bind], action: &str) -> Vec<Bind> {
    binds.iter().filter(|b| b.action != action).cloned().collect()
}

// ------------------------------------------------- custom binds and overrides

/// A bind that is not one of the catalogue actions: run any command on a key, or switch off
/// whatever Hyprland has on that key (`command` empty). When the key already had a bind in your own
/// Hyprland config, this takes it over from where this app's file loads (after yours); `replaces`
/// remembers, in words, what it took over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Custom {
    pub keys: String,
    pub label: String,
    /// A shell command; empty means "just unbind this key".
    pub command: String,
    pub replaces: String,
}

impl Custom {
    pub fn is_disable(&self) -> bool {
        self.command.is_empty()
    }

    /// Check and tidy what was typed. `command` empty makes a "disable".
    pub fn new(keys: &str, label: &str, command: &str, replaces: &str) -> Result<Custom, String> {
        let keys = parse_keys(keys)?;
        let (label, command, replaces) = (label.trim(), command.trim(), replaces.trim());
        for (what, text, max) in [("name", label, 60), ("command", command, 500), ("note", replaces, 300)] {
            if text.chars().any(char::is_control) {
                return Err(format!("the {what} cannot contain line breaks or control characters"));
            }
            if text.chars().count() > max {
                return Err(format!("the {what} is too long (at most {max} characters)"));
            }
        }
        let label = if label.is_empty() { if command.is_empty() { format!("Disabled {keys}") } else { command.chars().take(40).collect() } } else { label.to_string() };
        Ok(Custom { keys, label, command: command.to_string(), replaces: replaces.to_string() })
    }
}

/// Everything the app manages: catalogue actions on keys, and custom binds or overrides.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Config {
    pub binds: Vec<Bind>,
    pub customs: Vec<Custom>,
}

impl Config {
    pub fn from_binds(binds: Vec<Bind>) -> Config {
        Config { binds, customs: Vec::new() }
    }

    /// `action<TAB>keys`, `custom<TAB>keys<TAB>name<TAB>command<TAB>replaces` or
    /// `disable<TAB>keys<TAB>name<TAB>replaces`. Anything malformed, any combination used twice and
    /// any repeated action is dropped (the first wins), so a hand-edited file cannot do harm.
    pub fn parse(text: &str) -> Config {
        let mut c = Config::default();
        for line in text.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            let used = |c: &Config, keys: &str| c.all_keys().iter().any(|k| k.eq_ignore_ascii_case(keys));
            match f.as_slice() {
                ["custom", keys, label, command, replaces] if !command.trim().is_empty() => {
                    if let Ok(x) = Custom::new(keys, label, command, replaces) {
                        if !used(&c, &x.keys) {
                            c.customs.push(x);
                        }
                    }
                }
                ["disable", keys, label, replaces] => {
                    if let Ok(x) = Custom::new(keys, label, "", replaces) {
                        if !used(&c, &x.keys) {
                            c.customs.push(x);
                        }
                    }
                }
                [action, keys] if !matches!(*action, "custom" | "disable") => {
                    let Ok(keys) = parse_keys(keys) else { continue };
                    if action.is_empty() || action.chars().any(char::is_control) || c.binds.iter().any(|b| b.action == *action) || used(&c, &keys) {
                        continue;
                    }
                    c.binds.push(Bind { action: action.to_string(), keys });
                }
                _ => {}
            }
        }
        c
    }

    pub fn render(&self) -> String {
        let mut s = render_store(&self.binds);
        for x in &self.customs {
            if x.is_disable() {
                let _ = writeln!(s, "disable\t{}\t{}\t{}", x.keys, x.label, x.replaces);
            } else {
                let _ = writeln!(s, "custom\t{}\t{}\t{}\t{}", x.keys, x.label, x.command, x.replaces);
            }
        }
        s
    }

    /// Every key combination this app has a say in.
    pub fn all_keys(&self) -> Vec<&str> {
        self.binds.iter().map(|b| b.keys.as_str()).chain(self.customs.iter().map(|c| c.keys.as_str())).collect()
    }

    fn taken_by(&self, keys: &str, except_action: Option<&str>, except_custom: Option<&str>) -> Option<String> {
        if let Some(b) = self.binds.iter().find(|b| b.keys.eq_ignore_ascii_case(keys) && Some(b.action.as_str()) != except_action) {
            return Some(format!("{keys} is already used for {}", b.action));
        }
        self.customs.iter().find(|c| c.keys.eq_ignore_ascii_case(keys) && Some(c.keys.as_str()) != except_custom).map(|c| format!("{keys} is already used for \"{}\"", c.label))
    }

    /// Bind a catalogue action; refuses a combination this app already uses for something else.
    pub fn with_action(&self, action: &str, keys: &str) -> Result<Config, String> {
        let keys = parse_keys(keys)?;
        if let Some(e) = self.taken_by(&keys, Some(action), None) {
            return Err(e);
        }
        let mut out = self.clone();
        out.binds = with_bind(&self.binds, action, &keys)?;
        Ok(out)
    }

    /// Add a custom bind or override, or change the one currently on `editing` keys.
    pub fn with_custom(&self, c: Custom, editing: Option<&str>) -> Result<Config, String> {
        if let Some(e) = self.taken_by(&c.keys, None, editing) {
            return Err(e);
        }
        let mut out = self.clone();
        out.customs.retain(|x| Some(x.keys.as_str()) != editing);
        out.customs.push(c);
        Ok(out)
    }

    pub fn without_action(&self, action: &str) -> Config {
        Config { binds: without_bind(&self.binds, action), customs: self.customs.clone() }
    }

    pub fn without_custom(&self, keys: &str) -> Config {
        Config { binds: self.binds.clone(), customs: self.customs.iter().filter(|c| !c.keys.eq_ignore_ascii_case(keys)).cloned().collect() }
    }

    pub fn is_empty(&self) -> bool {
        self.binds.is_empty() && self.customs.is_empty()
    }
}

// ---------------------------------------------------------------- rendering

/// A string as a Lua double-quoted literal.
pub fn lua_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '"' => o.push_str("\\\""),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            c if c.is_control() => {
                let _ = write!(o, "\\{:03}", c as u32);
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// A word safe to put in a shell command line.
pub fn shell_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// The shell command a bind runs. `cli` and `gui` are the programs' paths.
pub fn command_line(action: &Action, cli: &str, gui: &str) -> String {
    match &action.cmd {
        Cmd::Gui => shell_quote(gui),
        Cmd::Cli(args) => std::iter::once(shell_quote(cli)).chain(args.iter().map(|a| shell_quote(a))).collect::<Vec<_>>().join(" "),
    }
}

/// The Lua file Hyprland loads. Binds whose action no longer exists are left out.
pub fn render_lua(config: &Config, all: &[Action], cli: &str, gui: &str) -> String {
    let mut out = String::new();
    out.push_str("-- Written by IdeaPad Control. Changes made here are overwritten; use the app or\n");
    out.push_str("-- `ideapad-control keybinds` instead. Load it from your Hyprland config with:\n");
    let _ = writeln!(out, "--   {SETUP_LINE}");
    out.push_str("-- Each entry: key combination, command (false = only unbind the key), description.\n");
    out.push_str("local binds = {\n");
    for b in &config.binds {
        let Some(a) = all.iter().find(|a| a.id == b.action) else { continue };
        let _ = writeln!(out, "  {{ {}, {}, {} }},", lua_str(&b.keys), lua_str(&command_line(a, cli, gui)), lua_str(&format!("{DESCRIPTION_PREFIX}{}", a.label)));
    }
    for c in &config.customs {
        let command = if c.is_disable() { "false".to_string() } else { lua_str(&c.command) };
        let _ = writeln!(out, "  {{ {}, {}, {} }},", lua_str(&c.keys), command, lua_str(&format!("{DESCRIPTION_PREFIX}{}", c.label)));
    }
    out.push_str("}\n");
    out.push_str("for _, b in ipairs(binds) do\n");
    out.push_str("  pcall(hl.unbind, b[1])\n");
    out.push_str("  if b[2] then\n");
    out.push_str("    if not pcall(hl.bind, b[1], hl.dsp.exec_cmd(b[2]), { description = b[3] }) then\n");
    out.push_str("      pcall(hl.bind, b[1], hl.dsp.exec_cmd(b[2]))\n");
    out.push_str("    end\n");
    out.push_str("  end\n");
    out.push_str("end\n");
    out
}

// ------------------------------------------------------------ Hyprland binds

/// One bind as `hyprctl binds -j` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HyprBind {
    pub modmask: u32,
    pub key: String,
    pub description: String,
    pub dispatcher: String,
    pub arg: String,
    pub submap: String,
}

impl HyprBind {
    /// Created by the file this module writes.
    pub fn is_ours(&self) -> bool {
        self.description.starts_with(DESCRIPTION_PREFIX) || self.arg.contains("ideapad-control")
    }

    /// What the bind does, in words: its description if it has one, else the dispatcher and its
    /// argument. Binds made in a Lua config report the dispatcher as `HL.Dispatcher(name)` and a
    /// function reference as a bare number; those are shown as just the name.
    pub fn summary(&self) -> String {
        if !self.description.is_empty() {
            return self.description.clone();
        }
        if self.dispatcher.starts_with("function:") {
            return "Lua function".to_string();
        }
        let lua = self.dispatcher.starts_with("HL.Dispatcher(");
        let name = self.dispatcher.strip_prefix("HL.Dispatcher(").and_then(|d| d.strip_suffix(')')).unwrap_or(&self.dispatcher);
        if self.arg.is_empty() || lua && self.arg.chars().all(|c| c.is_ascii_digit()) {
            name.to_string()
        } else {
            format!("{name} {}", self.arg)
        }
    }

    /// `SUPER + F5` style text for the modifier bits and key.
    pub fn keys_text(&self) -> String {
        let mut parts: Vec<&str> = MODS.iter().filter(|(_, bit)| self.modmask & bit != 0).map(|(n, _)| *n).collect();
        parts.push(&self.key);
        parts.join(" + ")
    }
}

/// Caps Lock and Num Lock bits do not change which key combination a bind is for.
fn significant(mask: u32) -> u32 {
    mask & (1 | 4 | 8 | 64)
}

/// Binds in another submap are not active together with these, so they never conflict.
pub fn conflicts<'a>(canonical_keys: &str, existing: &'a [HyprBind]) -> Vec<&'a HyprBind> {
    let (mask, key) = split_keys(canonical_keys);
    existing.iter().filter(|b| !b.is_ours() && b.submap.is_empty() && significant(b.modmask) == mask && b.key.eq_ignore_ascii_case(&key)).collect()
}

pub fn parse_hypr_binds(json: &str) -> Vec<HyprBind> {
    flat_objects(json)
        .into_iter()
        .filter_map(|o| {
            let get = |k: &str| o.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
            Some(HyprBind {
                modmask: get("modmask")?.parse().ok()?,
                key: get("key")?,
                description: get("description").unwrap_or_default(),
                dispatcher: get("dispatcher").unwrap_or_default(),
                arg: get("arg").unwrap_or_default(),
                submap: get("submap").unwrap_or_default(),
            })
        })
        .collect()
}

/// The objects of a JSON array of flat objects, each as (name, value-as-text) pairs. Anything that
/// is not that shape yields nothing rather than guessing.
fn flat_objects(json: &str) -> Vec<Vec<(String, String)>> {
    let chars: Vec<char> = json.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    let skip_ws = |i: &mut usize| {
        while *i < chars.len() && chars[*i].is_whitespace() {
            *i += 1;
        }
    };
    fn string(chars: &[char], i: &mut usize) -> Option<String> {
        if chars.get(*i) != Some(&'"') {
            return None;
        }
        *i += 1;
        let mut s = String::new();
        while *i < chars.len() {
            match chars[*i] {
                '"' => {
                    *i += 1;
                    return Some(s);
                }
                '\\' => {
                    *i += 1;
                    match chars.get(*i)? {
                        'n' => s.push('\n'),
                        't' => s.push('\t'),
                        'r' => s.push('\r'),
                        'u' => {
                            let hex: String = chars.get(*i + 1..*i + 5)?.iter().collect();
                            s.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?).unwrap_or('\u{fffd}'));
                            *i += 4;
                        }
                        c => s.push(*c),
                    }
                    *i += 1;
                }
                c => {
                    s.push(c);
                    *i += 1;
                }
            }
        }
        None
    }
    skip_ws(&mut i);
    if chars.get(i) != Some(&'[') {
        return out;
    }
    i += 1;
    loop {
        skip_ws(&mut i);
        match chars.get(i) {
            Some('{') => i += 1,
            Some(',') => {
                i += 1;
                continue;
            }
            _ => return out,
        }
        let mut obj = Vec::new();
        loop {
            skip_ws(&mut i);
            match chars.get(i) {
                Some('}') => {
                    i += 1;
                    break;
                }
                Some(',') => i += 1,
                Some('"') => {
                    let Some(name) = string(&chars, &mut i) else { return out };
                    skip_ws(&mut i);
                    if chars.get(i) != Some(&':') {
                        return out;
                    }
                    i += 1;
                    skip_ws(&mut i);
                    let value = if chars.get(i) == Some(&'"') {
                        let Some(v) = string(&chars, &mut i) else { return out };
                        v
                    } else {
                        let start = i;
                        while i < chars.len() && !matches!(chars[i], ',' | '}') {
                            if matches!(chars[i], '{' | '[') {
                                return out; // nested: not the shape we handle
                            }
                            i += 1;
                        }
                        chars[start..i].iter().collect::<String>().trim().to_string()
                    };
                    obj.push((name, value));
                }
                _ => return out,
            }
        }
        out.push(obj);
    }
}

// ------------------------------------------------------------ explaining binds

/// What Hyprland's Lua runtime knows about the function behind a bind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefInfo {
    /// A built-in dispatcher closure and the arguments it was made with (a command, a name).
    Builtin { args: Vec<String> },
    /// A function from a config file: where it is, and its captured simple values (name, value).
    Lua { src: String, first: u32, last: u32, ups: Vec<(String, String)> },
}

impl HyprBind {
    /// The Lua registry number behind this bind's action, for binds made by a Lua config.
    pub fn lua_ref(&self) -> Option<u32> {
        let lua = self.dispatcher.starts_with("HL.Dispatcher(") || self.dispatcher.starts_with("function:");
        if lua && !self.arg.is_empty() && self.arg.chars().all(|c| c.is_ascii_digit()) {
            self.arg.parse().ok()
        } else {
            None
        }
    }

    fn dispatcher_name(&self) -> &str {
        self.dispatcher.strip_prefix("HL.Dispatcher(").and_then(|d| d.strip_suffix(')')).unwrap_or(&self.dispatcher)
    }
}

/// A read-only Lua snippet (run with `hyprctl repl`) that reports, for each registry number, what
/// kind of function it is, where it was defined, and its simple captured values. It only looks.
pub fn introspection_script(refs: &[u32]) -> String {
    let ids = refs.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
    format!(
        r#"local ids = {{{ids}}}
local r = debug.getregistry()
local out = {{}}
local function clean(s) return (tostring(s):gsub("%c", " ")) end
for _, id in ipairs(ids) do
  local f = r[id]
  if type(f) == "function" then
    local i = debug.getinfo(f, "Su")
    out[#out + 1] = table.concat({{ "F", id, i.what, clean(i.short_src), i.linedefined, i.lastlinedefined }}, "\t")
    for n = 1, i.nups do
      local name, v = debug.getupvalue(f, n)
      local t = type(v)
      if t == "string" or t == "number" or t == "boolean" then
        out[#out + 1] = table.concat({{ "U", id, clean(name or ""), clean(v) }}, "\t")
      end
    end
  end
end
return table.concat(out, "\n")"#
    )
}

pub fn parse_introspection(out: &str) -> std::collections::HashMap<u32, RefInfo> {
    let mut map: std::collections::HashMap<u32, RefInfo> = std::collections::HashMap::new();
    for line in out.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match f.as_slice() {
            ["F", id, what, src, first, last] => {
                let Ok(id) = id.parse::<u32>() else { continue };
                let info = if *what == "Lua" {
                    RefInfo::Lua { src: src.to_string(), first: first.parse().unwrap_or(0), last: last.parse().unwrap_or(0), ups: Vec::new() }
                } else {
                    RefInfo::Builtin { args: Vec::new() }
                };
                map.insert(id, info);
            }
            ["U", id, name, value] => {
                let Ok(id) = id.parse::<u32>() else { continue };
                match map.get_mut(&id) {
                    Some(RefInfo::Builtin { args }) => args.push(value.to_string()),
                    Some(RefInfo::Lua { ups, .. }) if !name.is_empty() && *name != "_ENV" && !value.trim().is_empty() => ups.push((name.to_string(), value.to_string())),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    map
}

/// `hl.dsp.NAME(ARGS)` calls in a piece of Lua source, in order.
fn dsp_calls(body: &str) -> Vec<(String, String)> {
    let b: Vec<char> = body.chars().collect();
    let pat: Vec<char> = "hl.dsp.".chars().collect();
    let (mut out, mut i) = (Vec::new(), 0);
    while i + pat.len() <= b.len() {
        if b[i..i + pat.len()] != pat[..] {
            i += 1;
            continue;
        }
        let start = i + pat.len();
        let mut j = start;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == '_' || b[j] == '.') {
            j += 1;
        }
        let name: String = b[start..j].iter().collect();
        if b.get(j) == Some(&'(') {
            let (mut depth, mut k, mut quote, mut escaped) = (0i32, j, None::<char>, false);
            while k < b.len() {
                let c = b[k];
                if let Some(q) = quote {
                    if escaped {
                        escaped = false;
                    } else if c == '\\' {
                        escaped = true;
                    } else if c == q {
                        quote = None;
                    }
                } else if c == '"' || c == '\'' {
                    quote = Some(c);
                } else if c == '(' {
                    depth += 1;
                } else if c == ')' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                k += 1;
            }
            if k < b.len() {
                out.push((name, b[j + 1..k].iter().collect::<String>().trim().to_string()));
                i = k;
                continue;
            }
        }
        i = j.max(i + 1);
    }
    out
}

fn unquote(s: &str) -> &str {
    let s = s.trim();
    for q in ['"', '\''] {
        if s.len() >= 2 && s.starts_with(q) && s.ends_with(q) {
            return &s[1..s.len() - 1];
        }
    }
    s
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn shorten(s: String, max: usize) -> String {
    if s.chars().count() <= max {
        s
    } else {
        format!("{}…", s.chars().take(max.saturating_sub(1)).collect::<String>())
    }
}

fn call_text(name: &str, args: &str) -> String {
    match name {
        "exec_cmd" => format!("Run: {}", squash(unquote(args))),
        "global" => format!("Global shortcut {}", squash(unquote(args))),
        _ => format!("{name}({})", squash(args)),
    }
}

fn builtin_text(name: &str, args: &[String]) -> String {
    match (name, args.first()) {
        ("exec_cmd", Some(cmd)) => format!("Run: {}", squash(cmd)),
        ("global", Some(a)) => format!("Global shortcut {a}"),
        (_, None) => name.to_string(),
        (_, Some(_)) => format!("{name} {}", args.join(" ")),
    }
}

/// What a bind does: a sentence a non-programmer can read, and the technical text it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explained {
    pub plain: String,
    pub technical: String,
}

impl Explained {
    fn same(text: String) -> Explained {
        Explained { plain: text.clone(), technical: text }
    }
}

fn lua_explained(src: &str, first: u32, last: u32, ups: &[(String, String)], read: &dyn Fn(&str) -> Option<String>) -> Explained {
    let file = src.rsplit('/').next().unwrap_or(src);
    let body = (first > 0 && last >= first)
        .then(|| read(src))
        .flatten()
        .map(|file| file.lines().skip(first as usize - 1).take((last - first + 1) as usize).collect::<Vec<_>>().join("\n"))
        .unwrap_or_default();
    let calls = if body.is_empty() { Vec::new() } else { dsp_calls(&body) };
    let mut technical = if body.is_empty() {
        format!("Lua function ({file}:{first})")
    } else if calls.is_empty() {
        let code: Vec<&str> = body.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("--")).collect();
        let text = shorten(squash(&code.join(" ")), 110);
        if text.is_empty() { format!("Lua function ({file}:{first})") } else { text }
    } else {
        let more = calls.len().saturating_sub(3);
        let mut text = calls.iter().take(3).map(|(n, a)| call_text(n, a)).collect::<Vec<_>>().join("; ");
        if more > 0 {
            text.push_str(&format!("; and {more} more"));
        }
        shorten(text, 160)
    };
    if !ups.is_empty() {
        let shown: Vec<String> = ups.iter().take(4).map(|(n, v)| format!("{n}={v}")).collect();
        technical.push_str(&format!(" ({})", shown.join(", ")));
    }
    let plain = text::lua(&calls, ups).unwrap_or_else(|| format!("A custom action from your Hyprland config ({file}, line {first})"));
    Explained { plain, technical }
}

/// What a bind does, in words: its description if it has one, else what its action is.
pub fn explain(b: &HyprBind, info: Option<&RefInfo>, read: &dyn Fn(&str) -> Option<String>) -> Explained {
    if !b.description.is_empty() {
        return Explained::same(b.description.clone());
    }
    match info {
        Some(RefInfo::Builtin { args }) => {
            let technical = builtin_text(b.dispatcher_name(), args);
            Explained { plain: text::builtin(b.dispatcher_name(), args).unwrap_or_else(|| technical.clone()), technical }
        }
        Some(RefInfo::Lua { src, first, last, ups }) => lua_explained(src, *first, *last, ups, read),
        None => {
            let technical = b.summary();
            Explained { plain: text::classic(&b.dispatcher, &b.arg).unwrap_or_else(|| technical.clone()), technical }
        }
    }
}

/// A Lua source file, if it is one: an absolute `.lua` path of reasonable size.
pub fn read_lua_source(path: &str) -> Option<String> {
    let p = Path::new(path);
    if !p.is_absolute() || p.extension().and_then(|e| e.to_str()) != Some("lua") {
        return None;
    }
    if std::fs::metadata(p).ok()?.len() > 1_000_000 {
        return None;
    }
    std::fs::read_to_string(p).ok()
}

/// One explanation per bind, in the same order. A single read-only `hyprctl repl` call asks
/// Hyprland about every Lua-made bind; if that fails the plain summaries are used.
pub fn explain_all(runner: &dyn Runner, binds: &[HyprBind], read: &dyn Fn(&str) -> Option<String>) -> Vec<Explained> {
    let mut refs: Vec<u32> = binds.iter().filter_map(HyprBind::lua_ref).collect();
    refs.sort_unstable();
    refs.dedup();
    let info = if refs.is_empty() { Default::default() } else { runner.run("hyprctl", &["repl", &introspection_script(&refs)]).map(|o| parse_introspection(&o)).unwrap_or_default() };
    binds.iter().map(|b| explain(b, b.lua_ref().and_then(|r| info.get(&r)), read)).collect()
}

// --------------------------------------------------------------------- files

pub fn config_dir(home: &Path) -> PathBuf {
    home.join(".config/ideapad-control")
}

pub fn store_path(home: &Path) -> PathBuf {
    config_dir(home).join("keybinds")
}

pub fn lua_path(home: &Path) -> PathBuf {
    config_dir(home).join("hyprland-binds.lua")
}

pub fn load(home: &Path) -> Config {
    std::fs::read_to_string(store_path(home)).map(|t| Config::parse(&t)).unwrap_or_default()
}

fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// Save the list and regenerate the Lua file. Nothing outside `~/.config/ideapad-control` is touched.
pub fn save(home: &Path, config: &Config, all: &[Action], cli: &str, gui: &str) -> std::io::Result<()> {
    write_atomic(&store_path(home), &config.render())?;
    write_atomic(&lua_path(home), &render_lua(config, all, cli, gui))
}

/// Config files in which the setup line may already be present, most likely first.
pub fn setup_candidates(home: &Path) -> Vec<PathBuf> {
    vec![home.join(".config/caelestia/hypr-user.lua"), home.join(".config/hypr/hypr-user.lua"), home.join(".config/hypr/hyprland.lua")]
}

/// The file that already loads the generated binds, if any.
pub fn connected_in(home: &Path) -> Option<PathBuf> {
    setup_candidates(home).into_iter().find(|p| std::fs::read_to_string(p).map(|t| t.lines().any(|l| l.contains(SETUP_MARK) && !l.trim_start().starts_with("--"))).unwrap_or(false))
}

// ------------------------------------------------------------ live apply

/// Make the running Hyprland match the new list without a reload: drop the old combinations that
/// are gone or changed, then load the file (which unbinds and rebinds each current one).
/// An error carries `hyprctl`'s own message (for example when Hyprland is not running); the files
/// are already saved by then, so the caller can report it as "saved, not applied yet".
pub fn apply_live(runner: &dyn Runner, old: &Config, new: &Config, lua_file: &Path) -> Result<(), String> {
    let now = new.all_keys();
    let stale: Vec<&str> = old.all_keys().into_iter().filter(|k| !now.iter().any(|n| n.eq_ignore_ascii_case(k))).collect();
    let mut code = String::new();
    for k in stale {
        let _ = write!(code, "pcall(hl.unbind, {}) ", lua_str(k));
    }
    let _ = write!(code, "dofile({})", lua_str(&lua_file.to_string_lossy()));
    runner.run("hyprctl", &["eval", &code]).map(|_| ())
}

pub fn read_hypr_binds(runner: &dyn Runner) -> Result<Vec<HyprBind>, String> {
    runner.run("hyprctl", &["binds", "-j"]).map(|t| parse_hypr_binds(&t))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn toggle_flips_an_on_off_control_whatever_the_listed_order() {
        assert_eq!(next_value(Step::Toggle, &v(&["on", "off"]), "on").unwrap(), "off");
        assert_eq!(next_value(Step::Toggle, &v(&["on", "off"]), "off").unwrap(), "on");
        assert_eq!(next_value(Step::Toggle, &v(&["off", "on"]), "on").unwrap(), "off");
        assert_eq!(next_value(Step::Toggle, &v(&["off", "on"]), "off").unwrap(), "on");
        assert_eq!(next_value(Step::Toggle, &v(&["on", "off"]), "unknown").unwrap(), "on", "an unreadable state goes to on");
    }

    #[test]
    fn toggle_refuses_controls_with_more_than_two_values() {
        let e = next_value(Step::Toggle, &v(&["power-saver", "balanced", "performance"]), "balanced").unwrap_err();
        assert!(e.contains("not an on/off control") && e.contains("use `cycle`"), "{e}");
        assert!(next_value(Step::Toggle, &v(&["low", "high"]), "low").is_err(), "two values that are not on/off");
    }

    #[test]
    fn cycle_goes_round_and_recovers_from_an_unknown_value() {
        let p = v(&["power-saver", "balanced", "performance"]);
        assert_eq!(next_value(Step::Cycle, &p, "power-saver").unwrap(), "balanced");
        assert_eq!(next_value(Step::Cycle, &p, "performance").unwrap(), "power-saver", "wraps");
        assert_eq!(next_value(Step::Cycle, &p, "weird").unwrap(), "power-saver", "an unknown current value starts over");
        assert!(next_value(Step::Cycle, &[], "x").is_err());
    }

    #[test]
    fn saved_preset_binds_survive_while_the_daemon_is_down() {
        let binds = vec![Bind { action: "preset:Gaming".into(), keys: "SUPER + G".into() }];
        let a = all_actions(&[], &binds);
        assert!(a.iter().any(|a| a.id == "preset:Gaming"));
        let lua = render_lua(&Config::from_binds(binds.clone()), &a, "/x/cli", "/x/gui");
        assert!(lua.contains("/x/cli preset apply Gaming"), "{lua}");
        assert_eq!(all_actions(&["Gaming".into()], &binds).iter().filter(|a| a.id == "preset:Gaming").count(), 1, "no duplicate when the daemon does list it");
    }

    #[test]
    fn keys_are_normalised() {
        assert_eq!(parse_keys("super+f5").unwrap(), "SUPER + F5");
        assert_eq!(parse_keys(" shift + Ctrl + alt + Return ").unwrap(), "CTRL + ALT + SHIFT + Return");
        assert_eq!(parse_keys("win+p").unwrap(), "SUPER + P");
        assert_eq!(parse_keys("super+RETURN").unwrap(), "SUPER + Return");
        assert_eq!(parse_keys("alt+pageup").unwrap(), "ALT + Prior");
        assert_eq!(parse_keys("super+f12").unwrap(), "SUPER + F12");
        assert_eq!(parse_keys("xf86audiomute").unwrap(), "XF86audiomute", "media keys keep their typed tail but the prefix is fixed");
        assert_eq!(parse_keys("super+foo").unwrap(), "SUPER + foo", "an unknown name is passed through for Hyprland to judge");
        assert_eq!(parse_keys("XF86AudioMute").unwrap(), "XF86AudioMute", "media keys need no modifier");
    }

    #[test]
    fn bad_key_combinations_are_refused_with_a_reason() {
        for (input, why) in [
            ("F5", "needs a modifier"),
            ("", "empty part"),
            ("SUPER +", "empty part"),
            ("SUPER", "no key given"),
            ("SUPER + A + B", "only one non-modifier"),
            ("SUPER + SUPER + A", "twice"),
            ("SUPER + \"; os.exit()", "not a key name"),
            ("SUPER + a b", "not a key name"),
            ("CTRL + \\", "not a key name"),
        ] {
            let e = parse_keys(input).unwrap_err();
            assert!(e.contains(why), "{input:?}: {e}");
        }
        assert!(parse_keys(&format!("SUPER + {}", "x".repeat(41))).is_err());
    }

    #[test]
    fn modifier_bits_match_hyprlands() {
        assert_eq!(split_keys("SUPER + CTRL + F5"), (64 | 4, "F5".into()));
        assert_eq!(split_keys("ALT + SHIFT + Return"), (8 | 1, "Return".into()));
        assert_eq!(split_keys("XF86AudioMute"), (0, "XF86AudioMute".into()));
    }

    #[test]
    fn the_catalogue_has_no_conservation_mode_and_includes_presets() {
        let a = actions(&["Gaming".to_string()]);
        assert!(a.iter().all(|a| !a.id.contains("conservation")), "conservation must never be a key press");
        assert!(a.iter().all(|a| match &a.cmd {
            Cmd::Cli(args) => !args.iter().any(|x| x == "conservation" || x == "long-life" || x == "long_life"),
            Cmd::Gui => true,
        }));
        assert!(a.iter().any(|a| a.id == "preset:Gaming" && a.cmd == Cmd::Cli(vec!["preset".into(), "apply".into(), "Gaming".into()])));
        let ids: Vec<&str> = a.iter().map(|a| a.id.as_str()).collect();
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(ids.len(), sorted.len(), "action ids are unique");
        assert!(!a.iter().find(|a| a.id == "window-open").unwrap().hardware);
    }

    #[test]
    fn the_store_round_trips_and_ignores_junk() {
        let b = vec![Bind { action: "profile-cycle".into(), keys: "SUPER + F5".into() }, Bind { action: "preset:A b".into(), keys: "CTRL + ALT + G".into() }];
        assert_eq!(parse_store(&render_store(&b)), b);
        let messy = "no tab here\nprofile-cycle\tsuper+f5\nprofile-cycle\tsuper+f6\nbad\tF5\n\tSUPER+K\nx\u{7}y\tSUPER+K\nok\tSUPER + \"x\n";
        assert_eq!(parse_store(messy), vec![Bind { action: "profile-cycle".into(), keys: "SUPER + F5".into() }], "first wins, unsafe keys and ids are dropped");
    }

    #[test]
    fn binds_replace_in_place_and_refuse_a_duplicate_combination() {
        let a = with_bind(&[], "profile-cycle", "super+f5").unwrap();
        let a = with_bind(&a, "cpu-boost-toggle", "super+f6").unwrap();
        let a = with_bind(&a, "profile-cycle", "super+f7").unwrap();
        assert_eq!(a.iter().find(|b| b.action == "profile-cycle").unwrap().keys, "SUPER + F7");
        assert_eq!(a.len(), 2);
        let e = with_bind(&a, "fn-lock-toggle", "SUPER+F6").unwrap_err();
        assert!(e.contains("already used for cpu-boost-toggle"), "{e}");
        assert!(with_bind(&a, "profile-cycle", "SUPER + F6").is_err(), "moving onto another action's keys is refused too");
        assert!(with_bind(&a, "profile-cycle", "SUPER + F7").is_ok(), "keeping its own keys is fine");
        assert_eq!(without_bind(&a, "profile-cycle").len(), 1);
    }

    #[test]
    fn lua_strings_and_shell_words_are_escaped() {
        assert_eq!(lua_str(r#"a"b\c"#), r#""a\"b\\c""#);
        assert_eq!(lua_str("x\ny\u{1}"), "\"x\\ny\\001\"");
        assert_eq!(shell_quote("plain-word_1.2"), "plain-word_1.2");
        assert_eq!(shell_quote("two words"), "'two words'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("a;rm -rf ~"), "'a;rm -rf ~'");
    }

    #[test]
    fn a_hostile_preset_name_cannot_break_out_of_the_command_or_the_lua_file() {
        let name = r#"x'; os.execute("boom"); --"#;
        let all = actions(&[name.to_string()]);
        let b = vec![Bind { action: format!("preset:{name}"), keys: "SUPER + K".into() }];
        let lua = render_lua(&Config::from_binds(b), &all, "/usr/bin/ideapad-control", "/usr/bin/ideapad-control-gui");
        // The name appears only inside one Lua string literal, escaped, and inside a shell-quoted word.
        let line = lua.lines().find(|l| l.starts_with("  { \"SUPER + K\"")).expect("bind line");
        assert!(line.contains(r#"\"boom\""#), "{line}");
        assert!(line.contains(r"'x'\\''; os.execute"), "{line}");
        assert_eq!(lua.matches("os.execute").count(), 2, "name appears in the command and the description only: {lua}");
        assert!(!lua.lines().any(|l| l.trim_start().starts_with("os.execute")));
    }

    #[test]
    fn the_lua_file_has_one_line_per_known_action_and_the_setup_comment() {
        let all = actions(&[]);
        let b = vec![
            Bind { action: "profile-cycle".into(), keys: "SUPER + F5".into() },
            Bind { action: "window-open".into(), keys: "SUPER + ALT + I".into() },
            Bind { action: "gone-action".into(), keys: "SUPER + F9".into() },
        ];
        let lua = render_lua(&Config::from_binds(b), &all, "/usr/bin/ideapad-control", "/usr/bin/ideapad-control-gui");
        assert!(lua.contains(SETUP_LINE));
        assert!(lua.contains(r#"{ "SUPER + F5", "/usr/bin/ideapad-control cycle profile", "IdeaPad Control: Next power profile" },"#), "{lua}");
        assert!(lua.contains(r#"{ "SUPER + ALT + I", "/usr/bin/ideapad-control-gui", "#));
        assert!(!lua.contains("F9"), "an action that no longer exists is left out");
        assert!(lua.contains("pcall(hl.unbind, b[1])") && lua.contains("hl.dsp.exec_cmd"));
    }

    const JSON: &str = r#"[
      {"locked": false, "mouse": false, "release": true, "modmask": 64, "submap": "", "key": "SUPER_L", "keycode": 0, "description": "", "dispatcher": "HL.Dispatcher(global)", "arg": "caelestia:launcher"},
      {"locked": false, "modmask": 68, "submap": "", "key": "F5", "description": "Reload \"it\"", "dispatcher": "exec", "arg": "foo"},
      {"modmask": 66, "submap": "", "key": "f6", "description": "caps lock is bit 2", "dispatcher": "exec", "arg": "bar"},
      {"modmask": 64, "submap": "resize", "key": "H", "description": "", "dispatcher": "x", "arg": ""},
      {"modmask": 64, "submap": "", "key": "I", "description": "IdeaPad Control: Next power profile", "dispatcher": "exec", "arg": "/usr/bin/ideapad-control cycle profile"}
    ]"#;

    fn hb(description: &str, dispatcher: &str, arg: &str) -> HyprBind {
        HyprBind { modmask: 64, key: "X".into(), description: description.into(), dispatcher: dispatcher.into(), arg: arg.into(), submap: String::new() }
    }

    #[test]
    fn a_bind_is_summarised_in_words() {
        assert_eq!(hb("Lock screen", "exec", "hyprlock").summary(), "Lock screen");
        assert_eq!(hb("", "exec", "kitty").summary(), "exec kitty");
        assert_eq!(hb("", "killactive", "").summary(), "killactive");
        assert_eq!(hb("", "HL.Dispatcher(global)", "caelestia:launcher").summary(), "global caelestia:launcher");
        assert_eq!(hb("", "HL.Dispatcher(exec_cmd)", "237").summary(), "exec_cmd", "a bare number is a Lua function reference");
        assert_eq!(hb("", "workspace", "3").summary(), "workspace 3", "but a number is a real argument for a classic dispatcher");
        assert_eq!(hb("", "HL.Dispatcher(global)", "14").summary(), "global", "and a function id for a Lua one");
        assert_eq!(hb("", "function: 0x55cf806ddfa0", "30").summary(), "Lua function");
    }

    #[test]
    fn hyprctls_json_is_parsed() {
        let b = parse_hypr_binds(JSON);
        assert_eq!(b.len(), 5);
        assert_eq!((b[0].modmask, b[0].key.as_str(), b[0].arg.as_str()), (64, "SUPER_L", "caelestia:launcher"));
        assert_eq!(b[1].description, "Reload \"it\"", "escapes are decoded");
        assert_eq!(b[1].keys_text(), "SUPER + CTRL + F5");
        assert!(b[4].is_ours() && !b[1].is_ours());
        assert!(parse_hypr_binds("").is_empty() && parse_hypr_binds("{}").is_empty() && parse_hypr_binds("[1,2]").is_empty());
        assert!(parse_hypr_binds(r#"[{"a": {"nested": 1}}]"#).is_empty(), "nested objects are not guessed at");
        assert!(parse_hypr_binds(r#"[{"modmask": 1, "key": "unterminated"#).is_empty());
    }

    #[test]
    fn conflicts_ignore_caps_lock_submaps_and_our_own_binds() {
        let b = parse_hypr_binds(JSON);
        assert_eq!(conflicts("SUPER + CTRL + F5", &b).len(), 1);
        assert_eq!(conflicts("SUPER + F6", &b).len(), 1, "modmask 66 is SUPER plus the Caps Lock bit: the caps bit is ignored, and key case does not matter");
        assert_eq!(conflicts("SUPER + SHIFT + F6", &b).len(), 0, "a different set of modifiers is a different combination");
        assert_eq!(conflicts("SUPER + H", &b).len(), 0, "a bind in another submap is not active together");
        assert_eq!(conflicts("SUPER + I", &b).len(), 0, "our own existing bind is not a conflict");
        assert_eq!(conflicts("SUPER + SUPER_L", &b).len(), 1, "that is exactly the launcher's combination");
    }

    struct Fake {
        calls: RefCell<Vec<Vec<String>>>,
        reply: Result<String, String>,
    }
    impl Runner for Fake {
        fn run(&self, program: &str, args: &[&str]) -> Result<String, String> {
            self.calls.borrow_mut().push(std::iter::once(program).chain(args.iter().copied()).map(String::from).collect());
            self.reply.clone()
        }
    }

    #[test]
    fn applying_live_unbinds_what_went_away_then_loads_the_file() {
        let f = Fake { calls: RefCell::new(vec![]), reply: Ok("ok".into()) };
        let old = vec![Bind { action: "a".into(), keys: "SUPER + F5".into() }, Bind { action: "b".into(), keys: "SUPER + F6".into() }];
        let new = vec![Bind { action: "a".into(), keys: "SUPER + F7".into() }, Bind { action: "b".into(), keys: "SUPER + F6".into() }];
        apply_live(&f, &Config::from_binds(old), &Config::from_binds(new), Path::new("/home/u/.config/ideapad-control/hyprland-binds.lua")).unwrap();
        let calls = f.calls.borrow();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0][..2], ["hyprctl".to_string(), "eval".to_string()]);
        assert_eq!(calls[0][2], r#"pcall(hl.unbind, "SUPER + F5") dofile("/home/u/.config/ideapad-control/hyprland-binds.lua")"#);
    }

    #[test]
    fn applying_live_reports_a_refusal() {
        let f = Fake { calls: RefCell::new(vec![]), reply: Err("hyprctl eval: not running".into()) };
        assert!(apply_live(&f, &Config::default(), &Config::default(), Path::new("/x")).unwrap_err().contains("not running"));
    }

    #[test]
    fn files_are_written_atomically_under_the_apps_own_directory_only() {
        let d = crate::testutil::Dir::new();
        let home = d.path();
        let all = actions(&[]);
        let b = with_bind(&[], "profile-cycle", "super+f5").unwrap();
        let b = Config::from_binds(b);
        save(home, &b, &all, "/usr/bin/ideapad-control", "/usr/bin/ideapad-control-gui").unwrap();
        assert_eq!(load(home), b);
        let lua = std::fs::read_to_string(lua_path(home)).unwrap();
        assert!(lua.contains("SUPER + F5"));
        assert!(!config_dir(home).join("keybinds.tmp").exists() && !config_dir(home).join("hyprland-binds.tmp").exists());
        let mut seen: Vec<String> = std::fs::read_dir(home).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        seen.sort();
        assert_eq!(seen, vec![".config"], "nothing else is created in the home directory");
        assert_eq!(std::fs::read_dir(home.join(".config")).unwrap().count(), 1);
    }

    #[test]
    fn the_setup_line_is_found_only_when_it_is_active() {
        let d = crate::testutil::Dir::new();
        let home = d.path();
        assert!(connected_in(home).is_none());
        let f = home.join(".config/caelestia/hypr-user.lua");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, format!("hl.bind(\"X\")\n-- {SETUP_LINE}\n")).unwrap();
        assert!(connected_in(home).is_none(), "a commented-out line does not count");
        std::fs::write(&f, format!("hl.bind(\"X\")\n{SETUP_LINE}\n")).unwrap();
        assert_eq!(connected_in(home).as_deref(), Some(f.as_path()));
    }

    // ------------------------------------------------- custom binds and overrides

    fn custom(keys: &str, label: &str, command: &str) -> Custom {
        Custom::new(keys, label, command, "").unwrap()
    }

    #[test]
    fn a_custom_bind_is_checked_and_tidied() {
        let c = Custom::new(" super+k ", "  WhatRust ", "  whatrust  ", "Run: old").unwrap();
        assert_eq!((c.keys.as_str(), c.label.as_str(), c.command.as_str(), c.replaces.as_str()), ("SUPER + K", "WhatRust", "whatrust", "Run: old"));
        assert!(!c.is_disable());
        let d = Custom::new("SUPER + W", "", "", "Run: brave").unwrap();
        assert!(d.is_disable() && d.label == "Disabled SUPER + W");
        assert_eq!(Custom::new("SUPER + K", "", "app2unit -- firefox --new-window", "").unwrap().label, "app2unit -- firefox --new-window");
        for (keys, label, command, why) in [
            ("K", "x", "y", "needs a modifier"),
            ("SUPER + K", "x", "a\nb", "line breaks"),
            ("SUPER + K", "a\tb", "y", "control characters"),
            ("SUPER + K", &"n".repeat(61), "y", "too long"),
            ("SUPER + K", "x", &"c".repeat(501), "too long"),
        ] {
            let e = Custom::new(keys, label, command, "").unwrap_err();
            assert!(e.contains(why), "{keys:?} {label:?}: {e}");
        }
    }

    #[test]
    fn the_config_round_trips_and_a_hand_edited_file_cannot_do_harm() {
        let cfg = Config {
            binds: vec![Bind { action: "profile-cycle".into(), keys: "SUPER + F5".into() }],
            customs: vec![Custom::new("SUPER + K", "WhatRust", "whatrust --minimized", "").unwrap(), Custom::new("SUPER + W", "", "", "Run: brave").unwrap()],
        };
        assert_eq!(Config::parse(&cfg.render()), cfg);
        let messy = "custom\tSUPER + K\tA\tcmd\t\n\
                     custom\tsuper+k\tB\tother\t\n\
                     custom\tnokey\tC\tcmd\t\n\
                     custom\tSUPER + L\tD\t\t\n\
                     custom\tSUPER + M\tE\n\
                     disable\tSUPER + N\tF\tnote\n\
                     disable\tSUPER + K\tG\t\n\
                     profile-cycle\tSUPER + N\n\
                     custom\tSUPER + O\tH\tx\u{7}y\t\n\
                     junk\n";
        let c = Config::parse(messy);
        let keys: Vec<&str> = c.all_keys();
        assert_eq!(keys, vec!["SUPER + K", "SUPER + N"], "duplicates, bad keys, empty commands and control characters are dropped: {c:?}");
        assert!(c.customs[1].is_disable());
        assert!(c.binds.is_empty(), "profile-cycle on an already used combination is dropped too");
    }

    #[test]
    fn combinations_cannot_be_claimed_twice_but_a_custom_bind_can_be_edited() {
        let cfg = Config::default().with_action("profile-cycle", "SUPER + F5").unwrap().with_custom(custom("SUPER + K", "WhatRust", "whatrust"), None).unwrap();
        assert!(cfg.with_custom(custom("SUPER + F5", "x", "y"), None).unwrap_err().contains("already used for profile-cycle"));
        assert!(cfg.with_custom(custom("super+k", "x", "y"), None).unwrap_err().contains("already used for \"WhatRust\""));
        assert!(cfg.with_action("cpu-boost-toggle", "SUPER + K").unwrap_err().contains("WhatRust"));
        let moved = cfg.with_custom(custom("SUPER + J", "WhatRust", "whatrust"), Some("SUPER + K")).unwrap();
        assert_eq!(moved.customs.len(), 1);
        assert_eq!(moved.customs[0].keys, "SUPER + J", "editing replaces the old entry");
        let same = cfg.with_custom(custom("SUPER + K", "WhatRust 2", "whatrust2"), Some("SUPER + K")).unwrap();
        assert_eq!(same.customs[0].label, "WhatRust 2", "editing in place keeps its own keys");
        assert_eq!(cfg.without_custom("super + k").customs.len(), 0);
        assert_eq!(cfg.without_action("profile-cycle").binds.len(), 0);
        assert!(Config::default().is_empty() && !cfg.is_empty());
    }

    #[test]
    fn the_lua_file_binds_customs_and_only_unbinds_a_disabled_key() {
        let all = actions(&[]);
        let cfg = Config {
            binds: vec![Bind { action: "profile-cycle".into(), keys: "SUPER + F5".into() }],
            customs: vec![custom("SUPER + K", "WhatRust", "whatrust --x 'a b'"), Custom::new("SUPER + W", "", "", "").unwrap()],
        };
        let lua = render_lua(&cfg, &all, "/usr/bin/ideapad-control", "/usr/bin/ideapad-control-gui");
        assert!(lua.contains(r#"{ "SUPER + K", "whatrust --x 'a b'", "IdeaPad Control: WhatRust" },"#), "{lua}");
        assert!(lua.contains(r#"{ "SUPER + W", false, "IdeaPad Control: Disabled SUPER + W" },"#), "{lua}");
        assert!(lua.contains("if b[2] then"), "a false command is never bound");
        // Our own marker is on every entry, so the list shows them as managed by this app.
        assert_eq!(lua.matches("IdeaPad Control: ").count(), 3);
    }

    #[test]
    fn a_hostile_command_stays_inside_its_lua_string() {
        let all = actions(&[]);
        let evil = r#"x"); os.execute("boom"); ("#;
        let cfg = Config { binds: vec![], customs: vec![custom("SUPER + K", "n", evil)] };
        let lua = render_lua(&cfg, &all, "/c", "/g");
        let line = lua.lines().find(|l| l.starts_with("  { \"SUPER + K\"")).unwrap();
        assert!(line.contains(r#"x\"); os.execute(\"boom\"); ("#), "{line}");
        assert!(!lua.lines().any(|l| l.trim_start().starts_with("os.execute")));
    }

    #[test]
    fn going_live_unbinds_every_combination_that_left_the_config() {
        let f = Fake { calls: RefCell::new(vec![]), reply: Ok("ok".into()) };
        let old = Config { binds: vec![], customs: vec![custom("SUPER + K", "a", "x"), Custom::new("SUPER + W", "", "", "").unwrap()] };
        let new = Config { binds: vec![], customs: vec![custom("SUPER + K", "a", "y")] };
        apply_live(&f, &old, &new, Path::new("/h/l.lua")).unwrap();
        assert_eq!(f.calls.borrow()[0][2], r#"pcall(hl.unbind, "SUPER + W") dofile("/h/l.lua")"#, "only the dropped override is unbound");
    }

    // ------------------------------------------------------- explaining binds

    #[test]
    fn registry_numbers_are_only_taken_from_lua_binds() {
        assert_eq!(hb("", "HL.Dispatcher(global)", "14").lua_ref(), Some(14));
        assert_eq!(hb("", "function: 0x55cf806ddfa0", "30").lua_ref(), Some(30));
        assert_eq!(hb("", "workspace", "3").lua_ref(), None, "a classic dispatcher's number is a real argument");
        assert_eq!(hb("", "HL.Dispatcher(exec_cmd)", "").lua_ref(), None);
        assert_eq!(hb("", "HL.Dispatcher(exec_cmd)", "12; boom").lua_ref(), None);
    }

    #[test]
    fn the_introspection_script_only_ever_contains_numbers_from_us() {
        let s = introspection_script(&[14, 30, 33]);
        assert!(s.starts_with("local ids = {14,30,33}\n"));
        assert!(s.contains("debug.getregistry()") && !s.contains("hl.bind") && !s.contains("os.") && !s.contains("io."), "read-only: {s}");
    }

    /// Captured from a real Hyprland 0.57.2 running a Caelestia Lua config.
    const REAL: &str = "F\t14\tC\t[C]\t-1\t-1\nU\t14\t\tcaelestia:launcher\nF\t30\tLua\t/home/u/.config/hypr/hyprland/keybinds.lua\t70\t73\nF\t33\tC\t[C]\t-1\t-1\nU\t33\t\tcaelestia shell -k\n";

    fn source() -> String {
        let mut s = "-- filler\n".repeat(69);
        s.push_str("create_bind(vars.kbRestoreLock, function()\n    hl.dispatch(hl.dsp.exec_cmd(\"caelestia shell -d\"))\n    hl.dispatch(hl.dsp.global(\"caelestia:lock\"))\nend, locked)\n");
        s
    }

    #[test]
    fn real_introspection_output_is_parsed() {
        let m = parse_introspection(REAL);
        assert_eq!(m[&14], RefInfo::Builtin { args: vec!["caelestia:launcher".into()] });
        assert_eq!(m[&33], RefInfo::Builtin { args: vec!["caelestia shell -k".into()] });
        assert_eq!(m[&30], RefInfo::Lua { src: "/home/u/.config/hypr/hyprland/keybinds.lua".into(), first: 70, last: 73, ups: vec![] });
        assert!(parse_introspection("garbage\nF\tx\n").is_empty());
    }

    /// The technical text of an explanation (the original, code-like form).
    fn tech(b: &HyprBind, info: Option<&RefInfo>, read: &dyn Fn(&str) -> Option<String>) -> String {
        explain(b, info, read).technical
    }

    #[test]
    fn binds_are_explained_in_words() {
        let m = parse_introspection(REAL);
        let src = source();
        let read = |p: &str| (p.ends_with("keybinds.lua")).then(|| src.clone());
        assert_eq!(tech(&hb("", "HL.Dispatcher(global)", "14"), m.get(&14), &read), "Global shortcut caelestia:launcher");
        assert_eq!(tech(&hb("", "HL.Dispatcher(exec_cmd)", "33"), m.get(&33), &read), "Run: caelestia shell -k");
        assert_eq!(tech(&hb("", "function: 0x1", "30"), m.get(&30), &read), "Run: caelestia shell -d; Global shortcut caelestia:lock");
        assert_eq!(tech(&hb("My own bind", "HL.Dispatcher(exec_cmd)", "33"), m.get(&33), &read), "My own bind", "a description always wins");
        assert_eq!(tech(&hb("", "exec", "kitty"), None, &read), "exec kitty", "classic binds need no introspection");
        assert_eq!(tech(&hb("", "function: 0x1", "99"), None, &read), "Lua function", "nothing known: say so plainly");
        // The source cannot be read: still say where it is.
        assert_eq!(tech(&hb("", "function: 0x1", "30"), m.get(&30), &|_| None), "Lua function (keybinds.lua:70)");
    }

    #[test]
    fn a_function_that_captured_values_shows_them() {
        let info = RefInfo::Lua { src: "/c/k.lua".into(), first: 2, last: 4, ups: vec![("i".into(), "3".into()), ("key".into(), "3".into())] };
        let src = "x\nfunction()\n  hl.dispatch(hl.dsp.focus({ workspace = i }))\nend\n".to_string();
        let got = tech(&hb("", "function: 0x1", "5"), Some(&info), &|_| Some(src.clone()));
        assert_eq!(got, "focus({ workspace = i }) (i=3, key=3)");
    }

    #[test]
    fn dispatcher_calls_are_found_even_with_parentheses_and_quotes_inside() {
        let calls = dsp_calls(r#"hl.dispatch(hl.dsp.exec_cmd("sh -c 'echo (hi) \"x\"'")) hl.dsp.window.close() hl.dsp.broken("#);
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert_eq!(calls[0], ("exec_cmd".to_string(), r#""sh -c 'echo (hi) \"x\"'""#.to_string()));
        assert_eq!(calls[1], ("window.close".to_string(), String::new()));
        assert_eq!(call_text("window.close", ""), "window.close()");
    }

    #[test]
    fn a_long_function_shows_its_first_calls_and_empty_captures_are_ignored() {
        let m = parse_introspection("F\t5\tLua\t/c/k.lua\t1\t5\nU\t5\trange\t\nU\t5\ti\t1\n");
        assert_eq!(m[&5], RefInfo::Lua { src: "/c/k.lua".into(), first: 1, last: 5, ups: vec![("i".into(), "1".into())] }, "the empty `range` is dropped");
        let src = "function()\n hl.dsp.focus({workspace=1})\n hl.dsp.window.move({workspace=1})\n hl.dsp.layout('a')\n hl.dsp.layout('b')\nend\n".to_string();
        let got = tech(&hb("", "function: 0x1", "5"), m.get(&5), &|_| Some(src.clone()));
        assert_eq!(got, "focus({workspace=1}); window.move({workspace=1}); layout('a'); and 1 more (i=1)");
    }

    #[test]
    fn a_function_whose_lines_are_only_comments_is_still_labelled() {
        let info = RefInfo::Lua { src: "/c/keybinds.lua".into(), first: 1, last: 2, ups: vec![("i".into(), "1".into())] };
        let got = tech(&hb("", "function: 0x1", "5"), Some(&info), &|_| Some("-- nothing\n\n".to_string()));
        assert_eq!(got, "Lua function (keybinds.lua:1) (i=1)");
    }

    #[test]
    fn code_without_dispatcher_calls_is_shown_compactly_and_long_text_is_cut() {
        let info = RefInfo::Lua { src: "/c/k.lua".into(), first: 1, last: 4, ups: vec![] };
        let src = "function()\n  -- a comment\n  local x = compute()   \nend".to_string();
        let got = tech(&hb("", "function: 0x1", "5"), Some(&info), &|_| Some(src.clone()));
        assert_eq!(got, "function() local x = compute() end");
        let long = format!("function()\n{}\nend", "do_something_long() ".repeat(20));
        let info = RefInfo::Lua { src: "/c/k.lua".into(), first: 1, last: 3, ups: vec![] };
        let got = tech(&hb("", "function: 0x1", "5"), Some(&info), &|_| Some(long.clone()));
        assert!(got.chars().count() <= 110 && got.ends_with('…'), "{got}");
    }

    #[test]
    fn explain_all_asks_hyprland_once_for_all_the_lua_binds_and_survives_failure() {
        let binds = vec![hb("", "HL.Dispatcher(global)", "14"), hb("", "exec", "kitty"), hb("", "function: 0x1", "30"), hb("", "HL.Dispatcher(global)", "14")];
        let f = Fake { calls: RefCell::new(vec![]), reply: Ok(REAL.into()) };
        let src = source();
        let out: Vec<String> = explain_all(&f, &binds, &|_| Some(src.clone())).into_iter().map(|e| e.technical).collect();
        assert_eq!(out, vec!["Global shortcut caelestia:launcher", "exec kitty", "Run: caelestia shell -d; Global shortcut caelestia:lock", "Global shortcut caelestia:launcher"]);
        let calls = f.calls.borrow();
        assert_eq!(calls.len(), 1, "one call for everything");
        assert_eq!(calls[0][..2], ["hyprctl".to_string(), "repl".to_string()]);
        assert!(calls[0][2].starts_with("local ids = {14,30}\n"), "numbers once each, sorted");
        let down = Fake { calls: RefCell::new(vec![]), reply: Err("no hyprctl".into()) };
        assert_eq!(explain_all(&down, &binds, &|_| None)[0].technical, "global", "falls back to the plain summary");
        assert!(explain_all(&down, &[hb("", "exec", "x")], &|_| None).len() == 1);
        assert_eq!(down.calls.borrow().len(), 1, "no call at all when there is nothing Lua-made to ask about");
    }

    #[test]
    fn only_real_lua_files_are_read() {
        let d = crate::testutil::Dir::new();
        let ok = d.path().join("k.lua");
        std::fs::write(&ok, "x").unwrap();
        std::fs::write(d.path().join("k.txt"), "x").unwrap();
        assert_eq!(read_lua_source(ok.to_str().unwrap()).as_deref(), Some("x"));
        assert_eq!(read_lua_source(d.path().join("k.txt").to_str().unwrap()), None);
        assert_eq!(read_lua_source("relative/k.lua"), None);
        assert_eq!(read_lua_source("/definitely/missing.lua"), None);
    }

    // ----------------------------------------------------- plain-language text

    #[test]
    fn a_real_caelestia_workspace_bind_reads_as_plain_english_with_the_code_kept_aside() {
        // Calls and captured values exactly as Hyprland reported them for `SUPER + 3`.
        let info = RefInfo::Lua { src: "/c/k.lua".into(), first: 1, last: 5, ups: vec![("i".into(), "3".into()), ("action".into(), "focus".into())] };
        let src = "function()\n hl.dispatch(hl.dsp.window.move({ workspace = z }))\n hl.dispatch(hl.dsp.window.move({ workspace = z, follow = false }))\n hl.dispatch(hl.dsp.focus({ workspace = z }))\nend\n".to_string();
        let e = explain(&hb("", "function: 0x1", "9"), Some(&info), &|_| Some(src.clone()));
        assert_eq!(e.plain, "Go to workspace 3");
        assert!(e.technical.contains("window.move") && e.technical.contains("action=focus"), "{}", e.technical);
    }

    #[test]
    fn real_built_in_binds_read_as_plain_english() {
        let m = parse_introspection(REAL);
        let read = |_: &str| None;
        assert_eq!(explain(&hb("", "HL.Dispatcher(global)", "14"), m.get(&14), &read).plain, "Open the app launcher");
        assert_eq!(explain(&hb("", "HL.Dispatcher(exec_cmd)", "33"), m.get(&33), &read).plain, "Stop the desktop shell (Caelestia)");
        assert_eq!(explain(&hb("", "HL.Dispatcher(exec_cmd)", "33"), m.get(&33), &read).technical, "Run: caelestia shell -k");
        let src = source();
        let s = |p: &str| p.ends_with("keybinds.lua").then(|| src.clone());
        assert_eq!(explain(&hb("", "function: 0x1", "30"), m.get(&30), &s).plain, "Start the desktop shell (Caelestia); Lock the screen");
        assert_eq!(explain(&hb("", "exec", "kitty"), None, &read).plain, "Open the terminal");
        assert_eq!(explain(&hb("", "focus", "+1"), None, &read).plain, "Go to the next workspace");
    }

    #[test]
    fn a_function_we_cannot_translate_is_never_shown_as_code() {
        let info = RefInfo::Lua { src: "/c/my.lua".into(), first: 7, last: 9, ups: vec![] };
        let src = "\n\n\n\n\n\nfunction()\n  do_something_odd(x, y)\nend\n".to_string();
        let e = explain(&hb("", "function: 0x1", "9"), Some(&info), &|_| Some(src.clone()));
        assert_eq!(e.plain, "A custom action from your Hyprland config (my.lua, line 7)");
        assert!(e.technical.contains("do_something_odd"), "the code is still there for whoever wants it: {}", e.technical);
        let unread = explain(&hb("", "function: 0x1", "9"), Some(&info), &|_| None);
        assert_eq!(unread.plain, "A custom action from your Hyprland config (my.lua, line 7)");
    }

    #[test]
    fn your_own_descriptions_and_this_apps_binds_are_left_as_written() {
        let e = explain(&hb("IdeaPad Control: Next power profile", "HL.Dispatcher(exec_cmd)", "5"), None, &|_| None);
        assert_eq!((e.plain.as_str(), e.technical.as_str()), ("IdeaPad Control: Next power profile", "IdeaPad Control: Next power profile"));
    }

    #[test]
    fn an_unrecognised_classic_bind_falls_back_to_the_technical_summary() {
        let e = explain(&hb("", "mystery", ""), None, &|_| None);
        assert_eq!((e.plain.as_str(), e.technical.as_str()), ("mystery", "mystery"));
    }
}
