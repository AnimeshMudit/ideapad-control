//! The Performance page: how fast the processor is running against what it is allowed, what is
//! keeping it busy, and a clock test to see what it really reaches.

use crate::theme::{self, col, MONO};
use crate::{blocking, chip, info_tile, panel, stat_tile, App, Layout, Message, Page};
use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Color, Element, Length, Task};
use ideapad_control_core::bench::{Load, Run, Summary};
use ideapad_control_core::cpu::{self, Core, ProcSample};
use ideapad_control_core::Sysfs;
use std::time::Instant;

const DURATIONS: [(&str, u64); 4] = [("15 s", 15), ("30 s", 30), ("90 s", 90), ("5 min", 300)];
const LOADS: [(&str, Load); 4] = [("One core", Load::One(None)), ("All cores", Load::All), ("Fast cores", Load::Fast), ("Compact cores", Load::Compact)];
const SHOWN_PROGRAMS: usize = 6;
const KEPT_RESULTS: usize = 6;

/// One reading of the processor and the programs using it.
#[derive(Debug, Clone)]
pub struct Snapshot {
    cores: Vec<Core>,
    temp_c: Option<f64>,
    watts: Option<f64>,
    procs: ProcSample,
    at: Instant,
}

impl Snapshot {
    fn take() -> Self {
        let fs = Sysfs::system();
        let mut procs = cpu::proc_sample(&fs);
        // The clock test runs inside this program, so say which one it is.
        if let Some(own) = procs.get_mut(&std::process::id()) {
            own.0 = "IdeaPad Control (this app)".into();
        }
        Snapshot { cores: cpu::cores(&fs), temp_c: cpu::temperature(&fs), watts: cpu::package_watts(&fs), procs, at: Instant::now() }
    }
}

/// A finished (or stopped) test, kept until the window closes so runs can be compared.
#[derive(Debug, Clone)]
pub struct Finished {
    what: String,
    summary: Summary,
    limit_mhz: f64,
}

pub struct State {
    pub load: Load,
    pub core: Option<usize>,
    pub secs: u64,
    pub run: Option<Run>,
    now: Option<Snapshot>,
    busiest: Vec<(String, f64)>,
    results: Vec<Finished>,
    reading: bool,
    /// The program list is a made-up sample (screenshots), so readings must not replace it.
    sample_programs: bool,
    error: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        State { load: Load::One(None), core: None, secs: 30, run: None, now: None, busiest: Vec::new(), results: Vec::new(), reading: false, sample_programs: false, error: None }
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    Read(Box<Snapshot>),
    Load(Load),
    Core(Option<usize>),
    Secs(u64),
    Start,
    Stop,
    /// While a test runs: redraw, and notice when it ends.
    Step,
}

fn ghz(mhz: f64) -> String {
    format!("{:.2} GHz", mhz / 1000.0)
}

fn opt(v: Option<f64>, unit: &str) -> String {
    v.map_or("n/a".into(), |v| format!("{v:.0} {unit}"))
}

impl State {
    /// Finished runs to screenshot (`--demo clock-results`): figures measured on an IdeaPad Slim 5,
    /// and sample program names so a picture never shows what its taker is running.
    pub fn demo_results(&mut self) {
        let r = |what: &str, [peak, settled, average]: [f64; 3], watts: f64| Finished {
            what: what.into(),
            summary: Summary { peak_mhz: peak, average_mhz: average, settled_mhz: settled, hottest_c: Some(100.0), average_watts: Some(watts) },
            limit_mhz: 5090.0,
        };
        self.results = vec![r("All cores · 8 s", [3860.0, 3150.0, 3180.0], 34.0), r("One core · 8 s", [4770.0, 4730.0, 4730.0], 23.0)];
        self.busiest = [("Web browser", 24.0), ("Code editor", 11.0), ("Music player", 4.0), ("IdeaPad Control (this app)", 2.0)].map(|(n, p)| (n.to_string(), p)).to_vec();
        self.sample_programs = true;
    }

    pub fn running(&self) -> bool {
        self.run.is_some()
    }

    fn finish(&mut self) {
        let Some(run) = self.run.take() else { return };
        run.stop();
        if let Some(summary) = run.summary() {
            let what = format!("{} · {:.0} s", run.load.label(), run.elapsed());
            self.results.insert(0, Finished { what, summary, limit_mhz: run.limit_mhz });
            self.results.truncate(KEPT_RESULTS);
        }
    }
}

impl App {
    /// Read the processor again, unless the page is not showing or a read is already under way.
    pub(crate) fn perf_read(&mut self) -> Task<Message> {
        if self.page != Page::Performance || self.perf.reading {
            return Task::none();
        }
        self.perf.reading = true;
        Task::perform(blocking(|| Box::new(Snapshot::take())), |s| Message::Perf(Msg::Read(s)))
    }

    pub(crate) fn perf_update(&mut self, msg: Msg) -> Task<Message> {
        let p = &mut self.perf;
        match msg {
            Msg::Read(now) => {
                p.reading = false;
                if let Some(before) = p.now.as_ref().filter(|_| !p.sample_programs) {
                    let secs = now.at.duration_since(before.at).as_secs_f64();
                    p.busiest = cpu::busiest(&before.procs, &now.procs, secs, SHOWN_PROGRAMS);
                }
                p.now = Some(*now);
            }
            Msg::Load(l) => p.load = l,
            Msg::Core(c) => p.core = c,
            Msg::Secs(s) => p.secs = s,
            Msg::Start if p.run.is_none() => {
                let load = if let Load::One(_) = p.load { Load::One(p.core) } else { p.load };
                match Run::start(Sysfs::system(), load, p.secs) {
                    Ok(run) => {
                        p.run = Some(run);
                        p.error = None;
                    }
                    Err(e) => p.error = Some(e),
                }
            }
            Msg::Start => {}
            Msg::Stop => p.finish(),
            Msg::Step => {
                if p.run.as_ref().is_some_and(Run::finished) {
                    p.finish();
                }
            }
        }
        Task::none()
    }

    pub(crate) fn performance_page(&self, lay: Layout) -> Element<'_, Message> {
        let title = column![
            text("Performance").size(theme::ty::TITLE),
            text("How fast the processor is running, what is using it, and a test of what it can reach.").size(theme::ty::SMALL).color(col().muted),
        ]
        .spacing(4);
        let clocks = self.clock_panel(lay);
        let programs = self.programs_panel(lay);
        let test = self.test_panel(lay);
        if lay.two_columns() {
            column![title, row![column![clocks, test].spacing(16).width(Length::FillPortion(5)), container(programs).width(Length::FillPortion(3))].spacing(16)]
                .spacing(18)
                .into()
        } else {
            column![title, clocks, test, programs].spacing(16).into()
        }
    }

    fn clock_panel(&self, lay: Layout) -> Element<'_, Message> {
        let head = lay.head("Clock speed now", "Against what the current power profile allows.", space::horizontal().width(0).into());
        let Some(now) = self.perf.now.as_ref().filter(|s| !s.cores.is_empty()) else {
            return panel(column![head, text("This laptop has not reported processor clocks yet.").size(theme::ty::SMALL).color(col().faint)].spacing(12));
        };
        let fastest = now.cores.iter().map(|c| c.now_mhz).fold(0.0, f64::max);
        let limit = now.cores.iter().map(|c| c.limit_mhz).fold(0.0, f64::max);
        let max = now.cores.iter().map(|c| c.max_mhz).fold(0.0, f64::max);
        let hot = now.temp_c.is_some_and(|t| t >= crate::overview::HOT_CPU);
        let tiles: Vec<Element<'_, Message>> = vec![
            stat_tile("Fastest core now", ghz(fastest), col().green),
            stat_tile("Allowed by this profile", ghz(limit), if limit + 1.0 < max { col().amber } else { col().text }),
            stat_tile("Temperature", opt(now.temp_c, "°C"), if hot { col().peach } else { col().text }),
            stat_tile("Chip power", now.watts.map_or("n/a".into(), |w| format!("{w:.1} W")), col().text),
        ];
        let tiles: Element<'_, Message> = if lay.stack_tiles() { column(tiles).spacing(8).into() } else { row(tiles).spacing(8).into() };

        let mut body = column![head, tiles].spacing(14);
        if limit + 1.0 < max {
            body = body.push(text(format!("The chip can do {}. The current profile holds it lower.", ghz(max))).size(theme::ty::SMALL).color(col().amber));
        }
        // One line per physical core: the busier of its two threads.
        let mut rows = column![].spacing(6);
        for c in now.cores.iter().filter(|c| c.primary) {
            let kind = if c.fast { "fast" } else { "compact" };
            rows = rows.push(bar_row(format!("cpu{} · {kind}", c.id), c.now_mhz, max, c.limit_mhz));
        }
        panel(body.push(rows))
    }

    fn programs_panel(&self, lay: Layout) -> Element<'_, Message> {
        let head = lay.head("Busiest programs", "Share of one core. 100% is one core fully busy.", space::horizontal().width(0).into());
        let mut body = column![head].spacing(12);
        let draw = self.float(&self.roles().battery_label("power draw"));
        body = body.push(match draw.filter(|_| self.discharging()) {
            Some(w) => info_tile("Drawing from the battery", format!("{w:.1} W")),
            None => info_tile("Drawing from the battery", "not discharging".into()),
        });
        if self.perf.busiest.is_empty() {
            body = body.push(text("Measuring…").size(theme::ty::SMALL).color(col().faint));
        }
        let top = self.perf.busiest.first().map_or(100.0, |p| p.1).max(100.0);
        for (name, pct) in &self.perf.busiest {
            body = body.push(column![
                row![text(name.as_str()).size(theme::ty::SMALL), space::horizontal(), text(format!("{pct:.0}%")).size(theme::ty::SMALL).font(MONO).color(col().muted)],
                meter(*pct / top, col().amber),
            ]
            .spacing(4));
        }
        panel(body)
    }

    fn test_panel(&self, lay: Layout) -> Element<'_, Message> {
        let p = &self.perf;
        let head = lay.head("Clock test", "Keeps cores busy and records how fast they really run. Changes no setting.", space::horizontal().width(0).into());
        let cores = p.now.as_ref().map(|s| s.cores.as_slice()).unwrap_or(&[]);
        let idle = p.run.is_none();

        let mut loads = row![].spacing(8);
        for (label, load) in LOADS {
            // Fast and compact only mean something on a chip with two kinds of core.
            if matches!(load, Load::Fast | Load::Compact) && cores.iter().all(|c| c.fast) {
                continue;
            }
            loads = loads.push(chip(label, p.load == load, Message::Perf(Msg::Load(load))));
        }
        let mut body = column![head, choice("Load", loads.wrap().into())].spacing(14);
        if p.load == Load::One(None) {
            let mut which = row![chip("Automatic", p.core.is_none(), Message::Perf(Msg::Core(None)))].spacing(8);
            for c in cores.iter().filter(|c| c.primary) {
                let label = format!("cpu{}{}", c.id, if c.fast { "" } else { " (compact)" });
                which = which.push(
                    button(text(label).size(theme::ty::SMALL)).padding([6, 14]).style(theme::chip_button(p.core == Some(c.id))).on_press(Message::Perf(Msg::Core(Some(c.id)))),
                );
            }
            body = body.push(choice("Which core", which.wrap().into()));
        }
        let mut lengths = row![].spacing(8);
        for (label, secs) in DURATIONS {
            lengths = lengths.push(chip(label, p.secs == secs, Message::Perf(Msg::Secs(secs))));
        }
        body = body.push(choice("Length", lengths.wrap().into()));

        let (label, msg) = if idle { ("Start test", Msg::Start) } else { ("Stop", Msg::Stop) };
        let go = button(text(label).size(theme::ty::BODY)).padding([8, 20]).style(theme::chip_button(true)).on_press(Message::Perf(msg));
        let status: Element<'_, Message> = match &p.run {
            Some(run) => {
                let live = run.latest().map_or("starting…".to_string(), |s| format!("{} · {} · {}", ghz(s.mhz), opt(s.temp_c, "°C"), opt(s.watts, "W")));
                column![
                    text(format!("{:.0} of {} s · {live}", run.elapsed(), run.secs)).size(theme::ty::SMALL).font(MONO),
                    meter(run.elapsed() / run.secs as f64, col().green),
                ]
                .spacing(6)
                .width(Length::Fill)
                .into()
            }
            None => text("Expect the fan to spin up and the laptop to get warm. On battery it also drains faster.").size(theme::ty::SMALL).color(col().muted).width(Length::Fill).into(),
        };
        body = body.push(row![go, status].spacing(14).align_y(Alignment::Center));
        if let Some(e) = &p.error {
            body = body.push(text(e.as_str()).size(theme::ty::SMALL).color(col().peach));
        }

        for r in &p.results {
            let s = r.summary;
            let tiles: Vec<Element<'_, Message>> = vec![
                stat_tile("Peak", ghz(s.peak_mhz), col().green),
                stat_tile("Settled", ghz(s.settled_mhz), col().text),
                stat_tile("Average", ghz(s.average_mhz), col().text),
                stat_tile("Hottest", opt(s.hottest_c, "°C"), col().text),
                stat_tile("Avg power", opt(s.average_watts, "W"), col().text),
            ];
            let tiles: Element<'_, Message> = if lay.stack_tiles() { column(tiles).spacing(8).into() } else { row(tiles).spacing(8).into() };
            body = body.push(column![text(format!("{} · limit {}", r.what, ghz(r.limit_mhz))).size(theme::ty::SMALL).color(col().muted), tiles].spacing(6));
        }
        panel(body)
    }
}

fn choice<'a>(label: &'a str, chips: Element<'a, Message>) -> Element<'a, Message> {
    row![text(label).size(theme::ty::SMALL).color(col().muted).width(Length::Fixed(90.0)), chips].spacing(10).align_y(Alignment::Center).into()
}

/// A thin bar filled to `share` (0..=1).
fn meter<'a>(share: f64, color: Color) -> Element<'a, Message> {
    let filled = (share.clamp(0.0, 1.0) * 1000.0).round() as u16;
    let part = |portion: u16, color: Option<Color>| {
        container(space::vertical())
            .width(Length::FillPortion(portion))
            .height(6)
            .style(move |_| container::Style { background: color.map(iced::Background::Color), border: iced::Border { radius: 3.0.into(), ..Default::default() }, ..Default::default() })
    };
    // A zero portion would be treated as "shrink", so leave that side out.
    let mut bar = row![].width(Length::Fill);
    if filled > 0 {
        bar = bar.push(part(filled, Some(color)));
    }
    if filled < 1000 {
        bar = bar.push(part(1000 - filled, None));
    }
    container(bar).width(Length::Fill).style(theme::inset).into()
}

/// A core's clock as a bar on the chip's full range, with its limit in words.
fn bar_row<'a>(name: String, now: f64, max: f64, limit: f64) -> Element<'a, Message> {
    row![
        text(name).size(theme::ty::CAPTION).font(MONO).color(col().muted).width(Length::Fixed(110.0)),
        meter(now / max.max(1.0), col().green),
        text(format!("{} of {}", ghz(now), ghz(limit))).size(theme::ty::CAPTION).font(MONO).width(Length::Fixed(150.0)),
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .into()
}
