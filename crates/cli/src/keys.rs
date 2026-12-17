//! `toggle`, `cycle` and `keybinds`: what a keyboard shortcut runs, and managing the shortcuts.

use super::{fail_msg, set_control, usage_err};
use ideapad_control_client::Client;
use ideapad_control_core::control::{find_control, Runner, SystemRunner};
use ideapad_control_core::keybinds::{self, Config, HyprBind, Step};
use ideapad_control_core::Sysfs;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_absolute())
}

/// The command-line tool and the window as the shortcuts should call them: absolute, so they work
/// from Hyprland's environment whatever its PATH is.
fn program_paths() -> (String, String) {
    let exe = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    let cli = exe.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "ideapad-control".into());
    let gui = exe.as_ref().and_then(|p| p.parent().map(|d| d.join("ideapad-control-gui"))).filter(|p| p.exists()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "ideapad-control-gui".into());
    (cli, gui)
}

fn preset_names(client: Option<&Client>) -> Vec<String> {
    client.and_then(|c| c.presets().ok()).map(|rows| rows.into_iter().map(|r| r.0).collect()).unwrap_or_default()
}

/// `toggle <control>` and `cycle <control>`: work out the next value, then set it like `set` does
/// (through the daemon, with polkit, verified).
pub fn step(step: Step, fs: &Sysfs, client: Option<&Client>, pos: &[String], dry_run: bool) -> ExitCode {
    let word = if step == Step::Toggle { "toggle" } else { "cycle" };
    let [id] = pos else { return usage_err(&format!("{word} <control>")) };

    if id == "auto" && step == Step::Toggle {
        let Some(c) = client else { return fail_msg("auto power mode needs the ideapad-controld daemon, which is not running") };
        return match c.auto_status() {
            Ok((enabled, _, _)) if dry_run => {
                println!("dry run, nothing written\n  auto power mode: {} -> {}", on_off(enabled), on_off(!enabled));
                ExitCode::SUCCESS
            }
            Ok((enabled, _, _)) => match c.auto_set(!enabled) {
                Ok((now, _, _)) => {
                    println!("auto power mode: {}", on_off(now));
                    ExitCode::SUCCESS
                }
                Err(e) => fail_msg(&e),
            },
            Err(e) => fail_msg(&e),
        };
    }

    let (allowed, current) = match client {
        Some(c) => match c.list() {
            Ok(rows) => match rows.into_iter().find(|r| &r.0 == id) {
                Some((_, _, allowed, current, true)) => (allowed, current),
                Some(_) => return fail_msg(&format!("'{id}' is not available on this laptop")),
                None => return fail_msg(&format!("unknown control '{id}'")),
            },
            Err(e) => return fail_msg(&e),
        },
        None => match find_control(id) {
            Some(c) if c.detect(fs) => (c.allowed().iter().map(|s| s.to_string()).collect(), c.current(fs).unwrap_or_default()),
            Some(_) => return fail_msg(&format!("'{id}' is not available on this laptop")),
            None => return fail_msg(&format!("unknown control '{id}'")),
        },
    };
    match keybinds::next_value(step, &allowed, &current) {
        Ok(next) => set_control(fs, client, &[id.clone(), next], dry_run),
        Err(e) => fail_msg(&format!("{id}: {e}")),
    }
}

fn on_off(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

fn print_setup(home: &std::path::Path) {
    match keybinds::connected_in(home) {
        Some(f) => println!("loaded at login by: {}", f.display()),
        None => {
            println!("not loaded at login yet. Add this line to your Hyprland config (for example");
            println!("{}):\n", keybinds::setup_candidates(home).first().map(|p| p.display().to_string()).unwrap_or_default());
            println!("  {}\n", keybinds::SETUP_LINE);
            println!("Until then the shortcuts work in this session only.");
        }
    }
}

/// What each of Hyprland's binds does, in words (one entry per bind, same order).
fn explain(list: &[HyprBind]) -> Vec<keybinds::Explained> {
    keybinds::explain_all(&SystemRunner, list, &keybinds::read_lua_source)
}

pub fn run(client: Option<&Client>, args: &[String], force: bool, name: Option<&str>, details: bool) -> ExitCode {
    let Some(home) = home() else { return fail_msg("HOME is not set to an absolute path") };
    let config = keybinds::load(&home);
    let presets = preset_names(client);
    let all = keybinds::all_actions(&presets, &config.binds);
    let sub = args.first().map(String::as_str).unwrap_or("list");

    match sub {
        "actions" => {
            for a in &all {
                let cmd = match &a.cmd {
                    keybinds::Cmd::Gui => "opens the window".to_string(),
                    keybinds::Cmd::Cli(c) => c.join(" "),
                };
                println!("{:<24} {:<36} {}", a.id, a.label, cmd);
            }
            ExitCode::SUCCESS
        }
        "list" => {
            let hypr = keybinds::read_hypr_binds(&SystemRunner);
            if config.is_empty() {
                println!("no shortcuts yet. Add one with: ideapad-control keybinds set <action> \"SUPER + F5\"");
                println!("(see `ideapad-control keybinds actions` for the actions, or `keybinds add` for any command)");
            }
            let live = |keys: &str, label: &str| match &hypr {
                Ok(h) if h.iter().any(|x| x.is_ours() && x.keys_text().eq_ignore_ascii_case(keys) && x.description.ends_with(label)) => "active now",
                Ok(_) => "saved, not active in this session",
                Err(_) => "saved",
            };
            for b in &config.binds {
                let label = all.iter().find(|a| a.id == b.action).map(|a| a.label.as_str()).unwrap_or("(unknown action)");
                let clash = hypr.as_ref().map(|h| keybinds::conflicts(&b.keys, h).len()).unwrap_or(0);
                println!("{:<26} {:<34} {}{}", b.keys, label, live(&b.keys, label), if clash > 0 { format!("  (also used by {clash} other bind(s))") } else { String::new() });
            }
            for c in &config.customs {
                let what = if c.is_disable() { "(disabled)".to_string() } else { format!("runs: {}", c.command) };
                println!("{:<26} {:<34} {}", c.keys, c.label, what);
                if !c.replaces.is_empty() {
                    println!("{:<26} replaces: {}", "", c.replaces);
                }
            }
            println!();
            print_setup(&home);
            ExitCode::SUCCESS
        }
        "all" => match keybinds::read_hypr_binds(&SystemRunner) {
            Ok(list) => {
                let words = explain(&list);
                let filter = args.get(1).map(|s| s.to_ascii_lowercase());
                // Writing through a handle (not println!) so `| head` ends quietly instead of panicking.
                let mut out = std::io::stdout().lock();
                for (b, what) in list.iter().zip(&words).filter(|(b, w)| filter.as_ref().is_none_or(|f| format!("{} {} {}", b.keys_text(), w.plain, w.technical).to_ascii_lowercase().contains(f))) {
                    if writeln!(out, "{}{:<28} {}", if b.is_ours() { "* " } else { "  " }, b.keys_text(), what.plain).is_err() {
                        return ExitCode::SUCCESS;
                    }
                    if details && what.technical != what.plain && writeln!(out, "  {:<28} ({})", "", what.technical).is_err() {
                        return ExitCode::SUCCESS;
                    }
                }
                let _ = writeln!(out, "\n* = created by IdeaPad Control");
                ExitCode::SUCCESS
            }
            Err(e) => fail_msg(&format!("could not read Hyprland's binds ({e}); is Hyprland running?")),
        },
        "set" => {
            let [_, action, keys] = args else { return usage_err("keybinds set <action> <keys>   (for example: set profile-cycle SUPER+F5)") };
            if !all.iter().any(|a| &a.id == action) {
                return fail_msg(&format!("unknown action '{action}' (see `ideapad-control keybinds actions`)"));
            }
            let new = match config.with_action(action, keys) {
                Ok(n) => n,
                Err(e) => return fail_msg(&e),
            };
            let canonical = new.binds.iter().find(|b| &b.action == action).map(|b| b.keys.clone()).unwrap_or_default();
            if let Some(code) = refuse_conflict(&canonical, force) {
                return code;
            }
            save_and_apply(&home, &config, &new, &all, &format!("{action}: {canonical}"))
        }
        "add" | "change" => {
            let usage = if sub == "add" { "keybinds add <keys> <command> [--name <name>]" } else { "keybinds change <keys> <command> [--name <name>]" };
            let (Some(keys), true) = (args.get(1), args.len() >= 3) else { return usage_err(usage) };
            let command = args[2..].join(" ");
            let canonical = match keybinds::parse_keys(keys) {
                Ok(k) => k,
                Err(e) => return fail_msg(&e),
            };
            let replaces = if sub == "change" { replaced_text(&canonical) } else { String::new() };
            if sub == "add" {
                if let Some(code) = refuse_conflict_hint(&canonical, force, &format!("to replace it, use: ideapad-control keybinds change \"{canonical}\" \"{command}\"")) {
                    return code;
                }
            }
            let editing = config.customs.iter().find(|c| c.keys.eq_ignore_ascii_case(&canonical)).map(|c| c.keys.clone());
            let replaces = if replaces.is_empty() { editing.as_ref().and_then(|k| config.customs.iter().find(|c| &c.keys == k)).map(|c| c.replaces.clone()).unwrap_or_default() } else { replaces };
            let custom = match keybinds::Custom::new(&canonical, name.unwrap_or(""), &command, &replaces) {
                Ok(c) => c,
                Err(e) => return fail_msg(&e),
            };
            let label = custom.label.clone();
            let new = match config.with_custom(custom, editing.as_deref()) {
                Ok(n) => n,
                Err(e) => return fail_msg(&e),
            };
            save_and_apply(&home, &config, &new, &all, &format!("{canonical}: {label} -> {command}"))
        }
        "disable" => {
            let [_, keys] = args else { return usage_err("keybinds disable <keys>") };
            let canonical = match keybinds::parse_keys(keys) {
                Ok(k) => k,
                Err(e) => return fail_msg(&e),
            };
            let replaces = replaced_text(&canonical);
            if replaces.is_empty() {
                return fail_msg(&format!("nothing in Hyprland is bound to {canonical}, so there is nothing to disable"));
            }
            let custom = match keybinds::Custom::new(&canonical, "", "", &replaces) {
                Ok(c) => c,
                Err(e) => return fail_msg(&e),
            };
            let editing = config.customs.iter().find(|c| c.keys.eq_ignore_ascii_case(&canonical)).map(|c| c.keys.clone());
            let new = match config.with_custom(custom, editing.as_deref()) {
                Ok(n) => n,
                Err(e) => return fail_msg(&e),
            };
            save_and_apply(&home, &config, &new, &all, &format!("{canonical}: disabled (was: {replaces})"))
        }
        "remove" => {
            let [_, what] = args else { return usage_err("keybinds remove <action or keys>") };
            // Keys (a custom bind or an override) or an action id.
            let by_keys = keybinds::parse_keys(what).ok().and_then(|k| config.customs.iter().find(|c| c.keys.eq_ignore_ascii_case(&k)).cloned());
            let (new, msg) = if let Some(c) = by_keys {
                let note = if c.replaces.is_empty() { String::new() } else { format!(" (this took over: {}; it returns at the next Hyprland reload, or run: hyprctl reload)", c.replaces) };
                (config.without_custom(&c.keys), format!("{}: removed{note}", c.keys))
            } else if config.binds.iter().any(|b| &b.action == what) {
                (config.without_action(what), format!("{what}: shortcut removed"))
            } else {
                return fail_msg(&format!("no shortcut is set for '{what}'"));
            };
            save_and_apply(&home, &config, &new, &all, &msg)
        }
        "reload" => match SystemRunner.run("hyprctl", &["reload"]) {
            Ok(_) => {
                println!("Hyprland reloaded its config");
                ExitCode::SUCCESS
            }
            Err(e) => fail_msg(&format!("hyprctl reload failed: {e}")),
        },
        "apply" => save_and_apply(&home, &config, &config, &all, ""),
        "setup" => {
            print_setup(&home);
            ExitCode::SUCCESS
        }
        other => usage_err(&format!("keybinds: expected list, all, actions, set, add, change, disable, remove, reload, apply or setup, got '{other}'")),
    }
}

/// What Hyprland currently has on this combination, in words (empty when nothing, or when it is
/// already one of this app's own).
fn replaced_text(canonical: &str) -> String {
    match keybinds::read_hypr_binds(&SystemRunner) {
        Ok(h) => {
            let hit: Vec<HyprBind> = keybinds::conflicts(canonical, &h).into_iter().cloned().collect();
            explain(&hit).into_iter().map(|e| e.plain).collect::<Vec<_>>().join("; ")
        }
        Err(_) => String::new(),
    }
}

fn refuse_conflict(canonical: &str, force: bool) -> Option<ExitCode> {
    refuse_conflict_hint(canonical, force, "pick another combination, or repeat with --force to take it over while this app's binds are loaded")
}

fn refuse_conflict_hint(canonical: &str, force: bool, hint: &str) -> Option<ExitCode> {
    match keybinds::read_hypr_binds(&SystemRunner) {
        Ok(h) => {
            let clashes: Vec<HyprBind> = keybinds::conflicts(canonical, &h).into_iter().cloned().collect();
            if clashes.is_empty() {
                return None;
            }
            for what in explain(&clashes) {
                eprintln!("{canonical} is already used by: {}", what.plain);
            }
            if force {
                None
            } else {
                Some(fail_msg(hint))
            }
        }
        Err(e) => {
            eprintln!("note: could not read Hyprland's binds ({e}), so conflicts were not checked");
            None
        }
    }
}

fn save_and_apply(home: &std::path::Path, old: &Config, new: &Config, all: &[keybinds::Action], message: &str) -> ExitCode {
    let (cli, gui) = program_paths();
    if let Err(e) = keybinds::save(home, new, all, &cli, &gui) {
        return fail_msg(&format!("could not save under {}: {e}", keybinds::config_dir(home).display()));
    }
    if message.is_empty() {
        println!("saved {} shortcut(s)", new.binds.len() + new.customs.len());
    } else {
        println!("{message}");
    }
    match keybinds::apply_live(&SystemRunner, old, new, &keybinds::lua_path(home)) {
        Ok(()) => println!("applied to the running Hyprland"),
        Err(e) => println!("saved, but not applied to the running session ({e}); it loads at your next login"),
    }
    print_setup(home);
    ExitCode::SUCCESS
}

/// Names for shell completion: `__complete actions|controls|presets`.
pub fn complete(client: Option<&Client>, what: Option<&str>) -> ExitCode {
    let names: Vec<String> = match what {
        Some("actions") => {
            let binds = home().map(|h| keybinds::load(&h)).unwrap_or_default();
            keybinds::all_actions(&preset_names(client), &binds.binds).into_iter().map(|a| a.id).collect()
        }
        Some("presets") => preset_names(client),
        Some("controls") => ideapad_control_core::control::all_controls().iter().map(|c| c.id().to_string()).collect(),
        _ => Vec::new(),
    };
    for n in names {
        println!("{n}");
    }
    ExitCode::SUCCESS
}
