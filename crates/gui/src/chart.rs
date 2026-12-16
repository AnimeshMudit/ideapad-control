//! A small line-chart widget drawn on an iced canvas, plus the pure helpers
//! behind it (axis ranges, gap detection, date formatting) so they can be tested.

use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke, Text};
use iced::{mouse, Color, Pixels, Point, Rectangle, Renderer, Size, Theme};

// ------------------------------------------------------------ pure helpers

/// How the vertical axis is chosen.
#[derive(Clone, Copy, Debug)]
pub enum YRange {
    /// Always this range (e.g. battery percent: 0..100).
    Fixed(f64, f64),
    /// Fit the data, but never show a span smaller than `min_span`.
    /// With `floor_zero`, the bottom is pinned to 0 (for power in watts).
    Auto { min_span: f64, floor_zero: bool },
}

/// Resolve the axis range for the given values. Never returns NaN or an empty span.
pub fn y_range(values: impl Iterator<Item = f64>, r: YRange) -> (f64, f64) {
    match r {
        YRange::Fixed(lo, hi) => (lo, hi),
        YRange::Auto { min_span, floor_zero } => {
            let finite: Vec<f64> = values.filter(|v| v.is_finite()).collect();
            if finite.is_empty() {
                return (0.0, min_span);
            }
            let (mut lo, mut hi) = finite.iter().fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
            let pad = ((hi - lo) * 0.1).max(min_span * 0.05);
            lo -= pad;
            hi += pad;
            if floor_zero {
                lo = 0.0;
            }
            if hi - lo < min_span {
                let mid = (hi + lo) / 2.0;
                lo = if floor_zero { 0.0 } else { mid - min_span / 2.0 };
                hi = if floor_zero { min_span.max(hi) } else { mid + min_span / 2.0 };
            }
            (lo, hi)
        }
    }
}

/// The largest time gap (seconds) that still counts as "continuous": 4x the typical
/// spacing, but at least 30 s. Anything wider (a suspend, a daemon restart) breaks the line.
pub fn gap_threshold(points: &[(f64, f64)]) -> f64 {
    let mut dts: Vec<f64> = points.windows(2).map(|w| w[1].0 - w[0].0).filter(|d| *d > 0.0).collect();
    if dts.is_empty() {
        return 30.0;
    }
    dts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    (dts[dts.len() / 2] * 4.0).max(30.0)
}

/// Split into drawable runs, breaking at missing (NaN) values and at time gaps.
pub fn split_segments(points: &[(f64, f64)], max_gap: f64) -> Vec<Vec<(f64, f64)>> {
    let mut out: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut cur: Vec<(f64, f64)> = Vec::new();
    for &(x, y) in points {
        if !y.is_finite() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if let Some(&(px, _)) = cur.last() {
            if x - px > max_gap {
                out.push(std::mem::take(&mut cur));
            }
        }
        cur.push((x, y));
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// "2026-12-16" for a Unix timestamp (UTC). Civil-from-days algorithm; no date crate needed.
pub fn ymd(ts: u64) -> String {
    let z = (ts / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

/// "-15 min", "-6 h" and similar, for the left edge of a chart.
pub fn span_label(secs: u64) -> String {
    if secs >= 86_400 * 2 {
        format!("-{} d", secs / 86_400)
    } else if secs >= 3600 {
        format!("-{} h", secs / 3600)
    } else {
        format!("-{} min", (secs / 60).max(1))
    }
}

// ------------------------------------------------------------------ widget

pub struct Series {
    pub name: &'static str,
    pub color: Color,
    /// (x = Unix seconds, y = value). NaN values are gaps.
    pub points: Vec<(f64, f64)>,
}

pub struct Chart<'a> {
    /// Holds the drawn geometry; clear it when the data changes (it also resets itself on resize).
    pub cache: &'a canvas::Cache,
    pub series: Vec<Series>,
    pub x_from: f64,
    pub x_to: f64,
    pub x_left_label: String,
    pub y: YRange,
}

const LEFT: f32 = 46.0;
const BOTTOM: f32 = 20.0;
const TOP: f32 = 6.0;
const RIGHT: f32 = 10.0;
const MUTED: Color = crate::theme::MUTED;

impl<'a, Message> canvas::Program<Message> for Chart<'a> {
    type State = ();

    fn draw(&self, _state: &(), renderer: &Renderer, _theme: &Theme, bounds: Rectangle, _cursor: mouse::Cursor) -> Vec<Geometry> {
        // Painted once per data change or resize, then reused for every redraw (hover, clicks, ...).
        vec![self.cache.draw(renderer, bounds.size(), |frame| self.paint(frame, bounds.size()))]
    }
}

impl Chart<'_> {
    fn paint(&self, frame: &mut Frame, size: Size) {
        let started = crate::perf::start();
        self.paint_inner(frame, size);
        crate::perf::end(crate::perf::Kind::Paint, started);
    }

    fn paint_inner(&self, frame: &mut Frame, size: Size) {
        let w = size.width - LEFT - RIGHT;
        let h = size.height - TOP - BOTTOM;
        if w <= 10.0 || h <= 10.0 {
            return;
        }

        let has_data = self.series.iter().any(|s| s.points.iter().any(|p| p.1.is_finite()));
        let (lo, hi) = y_range(self.series.iter().flat_map(|s| s.points.iter().map(|p| p.1)), self.y);
        let span_y = (hi - lo).max(1e-9);
        let span_x = (self.x_to - self.x_from).max(1.0);
        let px = |x: f64| LEFT + (((x - self.x_from) / span_x).clamp(0.0, 1.0) as f32) * w;
        let py = |y: f64| TOP + h - (((y - lo) / span_y).clamp(0.0, 1.0) as f32) * h;

        let label = |frame: &mut Frame, s: String, x: f32, y: f32, align: iced::alignment::Horizontal| {
            frame.fill_text(Text {
                content: s,
                position: Point::new(x, y),
                color: MUTED,
                size: Pixels(11.0),
                align_x: align.into(),
                align_y: iced::alignment::Vertical::Center,
                ..Text::default()
            });
        };

        // horizontal grid + y labels
        for i in 0..=3 {
            let v = lo + span_y * (i as f64) / 3.0;
            let y = py(v);
            frame.stroke(
                &Path::line(Point::new(LEFT, y), Point::new(LEFT + w, y)),
                Stroke::default().with_color(Color { a: 0.10, ..Color::WHITE }).with_width(1.0),
            );
            let text = if span_y >= 10.0 { format!("{v:.0}") } else { format!("{v:.1}") };
            label(frame, text, LEFT - 6.0, y, iced::alignment::Horizontal::Right);
        }
        // x labels
        label(frame, self.x_left_label.clone(), LEFT, TOP + h + 11.0, iced::alignment::Horizontal::Left);
        label(frame, "now".into(), LEFT + w, TOP + h + 11.0, iced::alignment::Horizontal::Right);

        if !has_data {
            label(frame, "No data yet".into(), LEFT + w / 2.0, TOP + h / 2.0, iced::alignment::Horizontal::Center);
            return;
        }

        for s in &self.series {
            let pts: Vec<(f64, f64)> = s.points.iter().copied().filter(|p| p.0 >= self.x_from - 1.0).collect();
            for seg in split_segments(&pts, gap_threshold(&pts)) {
                if seg.len() == 1 {
                    // a lone sample (e.g. right after a gap): draw a dot so it isn't invisible
                    let (x, y) = seg[0];
                    frame.fill(&Path::circle(Point::new(px(x), py(y)), 2.0), s.color);
                    continue;
                }
                let path = Path::new(|b| {
                    b.move_to(Point::new(px(seg[0].0), py(seg[0].1)));
                    for &(x, y) in &seg[1..] {
                        b.line_to(Point::new(px(x), py(y)));
                    }
                });
                frame.stroke(&path, Stroke::default().with_color(s.color).with_width(2.0));
            }
        }
    }
}

/// The app logo: an amber rounded square with a dark lightning bolt.
pub struct Bolt;

impl<Message> canvas::Program<Message> for Bolt {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let (w, h) = (bounds.width, bounds.height);
        frame.fill(&Path::rounded_rectangle(Point::ORIGIN, bounds.size(), 9.0.into()), crate::theme::AMBER);
        let p = |x: f32, y: f32| Point::new(x * w, y * h);
        let bolt = Path::new(|b| {
            b.move_to(p(0.56, 0.16));
            b.line_to(p(0.30, 0.54));
            b.line_to(p(0.47, 0.54));
            b.line_to(p(0.42, 0.84));
            b.line_to(p(0.70, 0.44));
            b.line_to(p(0.53, 0.44));
            b.close();
        });
        frame.fill(&bolt, crate::theme::ON_AMBER);
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_range_is_returned_as_is() {
        assert_eq!(y_range([5.0].into_iter(), YRange::Fixed(0.0, 100.0)), (0.0, 100.0));
    }

    #[test]
    fn auto_range_pads_and_enforces_a_minimum_span() {
        let (lo, hi) = y_range([40.0, 41.0].into_iter(), YRange::Auto { min_span: 10.0, floor_zero: false });
        assert!(hi - lo >= 10.0 - 1e-9, "span was {}", hi - lo);
        assert!(lo < 40.0 && hi > 41.0, "data must sit inside the range");
    }

    #[test]
    fn floor_zero_pins_the_bottom_for_power_charts() {
        let (lo, hi) = y_range([6.0, 9.0].into_iter(), YRange::Auto { min_span: 5.0, floor_zero: true });
        assert_eq!(lo, 0.0);
        assert!(hi > 9.0);
    }

    #[test]
    fn auto_range_survives_empty_and_nan_data() {
        let r = YRange::Auto { min_span: 10.0, floor_zero: false };
        assert_eq!(y_range(std::iter::empty(), r), (0.0, 10.0));
        let (lo, hi) = y_range([f64::NAN, f64::INFINITY].into_iter(), r);
        assert!(lo.is_finite() && hi.is_finite() && hi > lo);
    }

    #[test]
    fn segments_break_at_nan_and_at_time_gaps() {
        let p = [(0.0, 1.0), (1.0, 2.0), (2.0, f64::NAN), (3.0, 4.0), (500.0, 5.0), (501.0, 6.0)];
        let segs = split_segments(&p, 30.0);
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[0].len(), 2);
        assert_eq!(segs[1], vec![(3.0, 4.0)]);
        assert_eq!(segs[2].len(), 2);
    }

    #[test]
    fn gap_threshold_scales_with_sampling_but_has_a_floor() {
        let fast: Vec<_> = (0..10).map(|i| (i as f64, 0.0)).collect();
        assert_eq!(gap_threshold(&fast), 30.0, "1 s spacing still gets the 30 s floor");
        let slow: Vec<_> = (0..10).map(|i| (i as f64 * 60.0, 0.0)).collect();
        assert_eq!(gap_threshold(&slow), 240.0);
        assert_eq!(gap_threshold(&[]), 30.0);
    }

    #[test]
    fn dates_are_correct_including_leap_days() {
        assert_eq!(ymd(0), "1970-01-01");
        assert_eq!(ymd(951_782_400), "2000-02-29"); // leap day in a /400 year
        assert_eq!(ymd(1_709_164_800), "2024-02-29");
        assert_eq!(ymd(1_797_405_043), "2026-12-16");
        assert_eq!(ymd(1_798_675_199), "2026-12-30");
    }

    #[test]
    fn span_labels_pick_sensible_units() {
        assert_eq!(span_label(900), "-15 min");
        assert_eq!(span_label(3600), "-1 h");
        assert_eq!(span_label(86_400), "-24 h");
        assert_eq!(span_label(86_400 * 30), "-30 d");
        assert_eq!(span_label(10), "-1 min");
    }
}
