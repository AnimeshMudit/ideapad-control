use ideapad_control_client::{Bus, Client};
use std::process::ExitCode;
use ideapad_control_core::control::{all_controls, find_control};
use ideapad_control_core::{collect, Reading, Sysfs, Value};

const USAGE: &str = "\
ideapad-control - hardware status and validated controls

USAGE:
    ideapad-control status [--json] [--root <dir>]
    ideapad-control controls [--direct] [--bus session] [--root <dir>]
    ideapad-control set <control> <value> [--dry-run] [--direct] [--bus session] [--root <dir>]
    ideapad-control auto [on|off|status] [--bus session]
    ideapad-control saver [on [percent]|off|status] [--bus session]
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

`insights` summarises usage from the daemon's hourly records (35 days): energy used on battery,
time on battery and plugged in, average draw per power profile, and the time left at the recent
draw. `--csv` prints the hourly rows instead. `history` prints the last `--window` seconds
(60..86400, default 3600) of sensor samples as CSV. Both need the daemon.

`saver` is the battery saver (needs the daemon): on battery, once the charge falls to the level
(5..50 percent, default 20) it switches to Power saver with CPU boost off; plugging in puts your
settings back. Off by default.

`auto` is auto power mode (needs the daemon): while the charger is plugged in everything runs at
maximum (performance profile, CPU boost, fast charging); unplugging puts back exactly what was
set before. Conservation mode is never touched. Off by default; `auto on` / `auto off` change it.
";

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let cmd = match args.next() {
        Some(c) if matches!(c.as_str(), "status" | "controls" | "set" | "auto" | "saver" | "insights" | "history") => c,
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
    let (mut csv, mut window) = (false, 3600u64);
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
            "--dry-run" => dry_run = true,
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
    let use_daemon = !direct && root.is_none() && cmd != "status";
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
        "auto" => auto_power(client.as_ref(), &positional),
        "saver" => battery_saver(client.as_ref(), &positional),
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
