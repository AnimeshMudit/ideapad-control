mod auto;
mod dbus;
mod history;
mod presets;
mod restore;
mod service;
mod usage;
mod worker;

use dbus::{Auth, Iface, BUS_NAME, OBJECT_PATH};
use service::Service;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;
use ideapad_control_core::control::{extra_controls, ConservationMode, Control, FakeRunner, PowerProfile, SystemRunner};
use ideapad_control_core::history::{HealthPoint, Sample};
use ideapad_control_core::{collect, Sysfs};
use worker::Worker;

const USAGE: &str = "\
ideapad-controld - IdeaPad Control hardware-control daemon

USAGE:
    ideapad-controld                       system bus, real hardware, polkit-gated writes (run as root via systemd)
    ideapad-controld --dev --root <dir> [--state <file>]
                                   SAFE DEVELOPMENT MODE: private session bus, fake sysfs tree under <dir>,
                                   in-memory fake power profile, no polkit. Never WRITES to real hardware
                                   (history still samples the real sensors, read-only). Refuses to run as root.

OPTIONS (both modes):
    --sample-interval <secs>       how often to record sensor history, 1..3600 (default 10)
";

struct Config {
    dev: bool,
    root: Option<PathBuf>,
    state: Option<PathBuf>,
    sample_secs: u64,
}

fn parse_args() -> Result<Config, String> {
    let mut cfg = Config { dev: false, root: None, state: None, sample_secs: 10 };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--dev" => cfg.dev = true,
            "--root" => cfg.root = Some(args.next().ok_or("--root needs a directory")?.into()),
            "--state" => cfg.state = Some(args.next().ok_or("--state needs a file path")?.into()),
            "--sample-interval" => {
                let v = args.next().ok_or("--sample-interval needs a number of seconds")?;
                cfg.sample_secs = v.parse().ok().filter(|n| (1..=3600).contains(n)).ok_or("--sample-interval must be 1..3600")?;
            }
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    if !cfg.dev && cfg.root.is_some() {
        return Err("--root is only allowed with --dev".into());
    }
    if cfg.dev && cfg.root.is_none() {
        return Err("--dev requires --root <dir> so it can never fall back to the real system".into());
    }
    Ok(cfg)
}

fn running_as_root() -> bool {
    std::fs::metadata("/proc/self").map(|m| m.uid() == 0).unwrap_or(true)
}

fn main() -> ExitCode {
    let cfg = match parse_args() {
        Ok(c) => c,
        Err(msg) => {
            if !msg.is_empty() {
                eprintln!("{msg}\n");
            }
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    if cfg.dev && running_as_root() {
        eprintln!("refusing --dev as root: dev mode skips authorisation");
        return ExitCode::from(2);
    }

    match zbus::block_on(run(cfg)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ideapad-controld: {e}");
            ExitCode::from(1)
        }
    }
}

async fn run(cfg: Config) -> Result<(), Box<dyn std::error::Error>> {
    let dev = cfg.dev;
    let root = cfg.root.clone();
    let state = cfg.state.clone().or_else(|| (!dev).then(|| PathBuf::from("/var/lib/ideapad-control/state")));

    // History lives next to the saved settings (so it shares the sandbox's writable state dir).
    let history_dir = state.as_ref().and_then(|p| p.parent().map(|d| d.to_path_buf()));

    let worker = Arc::new(Worker::spawn(move || {
        let (fs, profile): (Sysfs, Box<dyn Control>) = match root {
            Some(r) => (Sysfs::with_root(r), Box::new(PowerProfile::new(Box::new(FakeRunner::new("balanced"))))),
            None => (Sysfs::system(), Box::new(PowerProfile::new(Box::new(SystemRunner)))),
        };
        let mut controls: Vec<Box<dyn Control>> = vec![Box::new(ConservationMode), profile];
        controls.extend(extra_controls());
        Service::new(fs, controls, state)
    }));

    let recorder = Arc::new(history::Recorder::open(history_dir.clone(), unix_now()));
    let usage = Arc::new(usage::Usage::open(history_dir, unix_now(), cfg.sample_secs));
    spawn_sampler(recorder.clone(), usage.clone(), Duration::from_secs(cfg.sample_secs));

    let worker_for_start = worker.clone();
    let auth = if dev { Auth::AllowAll } else { Auth::Polkit };
    let builder = if dev { zbus::connection::Builder::session() } else { zbus::connection::Builder::system() };
    let _conn = builder
        .name(BUS_NAME)
        .serve_at(OBJECT_PATH, Iface { worker, auth, recorder, usage })
        .build()
        .await?;

    // Re-apply saved settings, then start watching the charger, in that order and in the
    // background: the profile service may not be up yet (see restore.rs), and the service must
    // announce itself on the bus first or boot waits on us. The charger watch's first poll acts on
    // the state found at startup (a snapshot left by a crash or reboot is restored or re-applied),
    // later polls only on plug/unplug.
    {
        let worker = worker_for_start;
        std::thread::Builder::new()
            .name("ideapad-controld-restore".into())
            .spawn(move || {
                restore::restore_with_retry(restore::ATTEMPTS, restore::RETRY_EVERY, || worker.call(|s| s.restore()), |l| eprintln!("ideapad-controld: {l}"));
                spawn_charger_watch(worker.clone());
                if !dev {
                    spawn_resume_watch(worker);
                }
            })
            .expect("spawn restore thread");
    }

    eprintln!(
        "ideapad-controld: serving {BUS_NAME} on the {} bus{}",
        if dev { "session" } else { "system" },
        if dev { " (DEV MODE: fake hardware, no polkit)" } else { "" }
    );
    std::future::pending::<()>().await;
    Ok(())
}

/// Re-apply the saved settings after the laptop wakes from sleep. Firmware can reset some of them
/// (charge type, for one), and nothing else would notice. Listens for logind's `PrepareForSleep`
/// signal on the system bus; a `false` payload means the machine has just woken up.
fn spawn_resume_watch(worker: Arc<Worker>) {
    std::thread::Builder::new()
        .name("ideapad-controld-resume".into())
        .spawn(move || {
            if let Err(e) = zbus::block_on(watch_for_resume(worker)) {
                eprintln!("ideapad-controld: resume watch stopped: {e}");
            }
        })
        .expect("spawn resume watch thread");
}

async fn watch_for_resume(worker: Arc<Worker>) -> zbus::Result<()> {
    use futures_lite::StreamExt;
    let conn = zbus::Connection::system().await?;
    let proxy = zbus::Proxy::new(&conn, "org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager").await?;
    let mut signals = proxy.receive_signal("PrepareForSleep").await?;
    while let Some(message) = signals.next().await {
        let Ok(going_to_sleep) = message.body().deserialize::<bool>() else { continue };
        if going_to_sleep {
            continue;
        }
        // Give the hardware a moment to come back before writing to it.
        std::thread::sleep(Duration::from_secs(2));
        eprintln!("ideapad-controld: woke from sleep, re-applying saved settings");
        let Some(results) = worker.call(|s| s.resume()) else { return Ok(()) };
        for (id, r) in results {
            match r {
                Ok(a) if a.changed => eprintln!("ideapad-controld: resume: restored {id}: {} -> {}", a.previous, a.current),
                Ok(_) => {}
                Err(e) => eprintln!("ideapad-controld: resume: could not restore {id}: {e}"),
            }
        }
    }
    Ok(())
}

/// Poll the charger state on the worker thread (a cheap sysfs read) and let auto power mode react.
fn spawn_charger_watch(worker: Arc<Worker>) {
    std::thread::Builder::new()
        .name("ideapad-controld-charger".into())
        .spawn(move || loop {
            match worker.call(|s| s.auto_poll()) {
                Some(log) => log.iter().for_each(|l| eprintln!("ideapad-controld: auto: {l}")),
                None => return, // worker is gone; nothing left to watch
            }
            std::thread::sleep(Duration::from_secs(2));
        })
        .expect("spawn charger watch thread");
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Read the real sensors on a timer and feed the recorder. Reads only; never writes hardware.
fn spawn_sampler(recorder: Arc<history::Recorder>, usage: Arc<usage::Usage>, every: Duration) {
    std::thread::Builder::new()
        .name("ideapad-controld-sampler".into())
        .spawn(move || {
            let fs = Sysfs::system();
            loop {
                let report = collect(&fs);
                let now = unix_now();
                let sample = Sample::from_report(now, &report);
                usage.record(usage::Tick {
                    ts: now,
                    discharging: ideapad_control_core::history::discharging(&report),
                    charging: sample.charging,
                    watts: sample.bat_w,
                    profile: usage::profile_name(&fs.read("/sys/firmware/acpi/platform_profile").unwrap_or_default()),
                });
                recorder.record(sample, HealthPoint::from_report(now, &report));
                std::thread::sleep(every);
            }
        })
        .expect("spawn sampler thread");
}
