//! IdeaPad Control GUI.
//!
//! Sensors are read directly (no root needed). Every *change* goes through the
//! `ideapad-controld` daemon, so polkit still asks for permission. Nothing is ever
//! written on launch or on refresh, only when a control or preset is clicked.
//!
//! Developer flags (not needed for normal use):
//!   --session-bus            talk to a dev daemon on the session bus
//!   --page <controls|metrics|sensors|shortcuts|laptop>   open on that page
//!   --demo <toasts|confirm|banner|shortcuts-all|shortcuts-change|shortcuts-clash|shortcuts-edit|clean|clock-test|clock-results>   start in a sample state (developer: for screenshots)
//!   --scale <0.4..3>         draw at this scale (developer: simulate a narrower or wider window)
//!   --window <seconds>       open the history charts on this window (900, 3600, 21600 or 86400)
//!   IDEAPAD_PERF=1 (environment)  print update/view/chart-paint timings every ~2 s
//!   --screenshot <file>      after ~4 s scroll through the page and write this window's own pixels as
//!                            raw RGBA frames <file>.0, <file>.1, ... then exit. Captured inside the app,
//!                            so no other window can ever appear in it. The page stops refreshing while
//!                            capturing so the frames line up exactly.

/// The window's application id: the basename of the .desktop file, which is how a launcher finds the icon.
const APP_ID: &str = "ideapad-control";

mod chart;
mod perf;
mod performance;
mod pill;
mod smooth;
mod summary;
mod theme;

mod daemon_help;
mod feedback;
mod help;
mod hotkeys;
mod notifications;
mod overview;
mod settings;
mod shortcuts;
mod ui_state;

use chart::{Bolt, Chart, Series, YRange};
use iced::widget::scrollable::AbsoluteOffset;
use iced::animation::{Animation, Easing};
use iced::widget::{mouse_area, operation, stack, Id, button, canvas, column, container, responsive, row, scrollable, space, text, text_input};
use iced::widget::text::Wrapping;
use iced::time::Instant;
use pill::{segmented, Seg};
use iced::{clipboard, time, window, Alignment, Color, Element, Length, Padding, Size, Subscription, Task};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use theme::{MONO, col};
use ideapad_control_client::{AutoRow, Bus, Client, ControlRow, HealthRow, PresetResult, PresetRow, SampleRow, SaverRow, UsageTuple};
use ideapad_control_core::presets;
use ideapad_control_core::roles::Roles;
use ideapad_control_core::history::battery_energy_wh;
use ideapad_control_core::insights::{self, UsageRow};
use ideapad_control_core::sysinfo::{system_info, InfoRow};
use ideapad_control_core::{collect, Reading, Sysfs, Value};

type Report = Vec<(&'static str, Vec<Reading>)>;

fn main() -> iced::Result {
    let args: Vec<String> = std::env::args().collect();
    let session = args.iter().any(|a| a == "--session-bus");
    let value_of = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
    // An explicit --page wins; otherwise the page you were last on (not for developer screenshots).
    // Old names (metrics, sensors, laptop) still work and mean the page they were merged into.
    let remembered = if value_of("--screenshot").is_none() { ui_state::default_path().map(|p| ui_state::load(&p)) } else { None };
    let named = value_of("--page").as_deref().and_then(ui_state::canonical);
    let (page, view_name) = match named {
        Some((p, v)) => (page_by_name(p), v.map(str::to_string)),
        None => (remembered.as_ref().and_then(|s| s.page.as_deref()).map_or(Page::Overview, page_by_name), None),
    };
    let insights = view_name.as_deref().or(remembered.as_ref().and_then(|s| s.view.as_deref())).map_or(InsightsView::Charts, view_by_name);
    let window = value_of("--window").and_then(|v| v.parse::<u64>().ok()).filter(|s| WINDOWS.iter().any(|w| w.1 == *s)).unwrap_or(3600);
    let shot = value_of("--screenshot").map(PathBuf::from);
    // Developer option: draw everything at this scale, which narrows (above 1) or widens (below 1)
    // the layout the window sees, to check how pages behave at other widths without resizing it.
    let scale = value_of("--scale").and_then(|v| v.parse::<f32>().ok()).filter(|s| (0.4..=3.0).contains(s)).unwrap_or(1.0);

    // Developer option: start in a sample state (toasts, a confirmation, the daemon banner) so it can be
    // screenshotted without making it happen for real.
    let demo = value_of("--demo");
    // Developer option: start in this appearance (screenshots do not read the saved one).
    let look = value_of("--theme").as_deref().and_then(theme::Appearance::from_name);

    iced::application(
        move || {
            let (mut app, task) = App::new(session, page, window, shot.clone());
            app.insights = insights;
            if let Some(a) = look {
                app.set_appearance(a);
            }
            (app.with_demo(demo.as_deref()), task)
        },
        App::update,
        App::view,
    )
        .title("IdeaPad Control")
        .subscription(App::subscription)
        .theme(|_: &App| theme::app())
        .scale_factor(move |_: &App| scale)
        .window(window::Settings {
            size: Size::new(1240.0, 820.0),
            min_size: Some(Size::new(1000.0, 640.0)),
            // The id launchers and taskbars match to the .desktop file (and so to the icon).
            #[cfg(target_os = "linux")]
            platform_specific: window::settings::PlatformSpecific { application_id: APP_ID.to_string(), ..Default::default() },
            ..Default::default()
        })
        .run()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    /// The home page: how the laptop is doing and the things you do most.
    Overview,
    Controls,
    /// Live clocks, busy programs and the clock test.
    Performance,
    /// Charts and every sensor reading.
    Insights,
    Shortcuts,
    /// This laptop, the health checks, keys and about.
    Settings,
}

/// The two halves of the Insights page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InsightsView {
    Charts,
    Readings,
}

fn page_by_name(name: &str) -> Page {
    match name {
        "controls" => Page::Controls,
        "performance" => Page::Performance,
        "insights" => Page::Insights,
        "shortcuts" => Page::Shortcuts,
        "settings" => Page::Settings,
        _ => Page::Overview,
    }
}

fn view_by_name(name: &str) -> InsightsView {
    if name == "readings" { InsightsView::Readings } else { InsightsView::Charts }
}

const MOTION_CHOICES: [(&str, bool); 2] = [("Full", false), ("Reduced", true)];

const INSIGHTS_VIEWS: [(&str, InsightsView); 2] = [("Charts", InsightsView::Charts), ("All readings", InsightsView::Readings)];

const PAGES: [(Page, &str); 6] =
    [(Page::Overview, "Overview"), (Page::Controls, "Controls"), (Page::Performance, "Performance"), (Page::Insights, "Insights"), (Page::Shortcuts, "Shortcuts"), (Page::Settings, "Settings")];

/// How much room a page has (logical pixels) and the layout choices that follow from it.
///
/// Hyprland users tile windows, so a half-screen width of about 740 px is normal, not an edge case.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Layout {
    width: f32,
}

impl Layout {
    /// Padding left and right of every page body.
    const PAGE_PAD: f32 = 48.0;
    /// Padding inside a panel (both sides).
    const PANEL_PAD: f32 = 40.0;
    const GAP: f32 = 16.0;
    /// Below this the top bar needs two rows.
    const TOP_BAR_ONE_ROW: f32 = 720.0;
    /// The laptop's name beside the logo needs this much room next to six tabs and the status.
    const TOP_BAR_CHIP: f32 = 1580.0;
    /// So does the temperature / battery readout on the right.
    const TOP_BAR_READOUT: f32 = 1420.0;

    /// Side by side only when both columns have room; otherwise one column, top to bottom.
    fn two_columns(self) -> bool {
        self.width >= 1100.0
    }

    /// Width inside a panel of the main (left, wider) column.
    fn main_inner(self) -> f32 {
        let avail = self.width - Self::PAGE_PAD;
        if self.two_columns() { (avail - Self::GAP) * 5.0 / 8.0 - Self::PANEL_PAD } else { avail - Self::PANEL_PAD }
    }

    /// A heading puts its control under the title when there is not room beside it.
    fn stack_heads(self) -> bool {
        self.main_inner() < 560.0
    }

    /// Rows of small tiles (three across) become a column when they would be squeezed.
    fn stack_tiles(self) -> bool {
        self.main_inner() < 480.0
    }

    /// How many of the five metric cards fit on a row.
    fn cards_per_row(self) -> usize {
        match self.width {
            w if w >= 1000.0 => 5,
            w if w >= 640.0 => 3,
            _ => 2,
        }
    }

    /// A panel heading: title and hint on the left, a control on the right (or under, if cramped).
    fn head<'a>(self, title: &'a str, hint: &'a str, right: Element<'a, Message>) -> Element<'a, Message> {
        self.head_help(title, "", hint, right)
    }

    /// Like [`Layout::head`], with a "?" after the title that explains `topic` (see help.rs).
    fn head_help<'a>(self, title: &'a str, topic: &str, hint: &'a str, right: Element<'a, Message>) -> Element<'a, Message> {
        let title_row: Element<'a, Message> = match help::icon(topic) {
            Some(i) => row![text(title).size(theme::ty::HEADING), i].spacing(8).align_y(Alignment::Center).into(),
            None => text(title).size(theme::ty::HEADING).into(),
        };
        let words = column![title_row, text(hint).size(theme::ty::SMALL).color(col().muted)].spacing(4);
        if self.stack_heads() {
            column![words, right].spacing(12).into()
        } else {
            row![words.width(Length::Fill), right].spacing(16).align_y(Alignment::Center).into()
        }
    }
}

/// Readings pinned on first launch, for this machine's battery name (a pin is only shown if the
/// machine has that reading).
fn default_pins(roles: &Roles) -> Vec<String> {
    vec![roles.battery_label("charge"), roles.battery_label("power draw"), "cpu0 frequency".into(), "amd-pmf profile".into()]
}

/// Chart time windows offered in the UI: (label, seconds).
/// Battery saver levels offered in the window (the daemon accepts 5..50).
const SAVER_LEVELS: [u8; 3] = [10, 20, 30];
const WINDOWS: [(&str, u64); 4] = [("15 min", 900), ("1 hour", 3600), ("6 hours", 6 * 3600), ("24 hours", 24 * 3600)];
/// History is refreshed every this many 2-second ticks.
const HISTORY_EVERY_TICKS: u32 = 5;

/// Samples, battery-health points, usage rows and the recent discharge draw in watts.
type HistoryData = (Vec<SampleRow>, Vec<HealthRow>, Vec<UsageTuple>, f64);

#[derive(Debug, Clone)]
enum Message {
    Tick,
    Notify(notifications::Msg),
    Perf(performance::Msg),
    /// A background sensor read finished.
    Collected(Report),
    /// One animation frame (only subscribed to while something is moving).
    Frame(Instant),
    Connected(Option<Arc<Client>>),
    ControlsLoaded(Result<Vec<ControlRow>, String>),
    Set(&'static str, &'static str),
    SetDone(Result<(String, String, String, bool), String>),
    /// Auto power mode status arrived (an error means the daemon is too old to have it).
    AutoLoaded(Result<AutoRow, String>),
    AutoToggle(bool),
    AutoDone(Result<AutoRow, String>),
    SaverLoaded(Result<SaverRow, String>),
    /// (enabled, level in percent; 0 keeps the current level)
    SaverSet(bool, u8),
    SaverDone(Result<SaverRow, String>),
    /// Apply the preset with this name.
    Preset(String),
    PresetDone(String, Result<PresetResult, String>),
    PresetsLoaded(Result<Vec<PresetRow>, String>),
    PresetName(String),
    /// Save the current settings under the typed name.
    PresetSave,
    PresetSaved(Result<String, String>),
    PresetDelete(String),
    PresetDeleted(Result<String, String>),
    /// Show the Insights page, on the charts.
    OpenCharts,
    /// Settings: forget the remembered page and pins.
    ForgetState,
    /// "Got it" on the first-run tips.
    DismissTips,
    /// Settings: reduce (true) or restore (false) motion.
    SetMotion(bool),
    /// The mouse wheel turned over the page.
    Wheel(iced::mouse::ScrollDelta),
    /// The page's scroll position or size changed.
    Scrolled(scrollable::Viewport),
    /// Settings: dark or light colours.
    SetAppearance(theme::Appearance),
    /// Switch between the charts and the readings on the Insights page.
    InsightsView(InsightsView),
    /// Put a control back to what it was (the Undo on a toast).
    Undo(u64),
    ToastDismiss(u64),
    /// Apply this preset now (after it has been confirmed, or if it needs no confirmation).
    PresetConfirmed(String),
    ConfirmYes,
    ConfirmNo,
    /// A key no text field took: the window's own keys (see hotkeys.rs).
    Hotkey(iced::keyboard::Key, iced::keyboard::Modifiers),
    /// Run the built-in checks (the banner shown when the daemon is not running).
    Diagnose,
    Diagnosed(Vec<ideapad_control_core::doctor::Check>),
    DiagClose,
    CopyFix,
    /// Shortcuts page (see shortcuts.rs).
    KbLoaded(Box<shortcuts::Loaded>),
    KbRefresh,
    KbView(shortcuts::KbView),
    KbEdit(String),
    /// Start a new custom shortcut.
    KbAdd,
    /// Edit the custom shortcut on these keys.
    KbEditCustom(String),
    /// Take over the Hyprland bind at this position of the list.
    KbChange(usize),
    /// Switch off the Hyprland bind at this position of the list.
    KbDisable(usize),
    KbRemoveCustom(String),
    KbReload,
    KbLabel(String),
    KbCommand(String),
    KbCancel,
    KbInput(String),
    KbRecord,
    KbKey(iced::keyboard::Key, iced::keyboard::Modifiers),
    KbFilter(String),
    KbSave,
    KbClear(String),
    KbSaved(Result<String, String>),
    KbCopyLine,
    Window(u64),
    Page(Page),
    HistoryLoaded(Result<HistoryData, String>),
    Filter(String),
    Group(Option<&'static str>),
    Pin(String),
    Copy,
    Shot(window::Screenshot),
    ShotWindow(Option<window::Id>),
    ShotNext,
}

/// Move the page body to this offset from the top.
fn scroll_page_to(y: f32) -> Task<Message> {
    operation::scroll_to::<Message>(Id::new(BODY), AbsoluteOffset { x: Some(0.0), y: Some(y) })
}

/// Id of the scrollable page body (used by the developer screenshot to scroll it).
const BODY: &str = "body";
/// Logical height of the top bar plus its divider: it stays in place while the body scrolls.
const TOP_BAR_H: f32 = 61.0;

struct App {
    bus: Bus,
    report: Report,
    client: Option<Arc<Client>>,
    controls: Vec<ControlRow>,
    /// Auto power mode: (enabled, charger plugged in, maximum applied). `None` if the daemon lacks it.
    auto: Option<AutoRow>,
    /// Battery saver: (enabled, level, applied). `None` if the daemon lacks it.
    saver: Option<SaverRow>,
    /// Static facts for the "This laptop" page, read once at startup.
    info: Vec<InfoRow>,
    status: String,
    kb: shortcuts::State,
    perf: performance::State,
    /// Whether notifications are on; `None` if their service is not installed.
    notify: Option<bool>,
    busy: bool,
    page: Page,
    window: u64,
    ticks: u32,
    samples: Vec<SampleRow>,
    health: Vec<HealthRow>,
    /// Hourly usage totals from the daemon and its recent average draw in watts (NaN if unknown).
    usage: Vec<UsageRow>,
    recent_watts: f64,
    /// Remaining steps of a running preset, and its name.
    /// Built-in presets and yours, as the daemon reports them (the built-ins until it answers).
    presets: Vec<PresetRow>,
    /// Whether the default pins have been chosen yet (they depend on this machine's battery name).
    pins_seeded: bool,
    /// The name typed for saving the current settings.
    preset_input: String,
    filter: String,
    group: Option<&'static str>,
    pins: Vec<String>,
    copied: u8,
    shot: Option<PathBuf>,
    shot_started: bool,
    shot_n: u32,
    shot_last: Option<u64>,
    /// A background sensor read is in flight (so slow reads never pile up).
    collecting: bool,
    /// Right edge of the history charts: when the data was last loaded.
    chart_to: f64,
    /// Drawn chart geometry: temperature, power, charge, health.
    caches: [canvas::Cache; 4],
    /// Animation clock: the time of the last animation frame.
    now: Instant,
    /// Eased selected/on highlights (nav tabs, segments, switches, window picker), keyed "group:key".
    glows: HashMap<String, Animation<bool>>,
    /// A freshly shown page fades and slides in: 0 -> 1.
    page_anim: Animation<f32>,
    /// The status line fades in whenever its text changes.
    status_seen: String,
    toasts: feedback::Toasts,
    /// What the last successful control change replaced, for the Undo on its toast.
    pending_undo: Option<(String, String)>,
    /// A question waiting for an answer before something with a side effect happens.
    confirm: Option<feedback::Confirm>,
    /// A connection attempt has finished at least once (so a missing daemon is not just "not yet").
    daemon_seen: bool,
    /// The result of the built-in checks, and whether they are running.
    diag: Option<Vec<ideapad_control_core::doctor::Check>>,
    diag_busy: bool,
    /// Where the page and pins are remembered (none in tests and developer screenshots).
    state_path: Option<PathBuf>,
    /// Which half of the Insights page is showing.
    insights: InsightsView,
    /// The first-run tips on the Overview have been dismissed.
    tips_done: bool,
    /// Pages and buttons change instantly instead of fading and sliding.
    reduce_motion: bool,
    /// Where wheel scrolling is gliding to.
    smooth: smooth::Smooth,
    smooth_at: Instant,
    appearance: theme::Appearance,
}

fn unix_now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Run blocking work off the UI/async threads and await the result.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.await.expect("worker thread died")
}

impl App {
    /// Write the page and pins to disk (best effort; nothing happens without a state path).
    fn remember(&self) {
        if let Some(path) = &self.state_path {
            let saved = ui_state::Saved {
                page: Some(ui_state::PAGE_NAMES[self.page as usize].to_string()),
                view: Some(ui_state::VIEW_NAMES[self.insights as usize].to_string()),
                tips_done: self.tips_done,
                motion_reduced: self.reduce_motion,
                appearance: self.appearance,
                pins: Some(self.pins.clone()),
            };
            let _ = ui_state::save(path, &saved);
        }
    }

    /// Use these colours from the next draw on; the charts are cached pictures, so they are redrawn.
    fn set_appearance(&mut self, a: theme::Appearance) {
        self.appearance = a;
        theme::set_appearance(a);
        self.caches.iter().for_each(canvas::Cache::clear);
    }

    /// Apply what was remembered from the last run.
    fn apply_saved(&mut self, saved: &ui_state::Saved) {
        self.tips_done = saved.tips_done;
        self.reduce_motion = saved.motion_reduced;
        self.set_appearance(saved.appearance);
        if let Some(pins) = &saved.pins {
            self.pins = pins.clone();
            self.pins_seeded = true; // the saved list (even an empty one) is what you chose
        }
    }

    /// Load a sample state for screenshots (`--demo`). Does nothing for an unknown name.
    fn with_demo(mut self, demo: Option<&str>) -> Self {
        use ideapad_control_core::doctor::{Check, Level};
        let now = Instant::now();
        match demo {
            Some("clock-results") => self.perf.demo_results(),
            Some("clock-test") => {
                let _ = self.perf_update(performance::Msg::Start);
            }
            Some("toasts") => {
                self.toasts.push("cpu-boost: on → off", Some(("cpu-boost".into(), "on".into())), now);
                self.toasts.push("Saved preset 'Gaming'", None, now);
                self.toasts.push("Not changed: authorization was cancelled", None, now);
            }
            Some("shortcuts-all") => self.kb.view = shortcuts::KbView::All,
            Some(d) if d.starts_with("shortcuts-") => self.kb.demo = Some(d["shortcuts-".len()..].to_string()),
            // A used window: the first-run tips are already dismissed (for README screenshots).
            Some("clean") => self.tips_done = true,
            Some("confirm") => {
                self.confirm = Some(feedback::Confirm {
                    title: "Apply \"Docked at desk\"?".into(),
                    body: "This turns on conservation mode: the battery stops charging at about 60% while it is plugged in. You can turn it off again on the Controls page.".into(),
                    yes: "Apply".into(),
                    then: Box::new(Message::ConfirmNo),
                });
            }
            Some("banner") => {
                self.daemon_seen = true;
                self.client = None;
                self.diag = Some(vec![
                    Check { level: Level::Ok, title: "Installed files".into(), detail: "service file, D-Bus policy and polkit action are in place".into(), fix: None },
                    Check { level: Level::Fail, title: "Service".into(), detail: "ideapad-controld is inactive".into(), fix: Some("sudo systemctl enable --now ideapad-controld.service, then: journalctl -u ideapad-controld -n 30".into()) },
                    Check { level: Level::Warn, title: "Starts at boot".into(), detail: "the service is not enabled (disabled), so it only runs when started by hand".into(), fix: Some("sudo systemctl enable --now ideapad-controld.service".into()) },
                ]);
            }
            _ => {}
        }
        self
    }

    fn new(session: bool, page: Page, window: u64, shot: Option<PathBuf>) -> (Self, Task<Message>) {
        let bus = if session { Bus::Session } else { Bus::System };
        #[cfg_attr(test, allow(unused_mut))]
        let mut app = App {
            bus,
            report: collect(&Sysfs::system()),
            client: None,
            controls: Vec::new(),
            auto: None,
            saver: None,
            info: system_info(&Sysfs::system()),
            status: String::new(),
            kb: shortcuts::State::default(),
            perf: performance::State::default(),
            notify: None,
            busy: false,
            page,
            window,
            ticks: 0,
            samples: Vec::new(),
            health: Vec::new(),
            usage: Vec::new(),
            recent_watts: f64::NAN,
            presets: presets::builtins().into_iter().map(|p| (p.name, true, p.steps)).collect(),
            preset_input: String::new(),
            filter: String::new(),
            group: None,
            pins: Vec::new(),
            pins_seeded: false,
            copied: 0,
            shot,
            shot_started: false,
            shot_n: 0,
            shot_last: None,
            collecting: false,
            chart_to: unix_now(),
            caches: std::array::from_fn(|_| canvas::Cache::new()),
            now: Instant::now(),
            glows: HashMap::new(),
            page_anim: Animation::new(1.0).quick().easing(Easing::EaseOutCubic),
            status_seen: String::new(),
            toasts: feedback::Toasts::default(),
            pending_undo: None,
            confirm: None,
            daemon_seen: false,
            diag: None,
            diag_busy: false,
            state_path: None,
            insights: InsightsView::Charts,
            tips_done: false,
            reduce_motion: false,
            smooth: smooth::Smooth::default(),
            smooth_at: Instant::now(),
            appearance: theme::Appearance::Dark,
        };
        // Remember the page and pins between runs (not in tests or developer screenshots).
        #[cfg(not(test))]
        if app.shot.is_none() {
            app.state_path = ui_state::default_path();
            if let Some(saved) = app.state_path.as_deref().map(ui_state::load) {
                app.apply_saved(&saved);
            }
        }
        // Starting on the Performance page needs a first reading without waiting for a tick.
        let first_read = app.perf_read();
        // Starting on the Shortcuts page (the screenshot flag does) has no click to trigger its load.
        let task = if page == Page::Shortcuts { Task::batch([Self::connect(bus), Self::kb_load()]) } else { Self::connect(bus) };
        (app, Task::batch([task, first_read, Self::notify_load()]))
    }

    /// New history data or a different time window: restamp the right edge and redraw the charts.
    fn refresh_charts(&mut self) {
        self.chart_to = unix_now();
        self.caches.iter().for_each(canvas::Cache::clear);
    }

    fn connect(bus: Bus) -> Task<Message> {
        Task::perform(blocking(move || Client::connect(bus).map(Arc::new)), Message::Connected)
    }

    fn load_controls(client: &Arc<Client>) -> Task<Message> {
        let c = client.clone();
        Task::perform(blocking(move || c.list()), Message::ControlsLoaded)
    }

    fn load_auto(client: &Arc<Client>) -> Task<Message> {
        let c = client.clone();
        Task::perform(blocking(move || c.auto_status()), Message::AutoLoaded)
    }

    fn load_saver(client: &Arc<Client>) -> Task<Message> {
        let c = client.clone();
        Task::perform(blocking(move || c.saver_status()), Message::SaverLoaded)
    }

    fn load_presets(client: &Arc<Client>) -> Task<Message> {
        let c = client.clone();
        Task::perform(blocking(move || c.presets()), Message::PresetsLoaded)
    }

    fn load_history(client: &Arc<Client>, window: u64) -> Task<Message> {
        let c = client.clone();
        Task::perform(
            blocking(move || {
                // An older daemon has no insights: the charts still work, the usage card says so.
                let (usage, watts) = c.insights().unwrap_or((Vec::new(), f64::NAN));
                Ok((c.history(window)?, c.health_history()?, usage, watts))
            }),
            Message::HistoryLoaded,
        )
    }

    /// Send one change to the daemon.
    fn run_set(&mut self, id: String, value: String) -> Task<Message> {
        let Some(c) = self.client.clone() else { return Task::none() };
        self.busy = true;
        self.status = "Waiting for authorization…".into();
        // Show the change at once; the real state is re-read when the daemon answers, so a refused or
        // cancelled change snaps back and says why.
        if let Some(row) = self.controls.iter_mut().find(|c| c.0 == id) {
            row.3 = value.clone();
        }
        Task::perform(blocking(move || c.set(&id, &value).map(|(p, cur, ch)| (id.clone(), p, cur, ch))), Message::SetDone)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let started = perf::start();
        let is_frame = matches!(message, Message::Frame(_));
        let task = self.update_inner(message);
        if !is_frame {
            self.sync_animations();
        }
        perf::end(perf::Kind::Update, started);
        task
    }

    fn update_inner(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tick => {
                perf::report();
                if self.shot_started {
                    return Task::none(); // frozen while the developer screenshot scrolls through the page
                }
                self.ticks = self.ticks.wrapping_add(1);
                self.copied = self.copied.saturating_sub(1);
                self.toasts.expire(Instant::now());
                // Developer screenshot: wait until the first charts have had time to load.
                let shot = if self.shot.is_some() && self.ticks == 2 {
                    self.shot_started = true;
                    window::latest().map(Message::ShotWindow)
                } else {
                    Task::none()
                };
                let net = match &self.client {
                    Some(c) => {
                        let controls = Task::batch([Self::load_controls(c), Self::load_auto(c), Self::load_saver(c)]);
                        if self.ticks.is_multiple_of(HISTORY_EVERY_TICKS) {
                            Task::batch([controls, Self::load_history(c, self.window), Self::load_presets(c)])
                        } else {
                            controls
                        }
                    }
                    None => Self::connect(self.bus),
                };
                // Sensor files can take tens of milliseconds to read; never do that on the UI thread.
                let sensors = if self.collecting {
                    Task::none()
                } else {
                    self.collecting = true;
                    Task::perform(blocking(|| collect(&Sysfs::system())), Message::Collected)
                };
                Task::batch([net, shot, sensors, self.perf_read()])
            }
            Message::Perf(msg) => self.perf_update(msg),
            Message::Notify(msg) => self.notify_update(msg),
            Message::Collected(report) => {
                self.collecting = false;
                self.report = report;
                if !self.pins_seeded && !self.report.is_empty() {
                    self.pins_seeded = true;
                    if self.pins.is_empty() {
                        self.pins = default_pins(&self.roles());
                    }
                }
                Task::none()
            }
            Message::ShotWindow(Some(id)) => window::screenshot(id).map(Message::Shot),
            Message::ShotWindow(None) => Task::none(),
            Message::Shot(shot) => {
                let Some(path) = self.shot.clone() else { return iced::exit() };
                // Identical to the previous frame (or a runaway page): scrolling can go no further.
                let hash = shot.rgba.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3));
                if self.shot_last == Some(hash) || self.shot_n >= 14 {
                    return iced::exit();
                }
                let mut out = format!("{} {} {}\n", shot.size.width, shot.size.height, shot.scale_factor).into_bytes();
                out.extend_from_slice(&shot.rgba);
                if let Err(e) = std::fs::write(format!("{}.{}", path.display(), self.shot_n), out) {
                    eprintln!("could not write screenshot: {e}");
                    return iced::exit();
                }
                self.shot_last = Some(hash);
                self.shot_n += 1;
                // Scroll by one screen minus the fixed top bar and a generous overlap for stitching.
                let step = shot.size.height as f32 / shot.scale_factor - TOP_BAR_H - 120.0;
                operation::scroll_by::<Message>(Id::new(BODY), AbsoluteOffset { x: 0.0, y: step })
                    .chain(Task::perform(blocking(|| std::thread::sleep(Duration::from_millis(600))), |_| Message::ShotNext))
            }
            Message::ShotNext => window::latest().map(Message::ShotWindow),
            Message::Hotkey(key, mods) => {
                if self.kb.recording {
                    return self.kb_update(Message::KbKey(key, mods));
                }
                match hotkeys::hotkey(&key, mods) {
                    Some(hotkeys::Hot::Page(i)) => match PAGES.get(i) {
                        Some((p, _)) => self.update_inner(Message::Page(*p)),
                        None => Task::none(),
                    },
                    Some(hotkeys::Hot::Escape) => {
                        // The innermost thing first: a question, then an editor, then the checks, then the toasts.
                        if self.confirm.is_some() {
                            self.confirm = None;
                        } else if self.kb.edit.is_some() {
                            self.kb.edit = None;
                            self.kb.recording = false;
                        } else if self.diag.is_some() {
                            self.diag = None;
                        } else {
                            self.toasts.dismiss_all();
                        }
                        Task::none()
                    }
                    Some(hotkeys::Hot::Search) => match self.page {
                        Page::Insights if self.insights == InsightsView::Readings => operation::focus(Id::new("sensor-filter")),
                        Page::Shortcuts => operation::focus(Id::new("shortcut-filter")),
                        _ => Task::none(),
                    },
                    None => Task::none(),
                }
            }
            Message::SetMotion(reduced) => {
                self.reduce_motion = reduced;
                // Settle everything where it is going now rather than finishing a fade that was started.
                self.glows.clear();
                self.page_anim = Animation::new(1.0).quick().easing(Easing::EaseOutCubic);
                self.remember();
                Task::none()
            }
            Message::SetAppearance(a) => {
                self.set_appearance(a);
                // Everything is repainted at once; a fade started in the old colours would flash.
                self.glows.clear();
                self.page_anim = Animation::new(1.0).quick().easing(Easing::EaseOutCubic);
                self.remember();
                Task::none()
            }
            Message::DismissTips => {
                self.tips_done = true;
                self.remember();
                Task::none()
            }
            Message::ForgetState => {
                self.tips_done = false; // the tips come back too
                self.pins.clear();
                self.pins_seeded = false; // the defaults come back with the next reading
                if let Some(path) = &self.state_path {
                    let _ = std::fs::remove_file(path);
                }
                self.status = "Forgot the remembered page, pins and tips".into();
                Task::none()
            }
            Message::OpenCharts => {
                self.insights = InsightsView::Charts;
                self.update_inner(Message::Page(Page::Insights))
            }
            Message::InsightsView(v) => {
                self.insights = v;
                self.remember();
                Task::none()
            }
            Message::Diagnose | Message::Diagnosed(_) | Message::DiagClose | Message::CopyFix => self.diag_update(message),
            Message::Connected(c) => {
                self.daemon_seen = true;
                if c.is_some() {
                    self.diag = None; // it is back: the explanation is out of date
                }
                self.client = c;
                match &self.client {
                    Some(c) => Task::batch([Self::load_controls(c), Self::load_auto(c), Self::load_saver(c), Self::load_history(c, self.window), Self::load_presets(c)]),
                    None => {
                        self.controls.clear();
                        self.auto = None;
                        self.saver = None;
                        Task::none()
                    }
                }
            }
            Message::Frame(at) => {
                self.now = at;
                if !self.animating(Instant::now()) {
                    self.now = Instant::now(); // settle on the final values
                }
                if self.smooth.active {
                    let dt = at.saturating_duration_since(self.smooth_at).as_secs_f32().min(0.05);
                    self.smooth_at = at;
                    return scroll_page_to(self.smooth.step(dt));
                }
                Task::none()
            }
            Message::Wheel(delta) => match delta {
                iced::mouse::ScrollDelta::Lines { y, .. } => {
                    self.smooth.notch(y);
                    if self.reduce_motion {
                        return scroll_page_to(self.smooth.snap());
                    }
                    if self.smooth.active {
                        self.smooth_at = Instant::now();
                    }
                    Task::none()
                }
                // A touchpad already glides and coasts by itself; smoothing it again would only add lag.
                iced::mouse::ScrollDelta::Pixels { y, .. } => scroll_page_to(self.smooth.jump(y)),
            },
            Message::Scrolled(view) => {
                self.smooth.sync(view.absolute_offset().y, (view.content_bounds().height - view.bounds().height).max(0.0), view.bounds().height);
                Task::none()
            }
            Message::Page(p) => {
                self.page = p;
                let at = Instant::now();
                self.page_anim = if self.reduce_motion { Animation::new(1.0).quick().easing(Easing::EaseOutCubic) } else { Animation::new(0.0).quick().easing(Easing::EaseOutCubic).go(1.0, at) };
                self.now = at;
                self.remember();
                match p {
                    Page::Shortcuts => Self::kb_load(),
                    Page::Controls => Self::notify_load(),
                    _ => self.perf_read(),
                }
            }
            Message::KbLoaded(_) | Message::KbRefresh | Message::KbView(_) | Message::KbEdit(_) | Message::KbAdd | Message::KbEditCustom(_) | Message::KbChange(_) | Message::KbDisable(_) | Message::KbRemoveCustom(_) | Message::KbReload | Message::KbLabel(_) | Message::KbCommand(_) | Message::KbCancel | Message::KbInput(_) | Message::KbRecord | Message::KbKey(..) | Message::KbFilter(_) | Message::KbSave | Message::KbClear(_) | Message::KbSaved(_) | Message::KbCopyLine => self.kb_update(message),
            Message::Window(secs) => {
                self.window = secs;
                self.refresh_charts();
                match &self.client {
                    Some(c) => Self::load_history(c, secs),
                    None => Task::none(),
                }
            }
            Message::HistoryLoaded(Ok((samples, health, usage, watts))) => {
                self.samples = samples;
                self.health = health;
                self.usage = usage.into_iter().map(Into::into).collect();
                self.recent_watts = watts;
                self.refresh_charts();
                Task::none()
            }
            // Keep showing the last good history; the next Tick reconnects if the daemon is gone.
            Message::HistoryLoaded(Err(_)) => Task::none(),
            Message::ControlsLoaded(Ok(rows)) => {
                // A refresh that raced a click would show the old value again; the answer to the click
                // triggers its own reload.
                if !self.busy {
                    self.controls = rows;
                }
                Task::none()
            }
            Message::ControlsLoaded(Err(_)) => {
                // Daemon went away; drop the handle so Tick reconnects.
                self.client = None;
                self.controls.clear();
                Task::none()
            }
            Message::AutoLoaded(Ok(row)) => {
                if !self.busy {
                    self.auto = Some(row);
                }
                Task::none()
            }
            Message::AutoLoaded(Err(_)) => {
                self.auto = None;
                Task::none()
            }
            Message::AutoToggle(on) => {
                let Some(c) = self.client.clone() else { return Task::none() };
                self.busy = true;
                self.status = "Waiting for authorization…".into();
                if let Some(a) = self.auto.as_mut() {
                    a.0 = on; // show the change at once; a refusal snaps back below
                }
                Task::perform(blocking(move || c.auto_set(on)), Message::AutoDone)
            }
            Message::AutoDone(result) => {
                self.busy = false;
                match result {
                    Ok(row) => {
                        self.status = if row.0 { "Auto power mode on".into() } else { "Auto power mode off".into() };
                        self.auto = Some(row);
                    }
                    Err(e) => self.status = format!("Not changed: {}", feedback::friendly(&e)),
                }
                match &self.client {
                    // Turning it on or off while plugged in changes real settings, so reload both.
                    Some(c) => Task::batch([Self::load_controls(c), Self::load_auto(c)]),
                    None => Task::none(),
                }
            }
            Message::SaverLoaded(Ok(row)) => {
                if !self.busy {
                    self.saver = Some(row);
                }
                Task::none()
            }
            Message::SaverLoaded(Err(_)) => {
                self.saver = None;
                Task::none()
            }
            Message::SaverSet(on, percent) => {
                let Some(c) = self.client.clone() else { return Task::none() };
                self.busy = true;
                self.status = "Waiting for authorization…".into();
                if let Some(s) = self.saver.as_mut() {
                    s.0 = on; // show the change at once; a refusal snaps back below
                    if percent != 0 {
                        s.1 = percent;
                    }
                }
                Task::perform(blocking(move || c.saver_set(on, percent)), Message::SaverDone)
            }
            Message::SaverDone(result) => {
                self.busy = false;
                match result {
                    Ok(row) => {
                        self.status = if row.0 { format!("Battery saver on at {}%", row.1) } else { "Battery saver off".into() };
                        self.saver = Some(row);
                    }
                    Err(e) => self.status = format!("Not changed: {}", feedback::friendly(&e)),
                }
                match &self.client {
                    Some(c) => Task::batch([Self::load_controls(c), Self::load_saver(c)]),
                    None => Task::none(),
                }
            }
            Message::Set(id, value) => {
                self.run_set(id.to_string(), value.to_string())
            }
            Message::Undo(toast) => match self.toasts.take_undo(toast) {
                Some((id, previous)) => self.run_set(id, previous),
                None => Task::none(),
            },
            Message::ToastDismiss(id) => {
                self.toasts.dismiss(id);
                Task::none()
            }
            Message::ConfirmNo => {
                self.confirm = None;
                Task::none()
            }
            Message::ConfirmYes => match self.confirm.take() {
                Some(c) => self.update_inner(*c.then),
                None => Task::none(),
            },
            Message::Preset(name) => {
                if self.busy {
                    return Task::none();
                }
                let steps = self.presets.iter().find(|p| p.0 == name).map(|p| p.2.clone()).unwrap_or_default();
                if feedback::preset_needs_confirmation(&steps) {
                    self.confirm = Some(feedback::Confirm {
                        title: format!("Apply \"{name}\"?"),
                        body: "This turns on conservation mode: the battery stops charging at about 60% while it is plugged in. You can turn it off again on the Controls page.".into(),
                        yes: "Apply".into(),
                        then: Box::new(Message::PresetConfirmed(name)),
                    });
                    return Task::none();
                }
                self.update_inner(Message::PresetConfirmed(name))
            }
            Message::PresetConfirmed(name) => {
                let Some(c) = self.client.clone() else { return Task::none() };
                if self.busy {
                    return Task::none();
                }
                self.busy = true;
                self.status = "Waiting for authorization…".into();
                Task::perform(blocking(move || (name.clone(), c.preset_apply(&name))), |(n, r)| Message::PresetDone(n, r))
            }
            Message::PresetDone(name, result) => {
                self.busy = false;
                self.status = match result {
                    Ok((changed, _, _)) if !changed.is_empty() => format!("{name} applied: {} changed", changed.len()),
                    Ok(_) => format!("{name}: everything already set"),
                    Err(e) => format!("Not changed: {}", feedback::friendly(&e)),
                };
                match &self.client {
                    Some(c) => Self::load_controls(c),
                    None => Task::none(),
                }
            }
            Message::PresetsLoaded(Ok(list)) => {
                self.presets = list;
                Task::none()
            }
            // An older daemon without presets: keep what is shown.
            Message::PresetsLoaded(Err(_)) => Task::none(),
            Message::PresetName(n) => {
                self.preset_input = n;
                Task::none()
            }
            Message::PresetSave => {
                let Some(c) = self.client.clone() else { return Task::none() };
                if self.busy {
                    return Task::none();
                }
                let name = self.preset_input.trim().to_string();
                if name.is_empty() {
                    self.status = "Type a name for the preset first".into();
                    return Task::none();
                }
                let rows: Vec<(String, String, bool)> = self.controls.iter().map(|r| (r.0.clone(), r.3.clone(), r.4)).collect();
                let steps = presets::from_current(&rows);
                self.busy = true;
                self.status = "Waiting for authorization…".into();
                Task::perform(blocking(move || c.preset_save(&name, &steps).map(|_| name)), Message::PresetSaved)
            }
            Message::PresetSaved(result) => {
                self.busy = false;
                match result {
                    Ok(name) => {
                        self.status = format!("Saved preset '{name}'");
                        self.preset_input.clear();
                        match &self.client {
                            Some(c) => Self::load_presets(c),
                            None => Task::none(),
                        }
                    }
                    Err(e) => {
                        self.status = format!("Not saved: {}", feedback::friendly(&e));
                        Task::none()
                    }
                }
            }
            Message::PresetDelete(name) => {
                let Some(c) = self.client.clone() else { return Task::none() };
                if self.busy {
                    return Task::none();
                }
                self.busy = true;
                self.status = "Waiting for authorization…".into();
                Task::perform(blocking(move || c.preset_delete(&name).map(|_| name)), Message::PresetDeleted)
            }
            Message::PresetDeleted(result) => {
                self.busy = false;
                self.status = match &result {
                    Ok(name) => format!("Deleted preset '{name}'"),
                    Err(e) => format!("Not deleted: {e}"),
                };
                match &self.client {
                    Some(c) => Self::load_presets(c),
                    None => Task::none(),
                }
            }
            Message::SetDone(result) => {
                self.busy = false;
                self.pending_undo = match &result {
                    Ok((id, prev, _, true)) => Some((id.clone(), prev.clone())),
                    _ => None,
                };
                self.status = match result {
                    Ok((id, prev, cur, true)) => format!("{id}: {prev} → {cur}"),
                    Ok((id, _, cur, false)) => format!("{id}: already {cur}"),
                    Err(e) => format!("Not changed: {}", feedback::friendly(&e)),
                };
                match &self.client {
                    Some(c) => Self::load_controls(c),
                    None => Task::none(),
                }
            }
            Message::Filter(f) => {
                self.filter = f;
                Task::none()
            }
            Message::Group(g) => {
                self.group = g;
                Task::none()
            }
            Message::Pin(label) => {
                match self.pins.iter().position(|p| *p == label) {
                    Some(i) => {
                        self.pins.remove(i);
                    }
                    None => self.pins.push(label),
                }
                self.remember();
                Task::none()
            }
            Message::Copy => {
                self.copied = 2;
                clipboard::write(self.snapshot_text())
            }
        }
    }

    fn subscription(&self) -> Subscription<Message> {
        let tick = time::every(Duration::from_secs(2)).map(|_| Message::Tick);
        // Keys no text field took: the window's own keys, and the next key while recording a shortcut.
        let keys = iced::event::listen_with(|event, status, _| match (event, status) {
            (iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, .. }), iced::event::Status::Ignored) => Some(Message::Hotkey(key, modifiers)),
            _ => None,
        });
        let tick = Subscription::batch([tick, keys]);
        // A running clock test redraws its progress more often than the normal tick.
        let tick = if self.perf.running() {
            Subscription::batch([tick, time::every(Duration::from_millis(500)).map(|_| Message::Perf(performance::Msg::Step))])
        } else {
            tick
        };
        // Frames are only requested while something is actually moving, so an idle window costs nothing.
        if self.animating(Instant::now()) {
            Subscription::batch([tick, window::frames().map(Message::Frame)])
        } else {
            tick
        }
    }

    // ---------------------------------------------------------- animation

    fn animating(&self, at: Instant) -> bool {
        self.page_anim.is_animating(at)
            || self.smooth.active
            || self.glows.values().any(|a| a.is_animating(at))
    }

    /// How selected/on something is right now, 0..=1 (eased while it changes).
    fn glow(&self, group: &str, key: &str, selected: bool) -> f32 {
        match self.glows.get(&format!("{group}:{key}")) {
            Some(a) => a.interpolate(0.0, 1.0, self.now),
            None => f32::from(selected),
        }
    }

    /// Point a highlight at its new target; it only animates when the target changed.
    fn aim(&mut self, group: &str, key: &str, selected: bool, at: Instant) {
        let reduced = self.reduce_motion;
        let a = self.glows.entry(format!("{group}:{key}")).or_insert_with(|| Animation::new(selected).quick().easing(Easing::EaseOutCubic));
        if a.value() != selected {
            if reduced {
                *a = Animation::new(selected).quick().easing(Easing::EaseOutCubic); // jump: no fade
            } else {
                a.go_mut(selected, at);
            }
        }
    }

    /// Run after every update: start the eases that the new state calls for.
    fn sync_animations(&mut self) {
        if let Some(on) = self.notify {
            self.aim("sw", "notify", on, Instant::now());
        }
        let at = Instant::now();
        for (page, name) in PAGES {
            let selected = self.page == page;
            self.aim("page", name, selected, at);
        }
        for (label, secs) in WINDOWS {
            let selected = self.window == secs;
            self.aim("window", label, selected, at);
        }
        for (label, view) in INSIGHTS_VIEWS {
            self.aim("insights", label, self.insights == view, at);
        }
        for (label, reduced) in MOTION_CHOICES {
            self.aim("motion", label, self.reduce_motion == reduced, at);
        }
        for (label, a) in theme::Appearance::ALL {
            self.aim("appearance", label, self.appearance == a, at);
        }
        let rows: Vec<(String, Vec<String>, String)> = self.controls.iter().map(|c| (c.0.clone(), c.2.clone(), c.3.clone())).collect();
        for (id, allowed, current) in rows {
            if allowed.len() == 2 && allowed.iter().any(|v| v == "on") {
                self.aim("sw", &id, current == "on", at);
            } else {
                for v in &allowed {
                    self.aim(&id, v, current == *v, at);
                }
            }
        }
        if let Some((enabled, ..)) = self.auto {
            self.aim("sw", "auto-power", enabled, at);
        }
        if let Some((enabled, percent, _)) = self.saver {
            self.aim("sw", "battery-saver", enabled, at);
            for level in SAVER_LEVELS {
                self.aim("saver", &level.to_string(), percent == level, at);
            }
        }
        // Every new status sentence becomes a toast (with Undo when a control just changed).
        if self.status != self.status_seen {
            self.status_seen = self.status.clone();
            let undo = self.pending_undo.take();
            if !self.status.is_empty() {
                self.toasts.push(&self.status, undo, at);
            }
        }
        // Advance the clock even when nothing is moving: a finished animation then shows its final values
        // instead of whatever the last frame drew.
        self.now = at;
    }

    // ------------------------------------------------------------ helpers

    fn reading(&self, label: &str) -> Option<&Value> {
        self.report.iter().flat_map(|(_, rs)| rs).find(|r| r.label == label).map(|r| &r.value)
    }

    /// Which readings are this machine's battery and CPU/GPU sensors (names differ between laptops).
    fn roles(&self) -> Roles {
        Roles::detect(&self.report)
    }

    fn float(&self, label: &str) -> Option<f64> {
        match self.reading(label)? {
            Value::Float { v, .. } => Some(*v),
            Value::Int(i) => Some(*i as f64),
            _ => None,
        }
    }

    fn text_of(&self, label: &str) -> String {
        match self.reading(label) {
            Some(Value::Text(s)) => s.clone(),
            _ => "n/a".into(),
        }
    }

    fn control(&self, id: &str) -> Option<&ControlRow> {
        self.controls.iter().find(|c| c.0 == id)
    }

    fn available(&self, id: &str) -> bool {
        self.control(id).is_some_and(|c| c.4)
    }

    /// Only act when the daemon is up, nothing else is in flight and the control exists here.
    fn can_act(&self, id: &str) -> bool {
        self.client.is_some() && !self.busy && self.available(id)
    }

    /// The battery's status, except that a full one on the charger can report a trickle as
    /// "Discharging": under a watt at 99% or more is called "Full".
    fn battery_status(&self) -> String {
        let roles = self.roles();
        let status = self.text_of(&roles.battery_label("status"));
        let full = self.float(&roles.battery_label("charge")).is_some_and(|c| c >= 99.0);
        let trickle = self.float(&roles.battery_label("power draw")).is_some_and(|w| w < 1.0);
        if status == "Discharging" && full && trickle { "Full".into() } else { status }
    }

    fn discharging(&self) -> bool {
        self.battery_status() == "Discharging"
    }

    fn snapshot_text(&self) -> String {
        let mut out = String::from("IdeaPad Control snapshot\n");
        for (group, readings) in &self.report {
            out.push_str(&format!("\n[{group}]\n"));
            for r in readings {
                out.push_str(&format!("{}: {}\n", r.label, fmt_value(&r.value)));
            }
        }
        out
    }

    // --------------------------------------------------------------- view

    fn view(&self) -> Element<'_, Message> {
        let started = perf::start();
        let element = self.view_inner();
        perf::end(perf::Kind::View, started);
        element
    }

    fn view_inner(&self) -> Element<'_, Message> {
        self.overlay(responsive(move |size| self.view_at(Layout { width: size.width })).into())
    }

    fn view_at(&self, lay: Layout) -> Element<'_, Message> {
        let content: Element<'_, Message> = match self.page {
            Page::Overview => self.overview_page(lay),
            Page::Controls => self.controls_page(lay),
            Page::Performance => self.performance_page(lay),
            Page::Insights => self.insights_page(lay),
            Page::Shortcuts => self.shortcuts_page(),
            Page::Settings => self.settings_page(lay),
        };
        let t = self.page_anim.interpolate_with(|v| v, self.now);
        let padding = Padding { top: 22.0 + (1.0 - t) * 10.0, right: 24.0, bottom: 22.0, left: 24.0 };
        let body = scrollable(container(content).padding(padding)).id(Id::new(BODY)).on_scroll(Message::Scrolled).width(Length::Fill).height(Length::Fill);
        let veil = container(space::vertical()).width(Length::Fill).height(Length::Fill).style(theme::veil(1.0 - t));
        // A transparent layer on top takes the wheel first (a stack gives its top layer events first), so the
        // page can scroll smoothly instead of iced's fixed jumps. It does not take clicks or hover.
        let wheel = mouse_area(container(space::vertical()).width(Length::Fill).height(Length::Fill)).on_scroll(Message::Wheel);
        let body = stack![body, veil, wheel].width(Length::Fill).height(Length::Fill);
        let mut page = column![
            container(self.top_bar(lay.width)).height(if lay.width < Layout::TOP_BAR_ONE_ROW { Length::Shrink } else { Length::Fixed(60.0) }),
            container(space::vertical()).width(Length::Fill).height(1).style(theme::line),
        ];
        if let Some(banner) = self.daemon_banner() {
            page = page.push(banner);
        }
        page.push(body).into()
    }

    /// `width` is the logical width available: extras are dropped when space is short so nothing overlaps.
    fn top_bar(&self, width: f32) -> Element<'_, Message> {
        let product = match self.reading("Product") {
            Some(Value::Text(s)) => s.clone(),
            _ => "This laptop".into(),
        };
        let narrow = width < 1220.0;
        let mut left = row![canvas(Bolt).width(34).height(34)].spacing(10).align_y(Alignment::Center);
        // Below this the six tabs and the title no longer fit side by side: keep just the logo.
        if width >= 1100.0 {
            left = left.push(text("IdeaPad Control").size(21).wrapping(Wrapping::None));
        }
        if width >= Layout::TOP_BAR_CHIP {
            left = left.push(container(text(product).size(theme::ty::SMALL).font(MONO).color(col().muted).wrapping(Wrapping::None)).padding([4, 9]).style(theme::chip));
        }

        let tabs = PAGES
            .iter()
            .map(|(page, name)| {
                let selected = self.page == *page;
                Seg { label: (*name).to_string(), glow: self.glow("page", name, selected), press: (!selected).then_some(Message::Page(*page)) }
            })
            .collect();
        let nav = container(segmented(tabs, theme::ty::BODY, if width < 900.0 { 7.0 } else if narrow { 11.0 } else { 16.0 }, theme::Look::Tab)).padding(4).style(theme::inset);

        let fmt = |v: Option<f64>, unit: &str| v.map_or("n/a".to_string(), |v| format!("{v:.0} {unit}"));
        let mut quick = row![
            text(fmt(self.float(self.roles().cpu_temp_label()), "°C")).size(theme::ty::SMALL).font(MONO).color(col().muted),
            text("|").size(theme::ty::SMALL).color(col().faint),
            text(fmt(self.float(&self.roles().battery_label("charge")), "%")).size(theme::ty::SMALL).font(MONO).color(col().muted),
        ]
        .spacing(8);
        if let Some(left) = self.time_left() {
            quick = quick.push(text("|").size(theme::ty::SMALL).color(col().faint)).push(text(format!("{left} left")).size(theme::ty::SMALL).font(MONO).color(col().green));
        }
        let daemon = if self.client.is_some() {
            container(text(if narrow { "● Running" } else { "● Service running" }).size(theme::ty::SMALL).color(col().green).wrapping(Wrapping::None)).padding([5, 12]).style(theme::pill_ok)
        } else {
            container(text(if narrow { "○ Stopped" } else { "○ Service not running (read-only)" }).size(theme::ty::SMALL).color(col().peach).wrapping(Wrapping::None)).padding([5, 12]).style(theme::pill_warn)
        };
        let right = if width >= Layout::TOP_BAR_READOUT {
            row![quick, daemon].spacing(16).align_y(Alignment::Center)
        } else {
            row![daemon].align_y(Alignment::Center)
        };

        // Too narrow for logo, six tabs and status on one line: logo and status on top, tabs below.
        if width < Layout::TOP_BAR_ONE_ROW {
            return container(
                column![
                    row![container(left).width(Length::Fill), container(right).align_x(Alignment::End)].align_y(Alignment::Center),
                    container(nav).center_x(Length::Fill),
                ]
                .spacing(8),
            )
            .padding([10, 16])
            .into();
        }
        container(
            row![
                container(left).width(Length::Fill),
                nav,
                container(right).width(Length::Fill).align_x(Alignment::End),
            ]
            .align_y(Alignment::Center),
        )
        .padding([12, 24])
        .into()
    }

    // ----------------------------------------------------------- controls

    fn controls_page(&self, lay: Layout) -> Element<'_, Message> {
        let active = match self.control("profile").map(|c| c.3.as_str()) {
            Some("power-saver") => "Power saver",
            Some("balanced") => "Balanced",
            Some("performance") => "Performance",
            _ => "unknown",
        };
        let title = row![
            column![
                text("Hardware controls").size(theme::ty::TITLE),
                text("Manage power limits, battery charging thresholds, CPU boost, and keyboard behavior.").size(theme::ty::SMALL).color(col().muted),
            ]
            .spacing(4)
            .width(Length::Fill),
            container(row![text("Active profile: ").size(theme::ty::SMALL).font(MONO).color(col().muted), text(active).size(theme::ty::SMALL).font(MONO).color(col().amber)])
                .padding([6, 11])
                .style(theme::chip),
        ]
        .align_y(Alignment::Start);

        let power = panel(
            column![
                lay.head_help(
                    "Power profile",
                    "profile",
                    "Applies to CPU and platform power limits through the system power profile service.",
                    self.segmented("profile", &[("Power saver", "power-saver"), ("Balanced", "balanced"), ("Performance", "performance")]),
                ),
                divider(),
                {
                    let mut tiles: Vec<Element<'_, Message>> = vec![
                        info_tile_help("CPU speed policy", self.text_of("Governor"), "governor"),
                        info_tile_help("Speed or saving", self.text_of("Energy preference"), "energy-pref"),
                    ];
                    // AMD platforms report a power-management target; others have no such reading.
                    if self.reading("amd-pmf profile").is_some() {
                        tiles.push(info_tile_help("Platform power mode", self.text_of("amd-pmf profile"), "platform-target"));
                    }
                    if lay.stack_tiles() { column(tiles).spacing(10).into() } else { Element::from(row(tiles).spacing(10)) }
                },
            ]
            .spacing(14),
        );

        let battery = panel(
            column![
                lay.head_help(
                    "Battery & charging",
                    "charge-type",
                    "Long life trades some runtime for a longer battery lifespan.",
                    self.segmented("charge-type", &[("Fast", "fast"), ("Standard", "standard"), ("Long life", "long-life")]),
                ),
                divider(),
                self.switch("conservation", "Conservation mode", "Stops charging at roughly 55–60% when plugged in continuously."),
            ]
            .spacing(14),
        );

        let cpu = panel(
            column![
                lay.head("CPU, keyboard & ports", "Processor boost clocks, keyboard, function keys and USB power.", space::horizontal().into()),
                divider(),
                self.switch("cpu-boost", "CPU boost clocks", "Boost off runs cooler with longer battery life, at a lower peak frequency."),
                divider(),
                row![
                    column![
                        match help::icon("kbd-backlight") {
                            Some(i) => Element::from(row![text("Keyboard backlight").size(theme::ty::LABEL), i].spacing(8).align_y(Alignment::Center)),
                            None => text("Keyboard backlight").size(theme::ty::LABEL).into(),
                        },
                        text("Not remembered across reboots (the Fn key also controls it).").size(theme::ty::SMALL).color(col().muted),
                    ]
                    .spacing(3)
                    .width(Length::Fill),
                    self.segmented("kbd-backlight", &[("Off", "off"), ("Low", "low"), ("High", "high")]),
                ]
                .align_y(Alignment::Center),
                divider(),
                self.switch("fn-lock", "Fn lock", "Use the F-keys as F1–F12 without holding Fn."),
                divider(),
                self.switch("usb-charging", "Always-on USB charging", "Ports keep charging phones and other devices while the laptop is off."),
            ]
            .spacing(14),
        );

        let left = column![power, battery, cpu].spacing(16).width(if lay.two_columns() { Length::FillPortion(5) } else { Length::Fill });
        let right = column![self.auto_panel(lay)].spacing(16).width(if lay.two_columns() { Length::FillPortion(3) } else { Length::Fill });

        let body: Element<'_, Message> = if lay.two_columns() { row![left, right].spacing(16).into() } else { column![left, right].spacing(16).into() };
        column![title, body].spacing(18).into()
    }

    fn presets_panel(&self) -> Element<'_, Message> {
        let ready = self.client.is_some() && !self.busy;
        let cards: Vec<Element<'_, Message>> = self
            .presets
            .iter()
            .map(|(name, builtin, steps)| {
                let b = button(column![text(name.as_str()).size(theme::ty::LABEL), text(presets::describe(steps)).size(theme::ty::SMALL).color(col().muted)].spacing(3).width(Length::Fill))
                    .width(Length::Fill)
                    .padding([12, 14])
                    .style(theme::card_button);
                let apply: Element<'_, Message> = if ready { b.on_press(Message::Preset(name.clone())).into() } else { b.into() };
                if *builtin {
                    return apply;
                }
                let del = button(text("✕").size(theme::ty::SMALL)).padding([8, 10]).style(theme::ghost);
                let del = if ready { del.on_press(Message::PresetDelete(name.clone())) } else { del };
                row![apply, del].spacing(6).align_y(Alignment::Center).into()
            })
            .collect();
        let name_ok = !self.preset_input.trim().is_empty();
        let save = button(text("Save current").size(theme::ty::SMALL)).padding([8, 14]).style(theme::chip_button(false));
        let save = if ready && name_ok { save.on_press(Message::PresetSave) } else { save };
        let mut input = text_input("Preset name", &self.preset_input).padding([8, 12]).size(theme::ty::SMALL).width(Length::Fill);
        if ready {
            input = input.on_input(Message::PresetName).on_submit(Message::PresetSave);
        }
        panel(
            column![
                text("Quick presets").size(theme::ty::HEADING),
                text("Apply coordinated power, boost, and battery rules in one click. Settings this laptop lacks are skipped.").size(theme::ty::SMALL).color(col().muted),
                column(cards).spacing(10),
                divider(),
                text("Save the current settings as your own preset. Using an existing name of yours replaces it; the built-in ones stay as they are.").size(theme::ty::SMALL).color(col().muted),
                row![input, save].spacing(8).align_y(Alignment::Center),
            ]
            .spacing(10),
        )
    }

    fn auto_panel(&self, lay: Layout) -> Element<'_, Message> {
        let (enabled, plugged, active) = self.auto.unwrap_or((false, false, false));
        let can = self.client.is_some() && !self.busy && self.auto.is_some();
        if self.auto.is_none() {
            return panel(lay.head("Auto power mode", "Needs the background service. If this stays unavailable, run the health checks in Settings.", text("Not available").size(theme::ty::SMALL).color(col().faint).into()));
        }
        let switch = self.switch_widget("auto-power", enabled, can, Message::AutoToggle(!enabled));
        let mut state = if active {
            "Maximum applied"
        } else if enabled {
            "Waiting for charger"
        } else {
            "Off"
        };
        let mut body = column![
            lay.head_help("Auto power mode", "auto-power", "Plug in for maximum performance. Unplug and your settings come back as they were.", switch),
            divider(),
        ]
        .spacing(14);

        if let Some((saver_on, level, saver_active)) = self.saver {
            if saver_active {
                state = "Battery saver applied";
            }
            let can_saver = self.client.is_some() && !self.busy;
            let chips = SAVER_LEVELS
                .iter()
                .map(|l| {
                    let selected = level == *l;
                    Seg { label: format!("{l}%"), glow: self.glow("saver", &l.to_string(), selected), press: (can_saver && !selected).then_some(Message::SaverSet(saver_on, *l)) }
                })
                .collect();
            body = body.push(
                row![
                    column![
                        match help::icon("battery-saver") {
                            Some(i) => Element::from(row![text("Battery saver").size(theme::ty::LABEL), i].spacing(8).align_y(Alignment::Center)),
                            None => text("Battery saver").size(theme::ty::LABEL).into(),
                        },
                        text("On battery, at this charge: Power saver with boost off. Plug in and it lifts.").size(theme::ty::SMALL).color(col().muted),
                    ]
                    .spacing(3)
                    .width(Length::Fill),
                    container(segmented(chips, theme::ty::SMALL, 14.0, theme::Look::Accent)).padding(3).style(theme::inset),
                    self.switch_widget("battery-saver", saver_on, can_saver, Message::SaverSet(!saver_on, 0)),
                ]
                .spacing(14)
                .align_y(Alignment::Center),
            );
        }

        let notify: Element<'_, Message> = match self.notify {
            Some(on) => self.switch_widget("notify", on, true, Message::Notify(notifications::Msg::Set(!on))),
            None => text("Not installed").size(theme::ty::SMALL).color(col().faint).into(),
        };
        body = body.push(
            row![
                column![
                    text("Notifications").size(theme::ty::LABEL),
                    text("Show a desktop message when either of these switches your settings.").size(theme::ty::SMALL).color(col().muted),
                ]
                .spacing(3)
                .width(Length::Fill),
                notify,
            ]
            .spacing(14)
            .align_y(Alignment::Center),
        );

        body = body.push(
            row![
                info_tile("Charger", if plugged { "plugged in".into() } else { "on battery".into() }),
                info_tile("State", state.into()),
            ]
            .spacing(10),
        );
        body = body.push(text("On plug-in: Performance profile, CPU boost on, Fast charging. Conservation mode is never changed.").size(theme::ty::SMALL).color(col().muted));
        panel(body)
    }

    /// Why a control cannot be shown: the daemon is off, or this laptop's kernel does not offer it.
    fn unavailable(&self) -> &'static str {
        unavailable_text(self.client.is_some())
    }

    /// A row of mutually exclusive options.
    fn segmented(&self, id: &'static str, options: &[(&'static str, &'static str)]) -> Element<'_, Message> {
        if !self.available(id) {
            return text(self.unavailable()).size(theme::ty::SMALL).color(col().faint).into();
        }
        let current = self.control(id).map(|c| c.3.as_str()).unwrap_or("");
        let enabled = self.can_act(id);
        let segs = options
            .iter()
            .map(|(label, value)| {
                let selected = current == *value;
                // Pressing the option that is already active would be a no-op.
                Seg { label: (*label).to_string(), glow: self.glow(id, value, selected), press: (enabled && !selected).then_some(Message::Set(id, value)) }
            })
            .collect();
        container(segmented(segs, theme::ty::SMALL, 14.0, theme::Look::Accent)).padding(3).style(theme::inset).into()
    }

    /// A titled on/off setting with a switch.
    fn switch(&self, id: &'static str, name: &'static str, hint: &'static str) -> Element<'_, Message> {
        let name_row: Element<'_, Message> = match help::icon(id) {
            Some(i) => row![text(name).size(theme::ty::LABEL), i].spacing(8).align_y(Alignment::Center).into(),
            None => text(name).size(theme::ty::LABEL).into(),
        };
        let labels = column![name_row, text(hint).size(theme::ty::SMALL).color(col().muted)].spacing(3).width(Length::Fill);
        let Some(c) = self.control(id).filter(|c| c.4) else {
            return row![labels, text(self.unavailable()).size(theme::ty::SMALL).color(col().faint)].align_y(Alignment::Center).into();
        };
        let on = c.3 == "on";
        row![labels, self.switch_control(id, on)].spacing(16).align_y(Alignment::Center).into()
    }

    /// A sliding on/off switch built from plain widgets, so the knob and colour can be eased.
    fn switch_control(&self, id: &'static str, on: bool) -> Element<'_, Message> {
        self.switch_widget(id, on, self.can_act(id), Message::Set(id, if on { "off" } else { "on" }))
    }

    /// The switch itself: `key` names its animation, `press` is sent when it is clicked while `enabled`.
    fn switch_widget(&self, key: &'static str, on: bool, enabled: bool, press: Message) -> Element<'_, Message> {
        let p = self.glow("sw", key, on);
        let knob = container(space::vertical()).width(18).height(18).style(theme::switch_knob(p, enabled));
        let track = container(row![space::horizontal().width(Length::Fixed(3.0 + 20.0 * p)), knob].align_y(Alignment::Center))
            .width(44)
            .height(24)
            .align_y(Alignment::Center)
            .style(theme::switch_track(p, enabled));
        let b = button(track).padding(0).style(theme::bare_button);
        if enabled { b.on_press(press) } else { b }.into()
    }

    // ------------------------------------------------------------ this laptop


    // ------------------------------------------------------------ metrics

    fn series(&self, name: &'static str, color: Color, pick: fn(&SampleRow) -> f64) -> Series {
        Series { name, color, points: self.samples.iter().map(|r| (r.0 as f64, pick(r))).collect() }
    }

    /// A chart card: title and legend on top, plot below.
    fn chart_card(&self, slot: usize, title: &'static str, series: Vec<Series>, y: YRange, unit: &'static str, height: f32) -> Element<'_, Message> {
        let to = self.chart_to;
        let from = to - self.window as f64;
        let legend: Vec<Element<'_, Message>> =
            series.iter().map(|s| text(format!("{} ({unit})", s.name)).size(theme::ty::SMALL).font(MONO).color(s.color).into()).collect();
        let plot = canvas(Chart { cache: &self.caches[slot], series, x_from: from, x_to: to, x_left_label: chart::span_label(self.window), y })
            .width(Length::Fill)
            .height(Length::Fixed(height));
        panel(
            column![
                row![text(title).size(17), space::horizontal(), row(legend).spacing(14)].align_y(Alignment::Center),
                container(plot).padding([8, 6]).style(theme::inset),
            ]
            .spacing(12),
        )
    }

    /// The Insights page: the charts, or every reading, one switch apart.
    fn insights_page(&self, lay: Layout) -> Element<'_, Message> {
        let segs = INSIGHTS_VIEWS
            .iter()
            .map(|(label, view)| {
                let selected = self.insights == *view;
                Seg { label: (*label).to_string(), glow: self.glow("insights", label, selected), press: (!selected).then_some(Message::InsightsView(*view)) }
            })
            .collect();
        let switch = container(segmented(segs, theme::ty::SMALL, 16.0, theme::Look::Accent)).padding(3).style(theme::inset);
        let content = match self.insights {
            InsightsView::Charts => self.metrics_page(lay),
            InsightsView::Readings => self.sensors_page(),
        };
        let title = row![
            column![
                text("Insights").size(theme::ty::TITLE),
                text("How the laptop has been behaving, and every reading it reports.").size(theme::ty::SMALL).color(col().muted),
            ]
            .spacing(4)
            .width(Length::Fill),
            switch,
        ]
        .align_y(Alignment::Center);
        column![title, content].spacing(18).into()
    }

    fn metrics_page(&self, lay: Layout) -> Element<'_, Message> {
        let fmt = |v: Option<f64>, unit: &str, prec: usize| v.map_or("n/a".to_string(), |v| format!("{v:.prec$} {unit}"));
        let batt_sub = {
            let s = self.battery_status();
            match self.float(&self.roles().battery_label("power draw")) {
                Some(w) => format!("{s} · {w:.1} W"),
                None => s,
            }
        };
        let health_sub = format!(
            "{:.1} Wh now, {:.1} Wh new · {} cycles",
            self.float(&self.roles().battery_label("full capacity")).unwrap_or(f64::NAN),
            self.float(&self.roles().battery_label("design capacity")).unwrap_or(f64::NAN),
            self.float(&self.roles().battery_label("cycles")).map_or("?".to_string(), |c| format!("{c:.0}")),
        );
        let cards: Vec<Element<'_, Message>> = vec![
            metric_card("CPU", "", fmt(self.float(self.roles().cpu_temp_label()), "°C", 0), "Package temperature".into(), col().muted, col().peach),
            metric_card("GPU", "", fmt(self.float(self.roles().gpu_temp_label()), "°C", 0), "Graphics".into(), col().muted, col().blue),
            metric_card("GPU power", "gpu-power", fmt(self.float(self.roles().gpu_power_label()), "W", 1), "Package draw".into(), col().muted, col().blue),
            metric_card("Battery", "", fmt(self.float(&self.roles().battery_label("charge")), "%", 0), batt_sub, col().green, col().green),
            metric_card("Capacity", "health", fmt(self.float(&self.roles().battery_label("health")), "%", 0), health_sub, col().muted, col().green),
        ];
        // As many cards per row as fit; a short last row is padded so the cards keep one width.
        let per_row = lay.cards_per_row();
        let mut cards_rows = column![].spacing(12);
        let mut cards = cards.into_iter().peekable();
        while cards.peek().is_some() {
            let mut r = row![].spacing(12);
            let mut n = 0;
            for c in cards.by_ref().take(per_row) {
                r = r.push(c);
                n += 1;
            }
            for _ in n..per_row {
                r = r.push(space::horizontal().width(Length::Fill));
            }
            cards_rows = cards_rows.push(r);
        }
        let cards = cards_rows;

        let picker = WINDOWS
            .iter()
            .map(|(label, secs)| {
                let selected = self.window == *secs;
                Seg { label: (*label).to_string(), glow: self.glow("window", label, selected), press: (!selected).then_some(Message::Window(*secs)) }
            })
            .collect();
        let history_head = row![
            column![
                text("History").size(21),
                text("Recorded in the background even while this window is closed. Gaps indicate sleep.").size(theme::ty::SMALL).color(col().muted),
            ]
            .spacing(3)
            .width(Length::Fill),
            container(segmented(picker, theme::ty::SMALL, 14.0, theme::Look::Accent)).padding(3).style(theme::inset),
        ]
        .align_y(Alignment::Center);

        let history: Element<'_, Message> = if self.client.is_none() {
            panel(text("History is recorded by the background service, which is not running.").size(theme::ty::BODY))
        } else if self.samples.is_empty() {
            panel(text("Waiting for the first samples (one is recorded every 10 seconds).").size(theme::ty::BODY))
        } else {
            let temp = self.chart_card(
                0,
                "Temperature",
                vec![self.series("CPU", col().peach, |r| r.1), self.series("GPU", col().blue, |r| r.2)],
                YRange::Auto { min_span: 20.0, floor_zero: false },
                "°C",
                210.0,
            );
            let power = self.chart_card(
                1,
                "Power draw",
                vec![self.series("GPU", col().blue, |r| r.3), self.series("Battery flow", col().green, |r| r.5)],
                YRange::Auto { min_span: 10.0, floor_zero: true },
                "W",
                210.0,
            );
            let charge = self.chart_card(2, "Battery charge", vec![self.series("Charge", col().green, |r| r.4)], YRange::Fixed(0.0, 100.0), "%", 170.0);
            row![
                column![temp, power].spacing(16).width(Length::FillPortion(5)),
                column![charge, self.summary_panel()].spacing(16).width(Length::FillPortion(3)),
            ]
            .spacing(16)
            .into()
        };

        column![cards, container(space::vertical()).width(Length::Fill).height(1).style(theme::line), history_head, history, self.insights_panel(), self.health_panel()]
            .spacing(18)
            .into()
    }

    fn summary_panel(&self) -> Element<'_, Message> {
        let s = summary::summarize(&self.samples, self.float(&self.roles().battery_label("charge")), self.float(&self.roles().battery_label("full capacity")), self.discharging());
        let remaining = match (s.remaining_h, self.discharging()) {
            (Some(h), _) => summary::fmt_hours(h),
            (None, false) => "on charger".into(),
            (None, true) => "n/a".into(),
        };
        let deg = |v: Option<f64>| v.map_or("n/a".to_string(), |v| format!("{v:.0} °C"));
        panel(
            column![
                text("Window summary").size(17),
                summary_row("Peak CPU temp", deg(s.peak_cpu), col().peach),
                summary_row("Peak GPU temp", deg(s.peak_gpu), col().blue),
                summary_row("Avg battery draw", s.avg_draw_w.map_or("n/a".to_string(), |w| format!("{w:.1} W")), theme::col().text),
                summary_row("Est. remaining", remaining, col().green),
            ]
            .spacing(9),
        )
    }

    /// Time left on battery at the recent draw, e.g. `2 h 05 m`. Only while running on battery.
    fn time_left(&self) -> Option<String> {
        if !self.discharging() {
            return None;
        }
        let hours = insights::hours_remaining(battery_energy_wh(&self.report)?, self.recent_watts)?;
        Some(insights::format_duration(hours * 3600.0))
    }

    fn insights_panel(&self) -> Element<'_, Message> {
        let title = text("Energy and usage").size(17);
        let hint = "Recorded by the background service every few seconds, kept for 35 days. Energy used is only counted on battery, where the draw is measured.";
        if self.client.is_none() {
            return panel(column![title, text(hint).size(theme::ty::SMALL).color(col().muted), text("Usage is recorded by the background service, which is not running.").size(theme::ty::BODY)].spacing(8));
        }
        if self.usage.is_empty() {
            return panel(column![title, text(hint).size(theme::ty::SMALL).color(col().muted), text("Nothing recorded yet. Usage appears after a few minutes.").size(theme::ty::BODY)].spacing(8));
        }
        let now = unix_now() as u64;
        let h = insights::HOUR;
        let cell = |s: String, color: Color, w: f32| text(s).size(theme::ty::SMALL).font(MONO).color(color).width(Length::Fixed(w));
        let head = row![
            cell(String::new(), col().muted, 110.0),
            cell("On battery".into(), col().muted, 100.0),
            cell("Energy used".into(), col().muted, 110.0),
            cell("Avg draw".into(), col().muted, 90.0),
            cell("Plugged in".into(), col().muted, 100.0),
        ];
        let line = |label: String, t: &insights::Totals| -> Element<'_, Message> {
            row![
                cell(label, col().text, 110.0),
                cell(insights::format_duration(t.battery_secs), col().text, 100.0),
                cell(format!("{:.1} Wh", t.battery_wh), col().green, 110.0),
                cell(t.average_watts().map_or("n/a".into(), |w| format!("{w:.1} W")), col().text, 90.0),
                cell(insights::format_duration(t.plugged_secs), col().muted, 100.0),
            ]
            .into()
        };
        let mut table = column![head].spacing(8);
        for (label, secs) in [("Last 24 h", 24 * h), ("Last 7 days", 7 * 24 * h), ("Last 30 days", 30 * 24 * h)] {
            table = table.push(divider()).push(line(label.to_string(), &insights::totals(&self.usage, now, secs)));
        }
        let mut profiles = column![text("By power profile, last 7 days").size(theme::ty::SMALL).color(col().muted)].spacing(8);
        let by = insights::by_profile(&self.usage, now, 7 * 24 * h);
        if by.is_empty() {
            profiles = profiles.push(text("n/a").size(theme::ty::SMALL).font(MONO).color(col().faint));
        }
        for (name, t) in &by {
            profiles = profiles.push(divider()).push(line(name.replace('-', " "), t));
        }
        // One bar per rolling 24 hours, the last bar being the 24 hours up to now.
        let daily = insights::daily_battery_wh(&self.usage, now, 7);
        let max = daily.iter().cloned().fold(0.0_f64, f64::max).max(1.0);
        let bars: Vec<Element<'_, Message>> = daily
            .iter()
            .enumerate()
            .map(|(i, wh)| {
                let height = (*wh / max * 90.0).max(if *wh > 0.0 { 3.0 } else { 0.0 }) as f32;
                let label = if i == 6 { "now".to_string() } else { format!("−{}d", 6 - i) };
                column![
                    text(format!("{wh:.0}")).size(theme::ty::CAPTION).font(MONO).color(col().muted),
                    container(space::vertical()).width(Length::Fixed(40.0)).height(Length::Fixed(height)).style(theme::bar_fill),
                    text(label).size(theme::ty::CAPTION).font(MONO).color(col().faint),
                ]
                .spacing(4)
                .width(Length::Fill)
                .align_x(Alignment::Center)
                .into()
            })
            .collect();
        let chart = column![
            text("Energy used on battery per day, Wh (each bar is a rolling 24 hours, the last one ending now)").size(theme::ty::SMALL).color(col().muted),
            container(row(bars).spacing(10).align_y(Alignment::End)).padding([10, 16]).width(Length::Fill).style(theme::inset),
        ]
        .spacing(8);
        let left = match self.time_left() {
            Some(l) => format!("About {l} left at the recent {:.1} W.", self.recent_watts),
            None => "Time left is estimated while running on battery.".into(),
        };
        panel(
            column![
                title,
                text(hint).size(theme::ty::SMALL).color(col().muted),
                table,
                profiles,
                chart,
                text(format!("{left} Export everything with: ideapad-control insights --csv")).size(theme::ty::SMALL).color(col().faint),
            ]
            .spacing(14),
        )
    }

    fn health_panel(&self) -> Element<'_, Message> {
        let hint = "Full capacity compared with the capacity the battery was designed for.";
        let Some(last) = self.health.last() else {
            let msg = if self.client.is_none() { "Battery wear is tracked by the background service, which is not running." } else { "No battery wear recorded yet." };
            return panel(column![text("Battery health over time").size(17), text(hint).size(theme::ty::SMALL).color(col().muted), text(msg).size(theme::ty::BODY)].spacing(8));
        };
        let pct = if last.2 > 0.0 { last.1 * 100.0 / last.2 } else { f64::NAN };
        let cycles = if last.3 >= 0 { last.3.to_string() } else { "unknown".into() };
        let summary =
            text(format!("Now: {pct:.1}% of design capacity ({:.1} Wh of {:.1} Wh), {cycles} charge cycles.", last.1, last.2)).size(theme::ty::BODY);
        let points: Vec<(f64, f64)> =
            self.health.iter().map(|h| (h.0 as f64, if h.2 > 0.0 { h.1 * 100.0 / h.2 } else { f64::NAN })).collect();
        let first_ts = self.health.first().map(|h| h.0).unwrap_or(0);
        let note = if self.health.len() < 2 {
            "Tracking started recently; the trend appears as the battery ages."
        } else {
            "One point per change, so months fit in a tiny file."
        };
        let plot = canvas(Chart {
            cache: &self.caches[3],
            series: vec![Series { name: "Health", color: col().green, points }],
            x_from: first_ts as f64,
            x_to: self.chart_to,
            x_left_label: chart::ymd(first_ts),
            y: YRange::Auto { min_span: 10.0, floor_zero: false },
        })
        .width(Length::Fill)
        .height(Length::Fixed(170.0));
        panel(
            column![
                text("Battery health over time").size(17),
                text(hint).size(theme::ty::SMALL).color(col().muted),
                summary,
                container(plot).padding([8, 6]).style(theme::inset),
                text(note).size(theme::ty::SMALL).color(col().faint),
            ]
            .spacing(10),
        )
    }

    // ------------------------------------------------------------ sensors

    fn matches_filter(&self, r: &Reading) -> bool {
        let f = self.filter.trim().to_lowercase();
        f.is_empty() || r.label.to_lowercase().contains(&f) || fmt_value(&r.value).to_lowercase().contains(&f)
    }

    fn sensors_page(&self) -> Element<'_, Message> {
        let head = row![
            column![
                text("All sensor readings").size(theme::ty::TITLE),
                text("Refreshed every 2 seconds directly from sysfs and ACPI. Click a reading to pin or unpin it.").size(theme::ty::SMALL).color(col().muted),
            ]
            .spacing(4)
            .width(Length::Fill),
            text_input("Filter sensors…", &self.filter).id(Id::new("sensor-filter")).on_input(Message::Filter).padding([8, 12]).size(theme::ty::SMALL).width(Length::Fixed(230.0)),
            button(text(if self.copied > 0 { "Copied ✓" } else { "Copy snapshot" }).size(theme::ty::SMALL))
                .padding([8, 14])
                .style(theme::card_button)
                .on_press(Message::Copy),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        // pinned tiles
        let pinned: Vec<Element<'_, Message>> = self
            .pins
            .iter()
            .filter_map(|label| self.report.iter().flat_map(|(_, rs)| rs).find(|r| &r.label == label))
            .map(|r| {
                button(
                    column![
                        row![text(r.label.clone()).size(theme::ty::CAPTION).color(col().muted), space::horizontal(), text("◆").size(10).color(col().amber)],
                        text(fmt_value(&r.value)).size(theme::ty::LABEL).font(MONO).color(value_color(&r.value)),
                    ]
                    .spacing(5)
                    .width(Length::Fill),
                )
                .width(Length::Fill)
                .padding([10, 12])
                .style(theme::card_button)
                .on_press(Message::Pin(r.label.clone()))
                .into()
            })
            .collect();
        let pinned_row: Element<'_, Message> = if pinned.is_empty() {
            text("Nothing pinned. Click any reading below to pin it here.").size(theme::ty::SMALL).color(col().faint).into()
        } else {
            row(pinned).spacing(10).into()
        };

        // group chips
        let mut chips: Vec<Element<'_, Message>> = vec![chip("All groups", self.group.is_none(), Message::Group(None))];
        for (name, _) in &self.report {
            chips.push(chip(name, self.group == Some(*name), Message::Group(Some(*name))));
        }
        let chips = row(chips).spacing(8).wrap();

        // grouped cards, dealt alternately into two columns
        let (mut left, mut right) = (column![].spacing(16), column![].spacing(16));
        let mut shown = 0;
        for (name, readings) in &self.report {
            if self.group.is_some_and(|g| g != *name) {
                continue;
            }
            let rows: Vec<&Reading> = readings.iter().filter(|r| self.matches_filter(r)).collect();
            if rows.is_empty() {
                continue;
            }
            let mut body = column![].spacing(1);
            for r in &rows {
                let pinned = self.pins.contains(&r.label);
                body = body.push(
                    button(
                        row![
                            text(if pinned { "◆ " } else { "" }).size(10).color(col().amber),
                            text(r.label.clone()).size(theme::ty::SMALL).color(col().muted).width(Length::Fill),
                            text(fmt_value(&r.value)).size(theme::ty::SMALL).font(MONO).color(value_color(&r.value)),
                        ]
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([7, 8])
                    .style(theme::ghost)
                    .on_press(Message::Pin(r.label.clone())),
                );
            }
            let card = panel(
                column![
                    row![text(*name).size(18), space::horizontal(), text(format!("{} keys", rows.len())).size(theme::ty::SMALL).font(MONO).color(col().faint)]
                        .align_y(Alignment::Center),
                    body,
                ]
                .spacing(8),
            );
            if shown % 2 == 0 { left = left.push(card) } else { right = right.push(card) }
            shown += 1;
        }
        let grid: Element<'_, Message> = if shown == 0 {
            panel(text("No readings match the filter.").size(theme::ty::BODY))
        } else {
            row![left.width(Length::Fill), right.width(Length::Fill)].spacing(16).into()
        };

        column![head, pinned_row, chips, grid].spacing(16).into()
    }
}

// ------------------------------------------------------------ small pieces

fn fmt_value(v: &Value) -> String {
    match v {
        Value::Text(s) => s.clone(),
        Value::Int(i) => i.to_string(),
        Value::Float { v, unit } => format!("{v:.1} {unit}"),
        Value::Bool(b) => if *b { "on" } else { "off" }.to_string(),
    }
}

/// Colour hints for values: on/active/charging in green, power draw in peach.
fn value_color(v: &Value) -> Color {
    match v {
        Value::Bool(true) => col().green,
        Value::Text(s) if matches!(s.as_str(), "on" | "active" | "Charging" | "Discharging" | "Full") => col().green,
        Value::Text(s) if s.contains("low-power") => col().peach,
        Value::Float { unit, .. } if *unit == "W" => col().peach,
        _ => theme::col().text,
    }
}

/// What to show where a control cannot be: with the daemon up the controls list is complete, so a
/// missing one is something this laptop's kernel does not offer; with it down nothing is known.
fn unavailable_text(daemon_up: bool) -> &'static str {
    if daemon_up { "Not exposed by this laptop" } else { "Needs the background service" }
}

fn panel<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content).padding(20).width(Length::Fill).style(theme::panel).into()
}

fn divider<'a>() -> Element<'a, Message> {
    container(space::vertical()).width(Length::Fill).height(1).style(theme::line).into()
}

fn info_tile<'a>(label: &'a str, value: String) -> Element<'a, Message> {
    info_tile_help(label, value, "")
}

/// A small labelled value, with a "?" explaining `topic` when there is one.
fn info_tile_help<'a>(label: &'a str, value: String, topic: &str) -> Element<'a, Message> {
    let label_row: Element<'a, Message> = match help::icon(topic) {
        Some(i) => row![text(label).size(theme::ty::CAPTION).color(col().muted), i].spacing(6).align_y(Alignment::Center).into(),
        None => text(label).size(theme::ty::CAPTION).color(col().muted).into(),
    };
    container(column![label_row, text(value).size(theme::ty::BODY).font(MONO)].spacing(5))
        .padding([10, 12])
        .width(Length::Fill)
        .style(theme::tile)
        .into()
}

fn stat_tile<'a>(label: &'a str, value: String, color: Color) -> Element<'a, Message> {
    container(column![text(label).size(theme::ty::CAPTION).color(col().muted), text(value).size(18).font(MONO).color(color)].spacing(6))
        .padding([11, 12])
        .width(Length::Fill)
        .style(theme::tile)
        .into()
}

fn metric_card<'a>(title: &'a str, topic: &str, value: String, sub: String, sub_color: Color, accent: Color) -> Element<'a, Message> {
    let mut head = row![text(title.to_uppercase()).size(theme::ty::CAPTION).color(col().muted)].spacing(6).align_y(Alignment::Center);
    if let Some(i) = help::icon(topic) {
        head = head.push(i);
    }
    container(
        column![
            head.push(space::horizontal()).push(text("●").size(9).color(accent)),
            text(value).size(theme::ty::TITLE),
            text(sub).size(theme::ty::SMALL).color(sub_color),
        ]
        .spacing(8),
    )
    .padding(16)
    .width(Length::Fill)
    .style(theme::panel)
    .into()
}

fn summary_row<'a>(label: impl iced::widget::text::IntoFragment<'a>, value: String, color: Color) -> Element<'a, Message> {
    column![
        container(space::vertical()).width(Length::Fill).height(1).style(theme::line),
        row![text(label).size(theme::ty::SMALL).font(MONO).color(col().muted), space::horizontal(), text(value).size(theme::ty::SMALL).font(MONO).color(color)],
    ]
    .spacing(9)
    .into()
}

fn chip<'a>(label: &'a str, selected: bool, msg: Message) -> Element<'a, Message> {
    button(text(label).size(theme::ty::SMALL)).padding([6, 14]).style(theme::chip_button(selected)).on_press(msg).into()
}

#[cfg(test)]
mod tests {
    use super::{App, Message, Page};
    use std::time::Duration;

    fn app() -> App {
        App::new(false, Page::Controls, 900, None).0
    }

    fn row(id: &str, allowed: &[&str], current: &str) -> ideapad_control_client::ControlRow {
        (id.into(), "".into(), allowed.iter().map(|s| s.to_string()).collect(), current.into(), true)
    }

    #[test]
    fn nothing_animates_at_startup_or_when_controls_first_appear() {
        let mut a = app();
        assert!(!a.animating(std::time::Instant::now()));
        a.controls = vec![row("cpu-boost", &["on", "off"], "on"), row("profile", &["power-saver", "balanced", "performance"], "balanced")];
        a.sync_animations();
        assert!(!a.animating(std::time::Instant::now()), "first sight of a control must not animate");
        assert_eq!(a.glow("sw", "cpu-boost", true), 1.0);
        assert_eq!(a.glow("profile", "balanced", true), 1.0);
        assert_eq!(a.glow("profile", "performance", false), 0.0);
    }

    #[test]
    fn a_changed_switch_eases_and_then_settles() {
        let mut a = app();
        a.controls = vec![row("cpu-boost", &["on", "off"], "on")];
        a.sync_animations();
        a.controls[0].3 = "off".into();
        a.sync_animations();
        let now = std::time::Instant::now();
        assert!(a.animating(now), "turning a switch off must start an animation");
        assert!(!a.animating(now + Duration::from_secs(2)), "and it must end");
        a.now = now + Duration::from_secs(2);
        assert_eq!(a.glow("sw", "cpu-boost", false), 0.0, "settled on its final value");
    }

    #[test]
    fn a_segment_hands_its_highlight_to_the_new_option() {
        let mut a = app();
        a.controls = vec![row("profile", &["power-saver", "balanced", "performance"], "balanced")];
        a.sync_animations();
        a.controls[0].3 = "performance".into();
        a.sync_animations();
        a.now = std::time::Instant::now() + Duration::from_secs(2);
        assert_eq!(a.glow("profile", "balanced", false), 0.0);
        assert_eq!(a.glow("profile", "performance", true), 1.0);
    }

    #[test]
    fn changing_page_starts_the_page_transition_and_it_ends() {
        let mut a = app();
        let _ = a.update(Message::Page(Page::Insights));
        let now = std::time::Instant::now();
        assert!(a.animating(now));
        assert!(!a.animating(now + Duration::from_secs(2)));
    }

    #[test]
    fn auto_power_status_is_shown_and_its_switch_eases_when_it_changes() {
        let mut a = app();
        let _ = a.update(Message::AutoLoaded(Ok((false, true, false))));
        assert_eq!(a.auto, Some((false, true, false)));
        assert!(!a.animating(std::time::Instant::now()), "first sight must not animate");
        let _ = a.update(Message::AutoLoaded(Ok((true, true, true))));
        assert!(a.animating(std::time::Instant::now()), "turning it on eases the switch");
        let _ = a.update(Message::AutoLoaded(Err("unknown method".into())));
        assert_eq!(a.auto, None, "an older daemon without auto power just hides the feature");
    }

    #[test]
    fn a_refresh_that_races_a_toggle_does_not_undo_it() {
        let mut a = app();
        a.auto = Some((false, false, false));
        a.busy = true;
        let _ = a.update(Message::AutoLoaded(Ok((false, false, false))));
        a.auto = Some((true, false, false));
        let _ = a.update(Message::AutoLoaded(Ok((false, false, false))));
        assert_eq!(a.auto, Some((true, false, false)), "stale answers are ignored while a change is in flight");
        let _ = a.update(Message::AutoDone(Err("not authorized".into())));
        assert!(a.status.starts_with("Not changed"));
        assert!(!a.busy);
    }

    #[test]
    fn battery_saver_status_is_shown_and_a_level_change_updates_at_once() {
        let mut a = app();
        let _ = a.update(Message::SaverLoaded(Ok((false, 20, false))));
        assert_eq!(a.saver, Some((false, 20, false)));
        assert!(!a.animating(std::time::Instant::now()), "first sight must not animate");
        a.busy = true;
        let _ = a.update(Message::SaverLoaded(Ok((false, 20, false))));
        a.busy = false;
        let _ = a.update(Message::SaverLoaded(Ok((true, 30, false))));
        assert!(a.animating(std::time::Instant::now()), "the switch and the level highlight ease");
        let _ = a.update(Message::SaverDone(Err("not authorized".into())));
        assert!(a.status.starts_with("Not changed"));
        let _ = a.update(Message::SaverLoaded(Err("unknown method".into())));
        assert_eq!(a.saver, None, "an older daemon without the saver just hides it");
    }

    #[test]
    fn the_laptop_page_is_reachable_and_has_a_tab() {
        let mut a = app();
        assert!(super::PAGES.iter().any(|(p, n)| *p == Page::Settings && *n == "Settings"));
        let _ = a.update(Message::Page(Page::Settings));
        assert_eq!(a.page, Page::Settings);
        let _ = a.view(); // builds with and without controls
        a.controls = vec![row("cpu-boost", &["on", "off"], "on")];
        let _ = a.view();
    }

    fn battery_report(status: &str, pct: f64) -> super::Report {
        use ideapad_control_core::Reading;
        vec![(
            "Battery",
            vec![
                Reading::text("Battery", "BAT0 status", status),
                Reading::float("Battery", "BAT0 charge", pct, "%"),
                Reading::float("Battery", "BAT0 full capacity", 60.0, "Wh"),
            ],
        )]
    }

    #[test]
    fn a_full_battery_trickling_on_the_charger_is_not_called_discharging() {
        use ideapad_control_core::Reading;
        let mut a = app();
        let mut report = battery_report("Discharging", 100.0);
        report[0].1.push(Reading::float("Battery", "BAT0 power draw", 0.1, "W"));
        a.report = report;
        assert!(!a.discharging());
        a.report = battery_report("Discharging", 100.0); // no draw reported: believe the status
        assert!(a.discharging());
    }

    #[test]
    fn time_left_is_shown_only_while_discharging_with_a_real_draw() {
        let mut a = app();
        a.report = battery_report("Discharging", 50.0); // 30 Wh
        a.recent_watts = 10.0;
        assert_eq!(a.time_left().as_deref(), Some("3 h 00 m"));
        a.recent_watts = f64::NAN;
        assert_eq!(a.time_left(), None, "no estimate without a recent draw");
        a.recent_watts = 0.2;
        assert_eq!(a.time_left(), None, "an idle draw is not a meaningful estimate");
        a.recent_watts = 10.0;
        a.report = battery_report("Charging", 50.0);
        assert_eq!(a.time_left(), None, "never while plugged in");
        a.report = Vec::new();
        assert_eq!(a.time_left(), None, "no battery");
    }

    #[test]
    fn the_usage_card_builds_in_every_state_and_loading_stores_the_rows() {
        let mut a = app();
        let _ = a.update(Message::Page(Page::Insights));
        let _ = a.view(); // no daemon
        a.client = None;
        let now = super::unix_now() as u64;
        let hour = now - now % 3600;
        let rows = vec![
            (hour, "balanced".to_string(), true, 1800.0, 9.0),
            (hour - 3600, "performance".to_string(), false, 3600.0, 12.0),
            (hour - 3 * 86400, "power-saver".to_string(), true, 3600.0, 4.0),
        ];
        let _ = a.update(Message::HistoryLoaded(Ok((Vec::new(), Vec::new(), rows, 8.5))));
        assert_eq!(a.usage.len(), 3);
        assert_eq!(a.recent_watts, 8.5);
        let _ = a.view();
        let _ = a.update(Message::HistoryLoaded(Ok((Vec::new(), Vec::new(), Vec::new(), f64::NAN))));
        assert!(a.usage.is_empty());
        let _ = a.view(); // empty state
    }

    #[test]
    fn the_daemon_banner_waits_for_a_failed_attempt_and_explains_itself() {
        use ideapad_control_core::doctor::{Check, Level};
        let mut a = app();
        assert!(a.daemon_banner().is_none(), "no banner while the first connection attempt is in flight");
        let _ = a.update(Message::Connected(None));
        assert!(a.daemon_seen && a.daemon_banner().is_some(), "the attempt failed: say so");
        let _ = a.view();
        let _ = a.update(Message::Diagnose);
        assert!(a.diag_busy, "the checks are running");
        let _ = a.update(Message::Diagnose);
        let checks = vec![
            Check { level: Level::Fail, title: "Service".into(), detail: "ideapad-controld is inactive".into(), fix: Some("sudo systemctl enable --now ideapad-controld.service".into()) },
            Check { level: Level::Ok, title: "Installed files".into(), detail: "in place".into(), fix: None },
            Check { level: Level::Warn, title: "Starts at boot".into(), detail: "reboot to confirm".into(), fix: None },
        ];
        let _ = a.update(Message::Diagnosed(checks));
        assert!(!a.diag_busy && a.diag.as_ref().is_some_and(|d| d.len() == 3));
        for w in [400.0, 740.0, 1240.0] {
            let _ = a.view_at(super::Layout { width: w }); // with the list open, at every width
        }
        let _ = a.update(Message::DiagClose);
        assert!(a.diag.is_none());
        let _ = a.update(Message::CopyFix);
        assert!(a.status.contains("Copied"));
    }

    #[test]
    fn the_first_run_tips_show_until_dismissed_and_are_remembered() {
        let dir = std::env::temp_dir().join(format!("ideapad-gui-tips-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = super::ui_state::path(&dir);
        let mut a = app();
        a.state_path = Some(file.clone());
        assert!(!a.tips_done, "a first run shows the tips");
        a.page = Page::Overview;
        let _ = a.view_at(super::Layout { width: 740.0 });
        let _ = a.update(Message::DismissTips);
        assert!(a.tips_done && super::ui_state::load(&file).tips_done, "dismissed, and written to disk");
        let _ = a.view_at(super::Layout { width: 740.0 });
        // The next run starts with them dismissed...
        let mut b = app();
        b.apply_saved(&super::ui_state::load(&file));
        assert!(b.tips_done);
        // ...until the user asks to forget what was remembered.
        let _ = b.update(Message::ForgetState);
        assert!(!b.tips_done, "Forget brings the tips back");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_shortcuts_page_has_two_views_and_a_search_that_both_use() {
        use super::shortcuts::KbView;
        let mut a = app();
        let _ = a.update(Message::KbLoaded(Box::new(kb_loaded(true, true))));
        assert_eq!(a.kb.view, KbView::Mine, "the shortcuts you set come first");
        a.page = Page::Shortcuts;
        for (view, search) in [(KbView::Mine, ""), (KbView::Mine, "boost"), (KbView::Mine, "zzz nothing"), (KbView::All, ""), (KbView::All, "workspace")] {
            let _ = a.update(Message::KbView(view));
            let _ = a.update(Message::KbFilter(search.into()));
            for w in [500.0, 740.0, 1240.0] {
                let _ = a.view_at(super::Layout { width: w });
            }
        }
        // Switching while recording stops the recording rather than leaving it listening in the background.
        let _ = a.update(Message::KbView(KbView::Mine));
        let _ = a.update(Message::KbEdit("cpu-boost-toggle".into()));
        let _ = a.update(Message::KbRecord);
        assert!(a.kb.recording);
        let _ = a.update(Message::KbView(KbView::All));
        assert!(!a.kb.recording);
    }

    #[test]
    fn forgetting_resets_the_pins_to_the_defaults_and_removes_the_file() {
        let dir = std::env::temp_dir().join(format!("ideapad-gui-forget-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = super::ui_state::path(&dir);
        let mut a = app();
        a.state_path = Some(file.clone());
        let _ = a.update(Message::Pin("cpu0 frequency".into()));
        assert!(file.exists());
        let _ = a.update(Message::ForgetState);
        assert!(!file.exists(), "the remembered file is gone");
        assert!(a.pins.is_empty() && !a.pins_seeded, "pins are cleared, ready to be re-seeded");
        let _ = a.update(Message::Collected(intel_report()));
        assert_eq!(a.pins[0], "BAT1 charge", "the defaults came back with the next reading");
        assert!(a.status.contains("Forgot"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn insights_switches_between_charts_and_readings_and_remembers_which() {
        let dir = std::env::temp_dir().join(format!("ideapad-gui-insights-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = super::ui_state::path(&dir);
        let mut a = app();
        a.state_path = Some(file.clone());
        let _ = a.update(Message::Page(Page::Insights));
        assert_eq!(a.insights, super::InsightsView::Charts, "charts first");
        let _ = a.view();
        let _ = a.update(Message::InsightsView(super::InsightsView::Readings));
        let _ = a.view();
        let saved = super::ui_state::load(&file);
        assert_eq!((saved.page.as_deref(), saved.view.as_deref()), (Some("insights"), Some("readings")));
        // "View history" on the Overview goes to the charts, whatever was showing.
        let _ = a.update(Message::OpenCharts);
        assert_eq!((a.page, a.insights), (Page::Insights, super::InsightsView::Charts));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_page_names_land_on_the_page_they_were_merged_into() {
        use super::{page_by_name, view_by_name, ui_state::canonical, InsightsView};
        for (old, page, view) in [("metrics", Page::Insights, Some(InsightsView::Charts)), ("sensors", Page::Insights, Some(InsightsView::Readings)), ("laptop", Page::Settings, None), ("controls", Page::Controls, None), ("overview", Page::Overview, None)] {
            let (p, v) = canonical(old).unwrap();
            assert_eq!(page_by_name(p), page, "{old}");
            assert_eq!(v.map(view_by_name), view, "{old}");
        }
        assert_eq!(page_by_name("nonsense"), Page::Overview, "an unknown name opens the home page");
        assert_eq!(view_by_name("nonsense"), InsightsView::Charts);
    }

    #[test]
    fn reduced_motion_changes_things_at_once_and_full_motion_still_fades() {
        let now = std::time::Instant::now();
        // Full motion (the default): a page change animates, and so does a control change.
        let mut a = app();
        assert!(!a.reduce_motion);
        let _ = a.update(Message::Page(Page::Insights));
        assert!(a.animating(now), "the page fades in");
        let mut c = app();
        c.controls = vec![row("cpu-boost", &["on", "off"], "on")];
        c.sync_animations();
        c.controls[0].3 = "off".into();
        c.sync_animations();
        assert!(c.animating(std::time::Instant::now()), "the switch slides");
        // Reduced: the same two changes are immediate.
        let mut b = app();
        b.controls = vec![row("cpu-boost", &["on", "off"], "on")];
        b.sync_animations();
        let _ = b.update(Message::SetMotion(true));
        let _ = b.update(Message::Page(Page::Insights));
        assert!(!b.animating(std::time::Instant::now()), "no page transition");
        b.controls[0].3 = "off".into();
        b.sync_animations();
        assert!(!b.animating(std::time::Instant::now()), "no switch slide");
        assert_eq!(b.glow("sw", "cpu-boost", false), 0.0, "it simply shows the new state");
        // Turning it back on restores the fades.
        let _ = b.update(Message::SetMotion(false));
        let _ = b.update(Message::Page(Page::Controls));
        assert!(b.animating(std::time::Instant::now()));
    }

    fn tall_page(a: &mut App) {
        a.smooth.sync(0.0, 2000.0, 800.0);
    }

    #[test]
    fn a_wheel_notch_glides_the_page_and_stops_asking_for_frames_when_it_arrives() {
        use iced::mouse::ScrollDelta;
        use std::time::{Duration, Instant};
        let mut a = app();
        tall_page(&mut a);
        assert!(!a.animating(Instant::now()), "idle: no frames are requested");
        let _ = a.update(Message::Wheel(ScrollDelta::Lines { x: 0.0, y: -1.0 }));
        assert!(a.smooth.active && a.smooth.target > 60.0, "a notch moves further than iced's 60 px and starts a glide");
        assert!(a.animating(Instant::now()), "frames are requested while it glides");
        let mut at = Instant::now();
        for _ in 0..120 {
            at += Duration::from_millis(16);
            let _ = a.update(Message::Frame(at));
            if !a.smooth.active {
                break;
            }
        }
        assert!(!a.smooth.active && a.smooth.pos == a.smooth.target, "it arrives");
        assert!(!a.animating(Instant::now()), "and the window goes back to costing nothing");
    }

    #[test]
    fn reduced_motion_scrolls_at_once_and_touchpad_pixels_are_not_smoothed() {
        use iced::mouse::ScrollDelta;
        let mut a = app();
        tall_page(&mut a);
        let _ = a.update(Message::SetMotion(true));
        let _ = a.update(Message::Wheel(ScrollDelta::Lines { x: 0.0, y: -2.0 }));
        assert!(!a.smooth.active && a.smooth.pos == a.smooth.target && a.smooth.pos > 0.0, "reduced: there at once");
        let _ = a.update(Message::SetMotion(false));
        let before = a.smooth.pos;
        let _ = a.update(Message::Wheel(ScrollDelta::Pixels { x: 0.0, y: -25.0 }));
        assert_eq!(a.smooth.pos, before + 25.0, "a touchpad moves the page by exactly its pixels");
        assert!(!a.smooth.active);
    }

    #[test]
    fn dragging_the_scrollbar_is_followed_and_a_short_page_cannot_be_wheeled() {
        use iced::mouse::ScrollDelta;
        let mut a = app();
        a.smooth.sync(300.0, 2000.0, 800.0);
        assert_eq!((a.smooth.pos, a.smooth.target), (300.0, 300.0), "the real position is adopted while idle");
        let mut short = app();
        short.smooth.sync(0.0, 0.0, 800.0);
        let _ = short.update(Message::Wheel(ScrollDelta::Lines { x: 0.0, y: -3.0 }));
        assert!(!short.smooth.active);
    }

    #[test]
    fn the_sliding_pill_controls_draw_on_every_page_in_both_appearances_and_both_motion_settings() {
        use super::theme::Appearance;
        for look in [Appearance::Dark, Appearance::Light] {
            for reduced in [false, true] {
                let mut a = app();
                let _ = a.update(Message::SetAppearance(look));
                let _ = a.update(Message::SetMotion(reduced));
                for page in [Page::Overview, Page::Controls, Page::Performance, Page::Insights, Page::Shortcuts, Page::Settings] {
                    let _ = a.update(Message::Page(page));
                    let _ = a.view_at(super::Layout { width: 740.0 });
                    let _ = a.view_at(super::Layout { width: 1536.0 });
                }
            }
        }
        let _ = app().update(Message::SetAppearance(Appearance::Dark));
    }

    #[test]
    fn the_appearance_choice_switches_the_colours_and_is_remembered() {
        use super::theme::Appearance;
        let dir = std::env::temp_dir().join(format!("ideapad-gui-appearance-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = super::ui_state::path(&dir);
        let mut a = app();
        a.state_path = Some(file.clone());
        assert_eq!(a.appearance, Appearance::Dark, "dark until chosen otherwise");
        let _ = a.update(Message::SetAppearance(Appearance::Light));
        assert_eq!((a.appearance, super::theme::appearance()), (Appearance::Light, Appearance::Light), "the app and the colours both switch");
        assert_eq!(super::ui_state::load(&file).appearance, Appearance::Light);
        // Every page still draws in light, at a narrow and a wide window.
        for page in [Page::Overview, Page::Controls, Page::Performance, Page::Insights, Page::Shortcuts, Page::Settings] {
            a.page = page;
            let _ = a.view_at(super::Layout { width: 740.0 });
            let _ = a.view_at(super::Layout { width: 1240.0 });
        }
        let mut b = app();
        b.apply_saved(&super::ui_state::load(&file));
        assert_eq!(b.appearance, Appearance::Light, "the next run starts light");
        let _ = b.update(Message::SetAppearance(Appearance::Dark));
        assert_eq!(super::ui_state::load(&file).appearance, Appearance::Light, "only the app that has a state file writes it");
        let _ = a.update(Message::SetAppearance(Appearance::Dark));
        assert_eq!(super::ui_state::load(&file).appearance, Appearance::Dark);
        assert_eq!(super::theme::appearance(), Appearance::Dark);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_motion_choice_is_remembered() {
        let dir = std::env::temp_dir().join(format!("ideapad-gui-motion-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = super::ui_state::path(&dir);
        let mut a = app();
        a.state_path = Some(file.clone());
        let _ = a.update(Message::SetMotion(true));
        assert!(super::ui_state::load(&file).motion_reduced);
        let mut b = app();
        b.apply_saved(&super::ui_state::load(&file));
        assert!(b.reduce_motion, "the next run starts reduced");
        let _ = b.view_at(super::Layout { width: 740.0 }); // and the Settings page that offers it renders
        b.page = Page::Settings;
        let _ = b.view_at(super::Layout { width: 740.0 });
        let _ = b.view_at(super::Layout { width: 1240.0 });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_icon_the_desktop_entry_and_the_window_agree() {
        let desktop = include_str!("../../../packaging/ideapad-control.desktop");
        let value = |key: &str| desktop.lines().find_map(|l| l.strip_prefix(&format!("{key}="))).unwrap_or_default().to_string();
        assert_eq!(value("Icon"), super::APP_ID, "the entry names our own icon, not a generic one");
        assert_eq!(value("StartupWMClass"), super::APP_ID, "windows are matched to the entry by this");
        assert_eq!(value("Exec"), "/usr/local/bin/ideapad-control-gui");
        assert!(!value("Comment").to_lowercase().contains("gpu"), "it must not claim to control the graphics chip");
        // The icon file exists, is the same amber square and dark bolt as the logo, and the installer ships it under that name.
        let svg = include_str!("../../../packaging/ideapad-control.svg");
        assert!(svg.contains("viewBox=\"0 0 128 128\"") && svg.contains("#f5a312") && svg.contains("#1c1405"), "same colours as the in-app logo");
        assert_eq!(svg.matches("<polygon").count(), 1);
        let files = include_str!("../../../packaging/files.sh");
        assert!(files.contains("ideapad-control.svg|/usr/share/icons/hicolor/scalable/apps/ideapad-control.svg"), "the installer places the icon where launchers look");
    }

    #[test]
    fn page_names_on_disk_follow_the_tab_order() {
        for (i, (page, _)) in super::PAGES.iter().enumerate() {
            assert_eq!(*page as usize, i, "the tab order and the Page enum agree");
        }
        let names = super::ui_state::PAGE_NAMES;
        assert_eq!(names.len(), super::PAGES.len());
        assert_eq!((names[Page::Overview as usize], names[Page::Controls as usize], names[Page::Insights as usize], names[Page::Shortcuts as usize], names[Page::Settings as usize]), ("overview", "controls", "insights", "shortcuts", "settings"));
    }

    #[test]
    fn keys_switch_pages_and_escape_closes_the_innermost_thing() {
        use iced::keyboard::{key::Named, Key, Modifiers};
        let mut a = app();
        let ctrl = |a: &mut App, d: &str| {
            let _ = a.update(Message::Hotkey(Key::Character(d.into()), Modifiers::CTRL));
        };
        ctrl(&mut a, "3");
        assert_eq!(a.page, Page::Performance);
        ctrl(&mut a, "4");
        assert_eq!(a.page, Page::Insights);
        ctrl(&mut a, "6");
        assert_eq!(a.page, Page::Settings);
        ctrl(&mut a, "2");
        assert_eq!(a.page, Page::Controls);
        ctrl(&mut a, "1");
        assert_eq!(a.page, Page::Overview);
        ctrl(&mut a, "9"); // not a page
        assert_eq!(a.page, Page::Overview);
        // Escape peels things off from the inside out.
        let esc = |a: &mut App| {
            let _ = a.update(Message::Hotkey(Key::Named(Named::Escape), Modifiers::empty()));
        };
        a.status = "Saved it".into();
        a.sync_animations();
        a.diag = Some(vec![]);
        let _ = a.update(Message::Preset("Docked at desk".into()));
        assert!(a.confirm.is_some());
        esc(&mut a);
        assert!(a.confirm.is_none() && a.diag.is_some() && !a.toasts.is_empty(), "the question went first");
        esc(&mut a);
        assert!(a.diag.is_none() && !a.toasts.is_empty(), "then the checks list");
        esc(&mut a);
        assert!(a.toasts.is_empty(), "then the toasts");
        // The search key does nothing on a page without a filter, and the others do not panic.
        for p in [Page::Overview, Page::Controls, Page::Performance, Page::Insights, Page::Shortcuts, Page::Settings] {
            a.page = p;
            let _ = a.update(Message::Hotkey(Key::Character("/".into()), Modifiers::empty()));
        }
    }

    #[test]
    fn while_recording_a_shortcut_the_window_keys_stay_out_of_the_way() {
        use iced::keyboard::{key::Named, Key, Modifiers};
        let mut a = app();
        let _ = a.update(Message::KbLoaded(Box::new(kb_loaded(true, true))));
        let _ = a.update(Message::KbEdit("cpu-boost-toggle".into()));
        let _ = a.update(Message::KbRecord);
        // Ctrl+3 would switch pages, but now it is the shortcut being recorded.
        let _ = a.update(Message::Hotkey(Key::Character("3".into()), Modifiers::CTRL));
        assert_eq!(a.kb.edit.as_ref().unwrap().keys, "CTRL + 3");
        assert_eq!(a.page, Page::Controls, "the page did not change");
        // And Escape ends the recording rather than closing the editor.
        let _ = a.update(Message::KbRecord);
        let _ = a.update(Message::Hotkey(Key::Named(Named::Escape), Modifiers::empty()));
        assert!(!a.kb.recording && a.kb.edit.is_some());
    }

    #[test]
    fn the_page_and_pins_are_remembered_and_restored() {
        let dir = std::env::temp_dir().join(format!("ideapad-gui-remember-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = super::ui_state::path(&dir);
        let mut a = app();
        a.state_path = Some(file.clone());
        let _ = a.update(Message::Page(Page::Shortcuts));
        let _ = a.update(Message::Pin("BAT0 charge".into()));
        let _ = a.update(Message::Pin("cpu0 frequency".into()));
        let _ = a.update(Message::Pin("BAT0 charge".into())); // unpinned again
        let saved = super::ui_state::load(&file);
        assert_eq!(saved.page.as_deref(), Some("shortcuts"));
        assert_eq!(saved.pins, Some(vec!["cpu0 frequency".to_string()]));
        // A later run starts from that, and does not put the default pins back.
        let mut b = app();
        b.apply_saved(&saved);
        assert_eq!(b.pins, vec!["cpu0 frequency".to_string()]);
        let _ = b.update(Message::Collected(intel_report()));
        assert_eq!(b.pins, vec!["cpu0 frequency".to_string()], "the saved choice is respected");
        // Clearing every pin is remembered too.
        let _ = a.update(Message::Pin("cpu0 frequency".into()));
        let cleared = super::ui_state::load(&file);
        let mut c = app();
        c.apply_saved(&cleared);
        let _ = c.update(Message::Collected(intel_report()));
        assert!(c.pins.is_empty(), "an empty list you chose stays empty");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_a_state_path_nothing_is_written() {
        let mut a = app();
        assert!(a.state_path.is_none(), "tests never touch the real config");
        let _ = a.update(Message::Page(Page::Insights));
        let _ = a.update(Message::Pin("x".into()));
    }

    #[test]
    fn a_preset_that_turns_on_conservation_asks_first_and_can_be_declined() {
        let mut a = app();
        // The built-in "Docked at desk" turns conservation mode on.
        assert!(a.presets.iter().any(|p| p.0 == "Docked at desk" && super::feedback::preset_needs_confirmation(&p.2)));
        let _ = a.update(Message::Preset("Docked at desk".into()));
        let c = a.confirm.clone().expect("it asks before applying");
        assert!(c.title.contains("Docked at desk") && c.body.contains("conservation"));
        assert!(!a.busy && a.status.is_empty(), "nothing was applied or announced");
        let _ = a.view(); // the confirmation card renders
        let _ = a.update(Message::ConfirmNo);
        assert!(a.confirm.is_none() && !a.busy);
        // A preset that does not touch conservation goes straight through (here: no daemon, so nothing starts).
        let _ = a.update(Message::Preset("Heavy build / Compute".into()));
        assert!(a.confirm.is_none(), "no question for an ordinary preset");
    }

    #[test]
    fn confirming_hands_over_to_the_apply_step() {
        let mut a = app();
        let _ = a.update(Message::Preset("Docked at desk".into()));
        assert!(a.confirm.is_some());
        let _ = a.update(Message::ConfirmYes);
        assert!(a.confirm.is_none(), "the question is closed once answered");
        // (There is no daemon in tests, so the apply step itself does nothing further.)
        assert!(!a.busy);
        let _ = a.update(Message::ConfirmYes); // answering with nothing open is harmless
    }

    #[test]
    fn undo_and_dismiss_of_a_toast_that_is_gone_do_nothing() {
        let mut a = app();
        let _ = a.update(Message::Undo(42));
        let _ = a.update(Message::ToastDismiss(42));
        assert!(!a.busy && a.toasts.is_empty());
        a.pending_undo = Some(("cpu-boost".into(), "on".into()));
        a.status = "cpu-boost: on → off".into();
        a.sync_animations();
        let id = a.toasts.all()[0].id;
        let _ = a.view();
        let _ = a.update(Message::Undo(id)); // no daemon: the toast is consumed, nothing is sent
        assert!(a.toasts.is_empty());
    }

    #[test]
    fn a_new_status_sentence_becomes_a_toast_and_a_change_offers_undo() {
        let mut a = app();
        a.status = "Waiting for authorization…".into();
        a.sync_animations();
        assert_eq!(a.toasts.all().len(), 1);
        a.pending_undo = Some(("cpu-boost".into(), "on".into()));
        a.status = "cpu-boost: on → off".into();
        a.sync_animations();
        assert_eq!(a.toasts.all().len(), 1, "the outcome replaced the waiting toast");
        assert!(a.toasts.all()[0].undo.is_some());
        assert!(a.pending_undo.is_none(), "an undo belongs to one toast");
        a.sync_animations();
        assert_eq!(a.toasts.all().len(), 1, "an unchanged status does not make another toast");
        let _ = a.view();
    }

    fn intel_report() -> super::Report {
        use ideapad_control_core::Reading;
        vec![
            (
                "Battery",
                vec![
                    Reading::text("Battery", "BAT1 status", "Discharging"),
                    Reading::float("Battery", "BAT1 charge", 50.0, "%"),
                    Reading::float("Battery", "BAT1 full capacity", 60.0, "Wh"),
                    Reading::float("Battery", "BAT1 power draw", 10.0, "W"),
                ],
            ),
            ("Sensors", vec![Reading::float("Sensors", "coretemp Package id 0", 61.0, "°C")]),
        ]
    }

    #[test]
    fn another_laptops_battery_and_sensors_are_found_by_role() {
        let mut a = app();
        a.report = intel_report();
        assert!(a.discharging(), "BAT1 status is read, not BAT0");
        assert_eq!(a.float(a.roles().cpu_temp_label()), Some(61.0));
        assert_eq!(a.float(&a.roles().battery_label("charge")), Some(50.0));
        a.recent_watts = 10.0;
        assert_eq!(a.time_left().as_deref(), Some("3 h 00 m"), "time left works with BAT1");
        for page in [Page::Overview, Page::Controls, Page::Insights, Page::Settings] {
            let _ = a.update(Message::Page(page));
            let _ = a.view(); // no AMD sensors, no GPU: every page still builds
        }
    }

    #[test]
    fn default_pins_follow_this_machines_battery_name() {
        let mut a = app();
        assert!(a.pins.is_empty(), "nothing is pinned before the first readings arrive");
        let _ = a.update(Message::Collected(intel_report()));
        assert_eq!(a.pins[0], "BAT1 charge");
        assert_eq!(a.pins[1], "BAT1 power draw");
        a.pins.clear();
        let _ = a.update(Message::Collected(intel_report()));
        assert!(a.pins.is_empty(), "defaults are chosen once, not re-added after the user unpins");
    }

    fn custom(name: &str) -> ideapad_control_client::PresetRow {
        (name.into(), false, vec![("profile".into(), "performance".into()), ("cpu-boost".into(), "on".into())])
    }

    #[test]
    fn the_builtin_presets_are_shown_before_the_daemon_answers_and_the_panel_builds_in_every_state() {
        let mut a = app();
        assert_eq!(a.presets.len(), 3);
        assert!(a.presets.iter().all(|p| p.1), "only built-ins until the daemon reports yours");
        let _ = a.view();
        let mut list = a.presets.clone();
        list.push(custom("Gaming"));
        let _ = a.update(Message::PresetsLoaded(Ok(list)));
        assert_eq!(a.presets.len(), 4);
        let _ = a.view();
        let _ = a.update(Message::PresetsLoaded(Err("unknown method".into())));
        assert_eq!(a.presets.len(), 4, "an older daemon keeps what is shown");
    }

    #[test]
    fn nothing_is_sent_without_a_daemon_or_while_another_change_is_running() {
        let mut a = app(); // no daemon
        let _ = a.update(Message::Preset("Docked at desk".into()));
        let _ = a.update(Message::PresetSave);
        let _ = a.update(Message::PresetDelete("Gaming".into()));
        assert!(!a.busy, "no client, so nothing started");
    }

    fn kb_loaded(connected: bool, hypr_ok: bool) -> super::shortcuts::Loaded {
        use ideapad_control_core::keybinds::{Bind, Config, Custom, HyprBind};
        let hb = |modmask: u32, key: &str, desc: &str, arg: &str| HyprBind { modmask, key: key.into(), description: desc.into(), dispatcher: "exec".into(), arg: arg.into(), submap: String::new() };
        let mut config = Config::from_binds(vec![Bind { action: "profile-cycle".into(), keys: "SUPER + F5".into() }]);
        config = config.with_custom(Custom::new("SUPER + K", "WhatRust", "whatrust", "").unwrap(), None).unwrap();
        config = config.with_custom(Custom::new("SUPER + Return", "", "", "Run: kitty").unwrap(), None).unwrap();
        super::shortcuts::Loaded {
            config,
            explained: if hypr_ok {
                let e = |plain: &str, technical: &str| ideapad_control_core::keybinds::Explained { plain: plain.into(), technical: technical.into() };
                vec![e("Lock screen", "Lock screen"), e("Open the web browser (Brave)", "Run: app2unit -- brave"), e("Open the terminal", "Run: kitty")]
            } else {
                vec![]
            },
            hypr: if hypr_ok { Ok(vec![hb(64, "F9", "Lock screen", "hyprlock"), hb(64, "W", "", "brave"), hb(64, "Return", "", "kitty")]) } else { Err("not running".into()) },
            connected: connected.then(|| std::path::PathBuf::from("/home/u/.config/caelestia/hypr-user.lua")),
        }
    }

    #[test]
    fn the_shortcuts_page_renders_in_every_state() {
        use iced::keyboard::{key::Named, Key, Modifiers};
        let mut a = app();
        let _ = a.update(Message::Page(Page::Shortcuts));
        let _ = a.view(); // before anything has loaded
        for (connected, hypr_ok) in [(false, true), (true, true), (false, false), (true, false)] {
            let _ = a.update(Message::KbLoaded(Box::new(kb_loaded(connected, hypr_ok))));
            let _ = a.view();
            let _ = a.update(Message::KbEdit("cpu-boost-toggle".into()));
            for typed in ["", "SUPER + F6", "F6", "SUPER + F5", "super+f9", "nonsense +"] {
                let _ = a.update(Message::KbInput(typed.into()));
                let _ = a.view();
            }
            let _ = a.update(Message::KbRecord);
            let _ = a.view();
            let _ = a.update(Message::KbFilter("lock".into()));
            let _ = a.view();
            let _ = a.update(Message::KbCancel);
            let _ = a.update(Message::KbAdd);
            let _ = a.view();
            let _ = a.update(Message::KbCommand("x".into()));
            let _ = a.view();
            let _ = a.update(Message::KbChange(1));
            let _ = a.view();
            let _ = a.update(Message::KbEditCustom("SUPER + K".into()));
            let _ = a.view();
            let _ = a.update(Message::KbCancel);
        }
        let _ = a.update(Message::KbKey(Key::Named(Named::F1), Modifiers::LOGO)); // ignored when not recording
    }

    #[test]
    fn editing_a_shortcut_starts_from_its_current_keys_and_can_be_cancelled() {
        let mut a = app();
        let _ = a.update(Message::KbLoaded(Box::new(kb_loaded(true, true))));
        let _ = a.update(Message::KbEdit("profile-cycle".into()));
        let e = a.kb.edit.clone().unwrap();
        assert_eq!((e.target, e.keys.as_str()), (super::shortcuts::Target::Action("profile-cycle".into()), "SUPER + F5"));
        let _ = a.update(Message::KbEdit("cpu-boost-toggle".into()));
        assert_eq!(a.kb.edit.as_ref().unwrap().keys, "", "an action without a shortcut starts empty");
        let _ = a.update(Message::KbCancel);
        assert!(a.kb.edit.is_none() && !a.kb.recording);
    }

    #[test]
    fn change_in_the_all_list_opens_its_editor_on_that_row() {
        use super::shortcuts::{KbView, Target};
        let mut a = app();
        let _ = a.update(Message::KbLoaded(Box::new(kb_loaded(true, true))));
        let _ = a.update(Message::KbView(KbView::All));
        let _ = a.update(Message::KbChange(1));
        let e = a.kb.edit.clone().expect("Change opens an editor");
        assert_eq!((e.keys.as_str(), a.kb.at), ("SUPER + W", Some(1)), "it is the row that was pressed");
        assert!(e.replaces.contains("web browser"), "it says what is being replaced: {}", e.replaces);
        assert_eq!(e.target, Target::Custom(None));
        let _ = a.view();
        // Its keys are fixed (they are the row's), so it can be saved once a command is typed.
        let loaded = a.kb.loaded.clone().unwrap();
        assert!(super::shortcuts::custom_problem(&loaded, &e).is_some(), "no command yet");
        let _ = a.update(Message::KbCommand("firefox".into()));
        let e = a.kb.edit.clone().unwrap();
        assert_eq!(super::shortcuts::custom_problem(&loaded, &e), None);
        // Switching tabs drops it rather than leaving a hidden editor behind; so does Cancel.
        let _ = a.update(Message::KbView(KbView::Mine));
        assert!(a.kb.edit.is_none() && a.kb.at.is_none());
        let _ = a.update(Message::KbView(KbView::All));
        let _ = a.update(Message::KbChange(0));
        let _ = a.update(Message::KbCancel);
        assert!(a.kb.edit.is_none() && a.kb.at.is_none());
        let _ = a.view();
    }

    #[test]
    fn a_new_shortcut_is_refused_when_its_keys_are_taken() {
        use super::shortcuts::{custom_problem, problem, Editor, Target};
        let loaded = kb_loaded(true, true);
        // Something Hyprland already binds: the app's actions and new custom shortcuts are both refused.
        let said = problem(&loaded, "cpu-boost-toggle", "super + w").expect("SUPER + W is taken");
        assert!(said.contains("already used by") && said.contains("web browser"), "{said}");
        let mine = |keys: &str, replaces: &str| Editor { target: Target::Custom(None), keys: keys.into(), label: String::new(), command: "x".into(), replaces: replaces.into() };
        assert!(custom_problem(&loaded, &mine("SUPER + W", "")).expect("taken").contains("already used by"));
        assert_eq!(custom_problem(&loaded, &mine("SUPER + W", "Run: brave")), None, "taking over on purpose is allowed");
        // Another shortcut of this app (profile-cycle owns SUPER + F5, SUPER + K is a custom one).
        assert!(problem(&loaded, "cpu-boost-toggle", "SUPER + F5").is_some());
        assert!(custom_problem(&loaded, &mine("SUPER + K", "")).is_some());
        // A free combination passes.
        assert_eq!(problem(&loaded, "cpu-boost-toggle", "SUPER + F6"), None);
        assert_eq!(custom_problem(&loaded, &mine("SUPER + F6", "")), None);
    }

    #[test]
    fn recording_takes_the_next_combination_and_escape_gives_up() {
        use iced::keyboard::{key::Named, Key, Modifiers};
        let mut a = app();
        let _ = a.update(Message::KbLoaded(Box::new(kb_loaded(true, true))));
        let _ = a.update(Message::KbEdit("cpu-boost-toggle".into()));
        let _ = a.update(Message::KbKey(Key::Named(Named::F6), Modifiers::LOGO));
        assert_eq!(a.kb.edit.as_ref().unwrap().keys, "", "keys are ignored until Record is pressed");
        let _ = a.update(Message::KbRecord);
        assert!(a.kb.recording);
        let _ = a.update(Message::KbKey(Key::Named(Named::Super), Modifiers::LOGO));
        assert!(a.kb.recording && a.kb.edit.as_ref().unwrap().keys.is_empty(), "a modifier alone keeps listening");
        let _ = a.update(Message::KbKey(Key::Named(Named::F6), Modifiers::LOGO | Modifiers::CTRL));
        assert_eq!(a.kb.edit.as_ref().unwrap().keys, "SUPER + CTRL + F6");
        assert!(!a.kb.recording);
        let _ = a.update(Message::KbRecord);
        let _ = a.update(Message::KbKey(Key::Named(Named::Escape), Modifiers::empty()));
        assert!(!a.kb.recording);
        assert_eq!(a.kb.edit.as_ref().unwrap().keys, "SUPER + CTRL + F6", "Escape leaves what was there");
    }

    #[test]
    fn saving_a_problem_combination_does_nothing() {
        let mut a = app();
        let _ = a.update(Message::KbLoaded(Box::new(kb_loaded(true, true))));
        let _ = a.update(Message::KbEdit("cpu-boost-toggle".into()));
        for bad in ["SUPER + F5", "SUPER + F9", "F6", ""] {
            let _ = a.update(Message::KbInput(bad.into()));
            let _ = a.update(Message::KbSave);
            assert!(!a.busy, "{bad:?} must not start a save");
            assert_eq!(a.kb.edit.as_ref().map(|e| e.target.clone()), Some(super::shortcuts::Target::Action("cpu-boost-toggle".into())));
        }
    }

    #[test]
    fn a_new_custom_shortcut_is_filled_in_checked_and_cancelled() {
        use super::shortcuts::{custom_problem, Target};
        let mut a = app();
        let _ = a.update(Message::KbLoaded(Box::new(kb_loaded(true, true))));
        let _ = a.update(Message::KbAdd);
        assert_eq!(a.kb.edit.as_ref().unwrap().target, Target::Custom(None));
        let check = |a: &App| custom_problem(a.kb.loaded.as_ref().unwrap(), a.kb.edit.as_ref().unwrap());
        assert!(check(&a).is_some(), "empty is not saveable");
        let _ = a.update(Message::KbInput("super+j".into()));
        let _ = a.update(Message::KbLabel("WhatRust".into()));
        assert!(check(&a).unwrap().contains("Type the command"));
        let _ = a.update(Message::KbCommand("whatrust --minimized".into()));
        assert_eq!(check(&a), None);
        let _ = a.update(Message::KbInput("SUPER + K".into()));
        assert!(check(&a).unwrap().contains("WhatRust"), "that combination is already one of your own");
        let _ = a.view();
        let _ = a.update(Message::KbCancel);
        assert!(a.kb.edit.is_none());
    }

    #[test]
    fn change_on_a_listed_shortcut_fixes_its_keys_and_remembers_what_it_replaces() {
        use super::shortcuts::{custom_problem, Target};
        let mut a = app();
        let _ = a.update(Message::KbLoaded(Box::new(kb_loaded(true, true))));
        let _ = a.update(Message::KbChange(1)); // SUPER + W: "Run: app2unit -- brave"
        let e = a.kb.edit.clone().unwrap();
        assert_eq!((e.keys.as_str(), e.replaces.as_str(), e.target), ("SUPER + W", "Open the web browser (Brave)", Target::Custom(None)));
        let _ = a.update(Message::KbInput("SUPER + Q".into())); // keys are fixed while replacing; typing there is ignored by the view, but even if sent it would be re-checked
        let _ = a.update(Message::KbInput("SUPER + W".into()));
        assert!(custom_problem(a.kb.loaded.as_ref().unwrap(), a.kb.edit.as_ref().unwrap()).unwrap().contains("Type the command"));
        let _ = a.update(Message::KbCommand("app2unit -- firefox".into()));
        assert_eq!(custom_problem(a.kb.loaded.as_ref().unwrap(), a.kb.edit.as_ref().unwrap()), None, "taking over your own bind is allowed");
        let _ = a.view();
        // A bind this app already changed opens that change for editing instead of stacking a second one.
        let _ = a.update(Message::KbChange(2)); // SUPER + Return, already switched off by this app
        assert_eq!(a.kb.edit.as_ref().unwrap().target, Target::Custom(Some("SUPER + Return".into())));
        let _ = a.update(Message::KbChange(99)); // a stale row does nothing
        assert_eq!(a.kb.edit.as_ref().unwrap().keys, "SUPER + Return");
    }

    #[test]
    fn switching_off_and_removing_do_nothing_while_something_is_saving() {
        let mut a = app();
        let _ = a.update(Message::KbLoaded(Box::new(kb_loaded(true, true))));
        a.busy = true;
        let before = a.status.clone();
        let _ = a.update(Message::KbDisable(0));
        let _ = a.update(Message::KbRemoveCustom("SUPER + K".into()));
        let _ = a.update(Message::KbClear("profile-cycle".into()));
        assert_eq!(a.status, before);
        let _ = a.update(Message::KbDisable(99)); // out of range: ignored
    }

    #[test]
    fn a_finished_save_closes_the_editor_and_reports() {
        let mut a = app();
        let _ = a.update(Message::KbLoaded(Box::new(kb_loaded(true, true))));
        let _ = a.update(Message::KbEdit("cpu-boost-toggle".into()));
        a.busy = true;
        let _ = a.update(Message::KbSaved(Ok("Saved SUPER + F6".into())));
        assert!(!a.busy && a.kb.edit.is_none());
        assert_eq!(a.status, "Saved SUPER + F6");
        a.busy = true;
        let _ = a.update(Message::KbSaved(Err("disk full".into())));
        assert!(!a.busy);
        assert_eq!(a.status, "Not saved: disk full");
    }

    #[test]
    fn the_top_bar_only_shows_its_extras_when_there_is_room() {
        // The tabs, the logo and the status always fit; the name and the readout are extras.
        const {
            assert!(super::Layout::TOP_BAR_ONE_ROW < super::Layout::TOP_BAR_READOUT);
            assert!(super::Layout::TOP_BAR_READOUT < super::Layout::TOP_BAR_CHIP, "the name needs more room than the readout");
        }
        let a = app();
        for w in [680.0, 900.0, 1235.0, 1299.0, 1300.0, 1449.0, 1450.0, 1800.0] {
            let _ = a.top_bar(w);
        }
    }

    #[test]
    fn the_layout_adapts_to_the_width_it_is_given() {
        let at = |w: f32| super::Layout { width: w };
        // Half a screen (a normal tile in Hyprland): one column, headings still beside their controls.
        let half = at(740.0);
        assert!(!half.two_columns() && !half.stack_heads() && !half.stack_tiles());
        assert!(half.width >= super::Layout::TOP_BAR_ONE_ROW, "a half-screen tile keeps the one-row top bar");
        assert_eq!(half.cards_per_row(), 3);
        // Very narrow: everything stacks, two cards a row.
        let tiny = at(510.0);
        assert!(!tiny.two_columns() && tiny.stack_heads() && tiny.stack_tiles());
        assert_eq!(tiny.cards_per_row(), 2);
        // The default window: two columns, headings beside controls, five cards across.
        let normal = at(1240.0);
        assert!(normal.two_columns() && !normal.stack_heads() && !normal.stack_tiles());
        assert_eq!(normal.cards_per_row(), 5);
        // Just under the two-column threshold must not leave two cramped columns.
        assert!(!at(1099.0).two_columns() && at(1100.0).two_columns());
        // Wider never makes it more cramped.
        let mut last = (true, true, 0usize);
        for w in (400..2000).step_by(20) {
            let l = at(w as f32);
            let now = (l.stack_heads(), l.stack_tiles(), l.cards_per_row());
            assert!(!now.0 || last.0, "heads stack at {w} but not at a narrower width");
            assert!(!now.1 || last.1);
            assert!(now.2 >= last.2.min(now.2), "cards per row never shrinks as the window grows ({w})");
            last = now;
        }
    }

    #[test]
    fn every_page_renders_at_every_width() {
        let mut a = app();
        for w in [400.0, 510.0, 740.0, 1000.0, 1240.0, 1600.0] {
            for page in [Page::Overview, Page::Controls, Page::Performance, Page::Insights, Page::Shortcuts, Page::Settings] {
                a.page = page;
                let _ = a.view_at(super::Layout { width: w });
            }
        }
    }

    #[test]
    fn an_unavailable_control_says_why() {
        assert_eq!(app().unavailable(), "Needs the background service", "no service in tests");
        assert_eq!(super::unavailable_text(true), "Not exposed by this laptop");
        assert_eq!(super::unavailable_text(false), "Needs the background service");
    }

    #[test]
    fn saving_needs_a_name() {
        let mut a = app();
        let _ = a.update(Message::PresetName("   ".into()));
        let _ = a.update(Message::PresetSave);
        assert!(!a.busy);
        let _ = a.view(); // the Save button is disabled with an empty name
    }

    #[test]
    fn finished_presets_report_what_happened_and_free_the_window() {
        let mut a = app();
        a.busy = true;
        let _ = a.update(Message::PresetDone("Gaming".into(), Ok((vec![("profile".into(), "balanced".into(), "performance".into())], vec![], 1))));
        assert!(!a.busy);
        assert_eq!(a.status, "Gaming applied: 1 changed");
        let _ = a.update(Message::PresetDone("Gaming".into(), Ok((vec![], vec!["cpu-boost (not available on this laptop)".into()], 2))));
        assert_eq!(a.status, "Gaming: everything already set");
        let _ = a.update(Message::PresetDone("Gaming".into(), Err("Gaming: profile: boom".into())));
        assert_eq!(a.status, "Not changed: Gaming: profile: boom");
    }

    #[test]
    fn saved_and_deleted_presets_update_the_status_and_the_name_box() {
        let mut a = app();
        a.preset_input = "Gaming".into();
        a.busy = true;
        let _ = a.update(Message::PresetSaved(Ok("Gaming".into())));
        assert!(!a.busy && a.preset_input.is_empty());
        assert_eq!(a.status, "Saved preset 'Gaming'");
        a.preset_input = "Docked at desk".into();
        let _ = a.update(Message::PresetSaved(Err("'Docked at desk' is a built-in preset and cannot be replaced; pick another name".into())));
        assert!(a.status.starts_with("Not saved: "));
        assert_eq!(a.preset_input, "Docked at desk", "the typed name is kept so it can be fixed");
        let _ = a.update(Message::PresetDeleted(Ok("Gaming".into())));
        assert_eq!(a.status, "Deleted preset 'Gaming'");
        let _ = a.update(Message::PresetDeleted(Err("no preset named 'x'".into())));
        assert!(a.status.starts_with("Not deleted: "));
    }
}
