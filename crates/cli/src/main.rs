// Rust ignores SIGPIPE, so a plain println! panics when the reader goes away (`... | head`). These
// shadow the std macros for this crate: a closed pipe just ends the program quietly.
macro_rules! println {
    () => { println!("") };
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        if writeln!(std::io::stdout(), $($arg)*).is_err() {
            std::process::exit(0);
        }
    }};
}
macro_rules! print {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        if write!(std::io::stdout(), $($arg)*).is_err() {
            std::process::exit(0);
        }
    }};
}

mod bench;
mod keys;
mod notify;

use ideapad_control_client::{Bus, Client};
use std::process::ExitCode;
use ideapad_control_core::control::{all_controls, find_control};
use ideapad_control_core::{collect, Reading, Sysfs, Value};

const USAGE: &str = "\
ideapad-control - hardware status and validated controls

USAGE:
    ideapad-control status [--json] [--root <dir>]
    ideapad-control report [--root <dir>]
    ideapad-control doctor [--bus system|session]
    ideapad-control toggle <control>          flip an on/off control (also: auto)
    ideapad-control cycle <control>           next value of a control (profile, kbd-backlight, ...)
    ideapad-control keybinds [list|all [text] [--details]|actions|setup|apply|reload]
    ideapad-control keybinds set <action> <keys> [--force]      bind one of this app's actions
    ideapad-control keybinds add <keys> <command> [--name <name>]   run any command on a free key
    ideapad-control keybinds change <keys> <command> [--name <name>]  take over a key Hyprland already uses
    ideapad-control keybinds disable <keys>                     switch off whatever is on that key
    ideapad-control keybinds remove <action or keys>
    ideapad-control controls [--direct] [--bus session] [--root <dir>]
    ideapad-control set <control> <value> [--dry-run] [--direct] [--bus session] [--root <dir>]
    ideapad-control auto [on|off|status] [--bus session]
    ideapad-control saver [on [percent]|off|status] [--bus session]
    ideapad-control bench [--load one|all|fast|compact] [--core N] [--seconds 5..600]
    ideapad-control notify [--bus session]      notify on automatic mode switches (runs until stopped)
    ideapad-control preset [list|apply <name> [--dry-run]|save <name> [control=value ...]|delete <name>] [--bus session]
    ideapad-control insights [--csv] [--bus session]
    ideapad-control history [--window <secs>] [--bus session]

OPTIONS:
    --json         machine-readable output (status)
    --dry-run      show what would change, write nothing (set)
    --root <dir>   use a fake sysfs tree instead of / (always direct, never the daemon)
    --direct       skip the daemon and act on the system directly (needs root to write)
    --bus session  talk to a daemon on the session bus (for `ideapad-controld --dev`)
    -h, --help     show this help

`controls` and `set` go through the ideapad-controld daemon when it is running, which
asks polkit for permission. If it isn't running they fall back to direct mode.
Run `ideapad-control controls` to list controls and their allowed values.

`report` prints what this laptop's kernel exposes (model, drivers, which controls are offered, sensors,
power supplies) as Markdown to paste into an issue. It never includes serial numbers or other
identifiers, and needs neither the daemon nor root.

`doctor` checks why something might not work: that the files are installed, the service runs and
answers, power-profiles-daemon is there, and that the service's sandbox lets it write the files
this laptop's controls use. It changes nothing, needs no root, and exits 1 if something must be
fixed.

`keybinds` manages Hyprland keyboard shortcuts. Your own Hyprland config is never edited: the
shortcuts are kept in ~/.config/ideapad-control and loaded by one line you add yourself (`keybinds
setup` shows it), after your own binds, so they can also take over or switch off a key you already
use (`change`, `disable`; `remove` hands it back at the next Hyprland reload). `keybinds all` lists
every bind Hyprland has and says in plain words what each does (--details adds the technical form).
`set` and `add` refuse a combination
something else already uses (--force takes it over). Keys look like SUPER + F5; pass a command with
flags as one quoted argument.

`preset` works with bundles of settings (needs the daemon). `preset list` shows the built-in ones
and yours; `preset apply Name` applies one with a single authorization, skipping anything this
laptop lacks or that is already set (`--dry-run` shows what it would do). `preset save Name`
stores your current settings under a name; add `control=value` pairs to define one by hand, e.g.
`preset save Gaming profile=performance cpu-boost=on`. Saving under an existing name replaces
it. Built-in presets can't be replaced or deleted.

`insights` summarises usage from the daemon's hourly records (35 days): energy used on battery,
time on battery and plugged in, average draw per power profile, and the time left at the recent
draw. `--csv` prints the hourly rows instead. `history` prints the last `--window` seconds
(60..86400, default 3600) of sensor samples as CSV. Both need the daemon.

`saver` is the battery saver (needs the daemon): on battery, once the charge falls to the level
(5..50 percent, default 20) it switches to Power saver with CPU boost off; plugging in puts your
settings back. Off by default.

`notify` shows a desktop notification each time auto power mode or the battery saver switches. It
runs as you, not root, until stopped; to start it at login:
`systemctl --user enable --now ideapad-control-notify.service`.

`bench` is the clock test: it keeps the chosen cores busy (one core for 30 s by default) and
reports the clocks, temperature and power it saw. It changes no setting.

`auto` is auto power mode (needs the daemon): while the charger is plugged in everything runs at
maximum (performance profile, CPU boost, fast charging); unplugging puts back exactly what was
set before. Conservation mode is never touched. Off by default; `auto on` / `auto off` change it.
";

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let cmd = match args.next() {
        Some(c) if matches!(c.as_str(), "status" | "report" | "doctor" | "controls" | "set" | "toggle" | "cycle" | "keybinds" | "__complete" | "auto" | "saver" | "insights" | "history" | "preset" | "notify" | "bench") => c,
        Some(c) if c == "-h" || c == "--help" => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        None => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Some(other) => {
            eprintln!("unknown command: {other}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    let (mut json, mut dry_run, mut direct, mut root) = (false, false, false, None);
    let (mut csv, mut window, mut force) = (false, 3600u64, false);
    let mut name: Option<String> = None;
    let mut details = false;
    let (mut load, mut core, mut seconds) = (None::<String>, None::<usize>, bench::DEFAULT_SECS);
    let mut bus = Bus::System;
    let mut positional: Vec<String> = Vec::new();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--json" => json = true,
            "--csv" => csv = true,
            "--window" => match args.next().and_then(|v| v.parse::<u64>().ok()) {
                Some(w) => window = w,
                None => {
                    eprintln!("--window needs a number of seconds");
                    return ExitCode::from(2);
                }
            },
            "--load" => match args.next() {
                Some(l) => load = Some(l),
                None => {
                    eprintln!("--load needs one, all, fast or compact");
                    return ExitCode::from(2);
                }
            },
            "--core" => match args.next().and_then(|v| v.trim_start_matches("cpu").parse().ok()) {
                Some(n) => core = Some(n),
                None => {
                    eprintln!("--core needs a processor number");
                    return ExitCode::from(2);
                }
            },
            "--seconds" => match args.next().and_then(|v| v.parse().ok()) {
                Some(n) => seconds = n,
                None => {
                    eprintln!("--seconds needs a number of seconds");
                    return ExitCode::from(2);
                }
            },
            "--dry-run" => dry_run = true,
            "--force" => force = true,
            "--details" => details = true,
            "--name" => match args.next() {
                Some(n) => name = Some(n),
                None => {
                    eprintln!("--name needs a name");
                    return ExitCode::from(2);
                }
            },
            "--direct" => direct = true,
            "--bus" => match args.next().as_deref() {
                Some("session") => bus = Bus::Session,
                Some("system") => bus = Bus::System,
                _ => {
                    eprintln!("--bus must be 'system' or 'session'");
                    return ExitCode::from(2);
                }
            },
            "--root" => match args.next() {
                Some(r) => root = Some(r),
                None => {
                    eprintln!("--root needs a directory");
                    return ExitCode::from(2);
                }
            },
            "-h" | "--help" => {
                print!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            s if s.starts_with('-') => {
                eprintln!("unknown option: {s}\n\n{USAGE}");
                return ExitCode::from(2);
            }
            _ => positional.push(a),
        }
    }

    // A fake --root is always direct: it must never be sent to a real daemon.
    let use_daemon = !direct && root.is_none() && cmd != "status" && cmd != "notify" && cmd != "bench";
    let client = if use_daemon { Client::connect(bus) } else { None };
    let fs = root.map(Sysfs::with_root).unwrap_or_else(Sysfs::system);
    match cmd.as_str() {
        "status" => {
            let report = collect(&fs);
            if json {
                print_json(&report);
            } else {
                print_text(&report);
            }
            ExitCode::SUCCESS
        }
        "report" => {
            let controls: Vec<(String, bool)> = all_controls().iter().map(|c| (c.id().to_string(), c.detect(&fs))).collect();
            print!("{}", ideapad_control_core::compat::compat_report(&fs, &controls));
            ExitCode::SUCCESS
        }
        "doctor" => {
            let daemon = match Client::connect(bus) {
                Some(c) => match c.list() {
                    Ok(_) => ideapad_control_core::doctor::Daemon::Reachable,
                    Err(e) => ideapad_control_core::doctor::Daemon::Unreachable(e),
                },
                None => ideapad_control_core::doctor::Daemon::Unreachable("the daemon is not on the system bus (it is not running, or the D-Bus policy is not loaded)".into()),
            };
            let checks = ideapad_control_core::doctor::diagnose(&fs, &ideapad_control_core::control::SystemRunner, &daemon, &all_controls());
            print!("{}", ideapad_control_core::doctor::render(&checks));
            if ideapad_control_core::doctor::has_failure(&checks) {
                ExitCode::from(1)
            } else {
                ExitCode::SUCCESS
            }
        }
        "toggle" => keys::step(ideapad_control_core::keybinds::Step::Toggle, &fs, client.as_ref(), &positional, dry_run),
        "cycle" => keys::step(ideapad_control_core::keybinds::Step::Cycle, &fs, client.as_ref(), &positional, dry_run),
        "keybinds" => keys::run(client.as_ref(), &positional, force, name.as_deref(), details),
        "__complete" => keys::complete(client.as_ref(), positional.first().map(String::as_str)),
        "auto" => auto_power(client.as_ref(), &positional),
        "saver" => battery_saver(client.as_ref(), &positional),
        "notify" => notify::run(bus),
        "bench" => match bench::parse_load(load.as_deref(), core) {
            Ok(l) => bench::run(&fs, l, seconds),
            Err(e) => {
                eprintln!("{e}");
                ExitCode::from(2)
            }
        },
        "preset" => preset(client.as_ref(), &positional, dry_run),
        "insights" => insights(client.as_ref(), csv),
        "history" => history_csv(client.as_ref(), window),
        "controls" => match &client {
            Some(c) => controls_via_daemon(c),
            None => list_controls(&fs),
        },
        _ => {
            if use_daemon && client.is_none() {
                eprintln!("note: ideapad-controld is not running; acting directly (writes need root)");
            }
            set_control(&fs, client.as_ref(), &positional, dry_run)
        }
    }
}

fn auto_power(client: Option<&Client>, args: &[String]) -> ExitCode {
    let Some(c) = client else {
        return fail_msg("auto power mode needs the ideapad-controld daemon, which is not running");
    };
    let result = match args.first().map(String::as_str) {
        None | Some("status") => c.auto_status(),
        Some("on") => c.auto_set(true),
        Some("off") => c.auto_set(false),
        Some(other) => {
            eprintln!("auto: expected on, off or status, got '{other}'");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok((enabled, plugged, active)) => {
            println!("auto power mode: {}", if enabled { "on" } else { "off" });
            println!("charger:         {}", if plugged { "plugged in" } else { "on battery" });
            println!("maximum applied: {}", if active { "yes (your previous settings are saved and come back on unplug)" } else { "no" });
            ExitCode::SUCCESS
        }
        Err(e) => fail_msg(&e),
    }
}

fn preset(client: Option<&Client>, args: &[String], dry_run: bool) -> ExitCode {
    use ideapad_control_core::presets::{describe, from_current, order_steps};
    let Some(c) = client else {
        return fail_msg("presets need the ideapad-controld daemon, which is not running");
    };
    let list = match c.presets() {
        Ok(l) => l,
        Err(e) => return fail_msg(&e),
    };
    // The name as stored (right capitalisation), for messages; what was typed if there is no such preset.
    let canonical = |typed: &str| -> String {
        list.iter().find(|(n, _, _)| n.to_lowercase() == typed.trim().to_lowercase()).map_or_else(|| typed.trim().to_string(), |p| p.0.clone())
    };
    match args.first().map(String::as_str) {
        None | Some("list") => {
            for (name, builtin, steps) in &list {
                println!("{name}{}", if *builtin { "  (built in)" } else { "" });
                println!("    {}", describe(steps));
            }
            ExitCode::SUCCESS
        }
        Some("apply") if dry_run => {
            let Some(name) = args.get(1) else { return usage_err("preset apply <name> [--dry-run]") };
            let Some((name, _, steps)) = list.iter().find(|(n, _, _)| n.to_lowercase() == name.trim().to_lowercase()) else {
                return fail_msg(&format!("no preset named '{name}' (see `ideapad-control preset list`)"));
            };
            let controls = match c.list() {
                Ok(l) => l,
                Err(e) => return fail_msg(&e),
            };
            println!("dry run, nothing written: {name}");
            let mut todo: Vec<(String, String)> = Vec::new();
            for (id, value) in steps {
                match controls.iter().find(|r| &r.0 == id) {
                    None => println!("  {id}: skipped (not a setting in this version)"),
                    Some(r) if !r.4 => println!("  {id}: skipped (not available on this laptop)"),
                    Some(r) if &r.3 == value => println!("  {id}: already {value}"),
                    Some(_) => todo.push((id.clone(), value.clone())),
                }
            }
            order_steps(&mut todo);
            for (id, value) in &todo {
                let from = controls.iter().find(|r| &r.0 == id).map(|r| r.3.as_str()).unwrap_or("?");
                println!("  {id}: {from} -> {value}");
            }
            ExitCode::SUCCESS
        }
        Some("apply") => {
            let Some(name) = args.get(1) else { return usage_err("preset apply <name> [--dry-run]") };
            match c.preset_apply(name) {
                Ok((changed, skipped, unchanged)) => {
                    for (id, from, to) in &changed {
                        println!("{id}: {from} -> {to}");
                    }
                    for s in &skipped {
                        println!("skipped {s}");
                    }
                    println!("{}: {} changed, {unchanged} already set, {} skipped", canonical(name), changed.len(), skipped.len());
                    ExitCode::SUCCESS
                }
                Err(e) => fail_msg(&e),
            }
        }
        Some("save") => {
            let Some(name) = args.get(1) else { return usage_err("preset save <name> [control=value ...]") };
            let steps: Vec<(String, String)> = if args.len() > 2 {
                let mut v = Vec::new();
                for pair in &args[2..] {
                    let Some((k, val)) = pair.split_once('=') else {
                        eprintln!("preset save: expected control=value, got '{pair}'");
                        return ExitCode::from(2);
                    };
                    v.push((k.to_string(), val.to_string()));
                }
                v
            } else {
                match c.list() {
                    Ok(rows) => from_current(&rows.iter().map(|r| (r.0.clone(), r.3.clone(), r.4)).collect::<Vec<_>>()),
                    Err(e) => return fail_msg(&e),
                }
            };
            match c.preset_save(name, &steps) {
                Ok(()) => {
                    println!("saved '{}': {}", name.trim(), describe(&steps));
                    ExitCode::SUCCESS
                }
                Err(e) => fail_msg(&e),
            }
        }
        Some("delete") => {
            let Some(name) = args.get(1) else { return usage_err("preset delete <name>") };
            match c.preset_delete(name) {
                Ok(()) => {
                    println!("deleted '{}'", canonical(name));
                    ExitCode::SUCCESS
                }
                Err(e) => fail_msg(&e),
            }
        }
        Some(other) => usage_err(&format!("preset: expected list, apply, save or delete, got '{other}'")),
    }
}

fn usage_err(msg: &str) -> ExitCode {
    eprintln!("usage: ideapad-control {msg}");
    ExitCode::from(2)
}

fn insights(client: Option<&Client>, csv: bool) -> ExitCode {
    use ideapad_control_core::history::battery_energy_wh;
    use ideapad_control_core::insights::{by_profile, daily_battery_wh, format_duration, hours_remaining, to_csv, totals, UsageRow, HOUR};
    let Some(c) = client else {
        return fail_msg("insights need the ideapad-controld daemon, which is not running");
    };
    let (tuples, recent_watts) = match c.insights() {
        Ok(r) => r,
        Err(e) => return fail_msg(&e),
    };
    let rows: Vec<UsageRow> = tuples.into_iter().map(Into::into).collect();
    if csv {
        print!("{}", to_csv(&rows));
        return ExitCode::SUCCESS;
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if rows.is_empty() {
        println!("no usage recorded yet: the daemon records it every few seconds; check back in a few minutes");
    }
    let describe = |t: &ideapad_control_core::insights::Totals| {
        let avg = t.average_watts().map_or("n/a".to_string(), |w| format!("{w:.1} W"));
        format!(
            "on battery {:>8}  {:>6.1} Wh  avg {:>7}   plugged in {:>8}  put {:>5.1} Wh into the battery",
            format_duration(t.battery_secs),
            t.battery_wh,
            avg,
            format_duration(t.plugged_secs),
            t.charged_wh
        )
    };
    for (label, secs) in [("Last 24 hours", 24 * HOUR), ("Last 7 days", 7 * 24 * HOUR), ("Last 30 days", 30 * 24 * HOUR)] {
        println!("{label:<14}{}", describe(&totals(&rows, now, secs)));
    }
    println!("\nBy power profile, last 7 days:");
    for (profile, t) in by_profile(&rows, now, 7 * 24 * HOUR) {
        println!("  {profile:<12}{}", describe(&t));
    }
    let daily: Vec<String> = daily_battery_wh(&rows, now, 7).iter().map(|w| format!("{w:.1}")).collect();
    println!("\nEnergy used on battery per day (Wh, oldest first): {}", daily.join("  "));
    let report = collect(&Sysfs::system());
    match battery_energy_wh(&report).and_then(|wh| hours_remaining(wh, recent_watts).map(|h| (wh, h))) {
        Some((wh, h)) => println!("Time left: about {} ({wh:.1} Wh at the recent {recent_watts:.1} W)", format_duration(h * 3600.0)),
        None => println!("Time left: n/a (only estimated while running on battery)"),
    }
    ExitCode::SUCCESS
}

fn history_csv(client: Option<&Client>, window: u64) -> ExitCode {
    let Some(c) = client else {
        return fail_msg("history needs the ideapad-controld daemon, which is not running");
    };
    match c.history(window) {
        Ok(rows) => {
            println!("unix_time,cpu_c,gpu_c,gpu_w,battery_pct,battery_w,charging");
            let n = |v: f64| if v.is_nan() { String::new() } else { format!("{v}") };
            for (ts, cpu, gpu, gpu_w, pct, w, charging) in rows {
                println!("{ts},{},{},{},{},{},{}", n(cpu), n(gpu), n(gpu_w), n(pct), n(w), u8::from(charging));
            }
            ExitCode::SUCCESS
        }
        Err(e) => fail_msg(&e),
    }
}

fn battery_saver(client: Option<&Client>, args: &[String]) -> ExitCode {
    let Some(c) = client else {
        return fail_msg("the battery saver needs the ideapad-controld daemon, which is not running");
    };
    let result = match args.first().map(String::as_str) {
        None | Some("status") => c.saver_status(),
        Some("off") => c.saver_set(false, 0),
        Some("on") => match args.get(1).map(|s| s.trim_end_matches('%').parse::<u8>()) {
            None => c.saver_set(true, 0),
            Some(Ok(p)) => c.saver_set(true, p),
            Some(Err(_)) => {
                eprintln!("saver: the level must be a number of percent (5..50), got '{}'", args[1]);
                return ExitCode::from(2);
            }
        },
        Some(other) => {
            eprintln!("saver: expected on, off or status, got '{other}'");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok((enabled, percent, active)) => {
            println!("battery saver: {}", if enabled { "on" } else { "off" });
            println!("level:         {percent}%");
            println!("applied:       {}", if active { "yes (your previous settings are saved and come back on plug-in)" } else { "no" });
            ExitCode::SUCCESS
        }
        Err(e) => fail_msg(&e),
    }
}

fn print_control(id: &str, desc: &str, allowed: &[String], current: &str) {
    println!("{id:<13} {desc}");
    println!("{:<13} allowed: {}   current: {current}", "", allowed.join(" | "));
}

fn controls_via_daemon(c: &Client) -> ExitCode {
    match c.list() {
        Ok(rows) => {
            for (id, desc, allowed, current, supported) in rows {
                let cur = if supported { current } else { "not supported here".into() };
                print_control(&id, &desc, &allowed, &cur);
            }
            ExitCode::SUCCESS
        }
        Err(e) => fail_msg(&e),
    }
}

fn list_controls(fs: &Sysfs) -> ExitCode {
    for c in all_controls() {
        let state = if c.detect(fs) {
            c.current(fs).unwrap_or_else(|e| format!("unreadable ({e})"))
        } else {
            "not supported here".to_string()
        };
        let allowed: Vec<String> = c.allowed().iter().map(|s| s.to_string()).collect();
        print_control(c.id(), c.describe(), &allowed, &state);
    }
    ExitCode::SUCCESS
}

fn report_applied(id: &str, previous: &str, current: &str, changed: bool, via: &str) -> ExitCode {
    if changed {
        println!("{id}: {previous} -> {current} (verified{via})");
    } else {
        println!("{id}: already {current}, nothing changed");
    }
    ExitCode::SUCCESS
}

fn set_control(fs: &Sysfs, client: Option<&Client>, pos: &[String], dry_run: bool) -> ExitCode {
    let [id, value] = pos else {
        eprintln!("usage: ideapad-control set <control> <value> [--dry-run]\n(see `ideapad-control controls`)");
        return ExitCode::from(2);
    };

    // Through the daemon: it validates, authorises via polkit, applies and verifies.
    if let Some(c) = client {
        if dry_run {
            return match c.plan(id, value) {
                Ok((from, to, via)) => {
                    println!("dry run, nothing written");
                    println!("  {id}: {from} -> {to}");
                    println!("  via: {via}");
                    ExitCode::SUCCESS
                }
                Err(e) => fail_msg(&e),
            };
        }
        return match c.set(id, value) {
            Ok((prev, cur, changed)) => report_applied(id, &prev, &cur, changed, ", via ideapad-controld"),
            Err(e) => fail_msg(&e),
        };
    }

    // Direct mode.
    let Some(c) = find_control(id) else {
        let ids: Vec<_> = all_controls().iter().map(|c| c.id()).collect();
        eprintln!("unknown control '{id}' (available: {})", ids.join(", "));
        return ExitCode::from(2);
    };
    if dry_run {
        return match c.plan(fs, value) {
            Ok(p) => {
                println!("dry run, nothing written");
                println!("  {}: {} -> {}", p.control, p.from, p.to);
                println!("  via: {}", p.via);
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        };
    }
    match c.apply(fs, value) {
        Ok(a) => report_applied(c.id(), &a.previous, &a.current, a.changed, ""),
        Err(e) => fail(e),
    }
}

fn fail_msg(msg: &str) -> ExitCode {
    eprintln!("error: {msg}");
    ExitCode::from(1)
}

fn fail(e: ideapad_control_core::control::Error) -> ExitCode {
    eprintln!("error: {e}");
    ExitCode::from(1)
}

fn fmt_value(v: &Value) -> String {
    match v {
        Value::Text(s) => s.clone(),
        Value::Int(i) => i.to_string(),
        Value::Float { v, unit } => format!("{v:.1} {unit}"),
        Value::Bool(b) => if *b { "on" } else { "off" }.to_string(),
    }
}

fn print_text(report: &[(&'static str, Vec<Reading>)]) {
    for (name, readings) in report {
        println!("\n{name}");
        let w = readings.iter().map(|r| r.label.chars().count()).max().unwrap_or(0);
        for r in readings {
            println!("  {:<w$}  {}", r.label, fmt_value(&r.value), w = w);
        }
    }
    println!();
}

fn json_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn json_value(v: &Value) -> String {
    match v {
        Value::Text(s) => json_str(s),
        Value::Int(i) => i.to_string(),
        Value::Float { v, .. } if v.is_finite() => format!("{v}"),
        Value::Float { .. } => "null".into(),
        Value::Bool(b) => b.to_string(),
    }
}

fn print_json(report: &[(&'static str, Vec<Reading>)]) {
    let mut out = String::from("{");
    for (i, (name, readings)) in report.iter().enumerate() {
        if i > 0 { out.push(','); }
        out.push_str(&format!("{}:[", json_str(name)));
        for (j, r) in readings.iter().enumerate() {
            if j > 0 { out.push(','); }
            let unit = match &r.value { Value::Float { unit, .. } => json_str(unit), _ => "null".into() };
            out.push_str(&format!(
                "{{\"label\":{},\"value\":{},\"unit\":{}}}",
                json_str(&r.label), json_value(&r.value), unit
            ));
        }
        out.push(']');
    }
    out.push('}');
    println!("{out}");
}
