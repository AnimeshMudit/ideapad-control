//! Eased wheel scrolling.
//!
//! iced's scrollable moves a fixed 60 px per wheel notch and jumps there at once. Here each notch moves the
//! page a little further (about what GTK and browsers do) and the page glides to where the wheel sent it.
//! Touchpads send pixel deltas and already smooth and coast on their own, so those are applied as they come.

/// Seconds for the page to cover about two thirds of the way to where the wheel sent it.
pub const TAU: f32 = 0.075;
/// Closer than this many pixels counts as arrived.
const SETTLE: f32 = 0.5;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Smooth {
    /// Where the page is drawn now, in pixels from the top.
    pub pos: f32,
    /// Where the wheel has sent it.
    pub target: f32,
    /// The furthest the page can scroll (content height minus the visible height).
    pub max: f32,
    /// The visible height.
    pub view: f32,
    /// The page is still gliding.
    pub active: bool,
}

impl Smooth {
    /// Pixels one wheel notch moves: more in a taller window (like GTK), within a comfortable range.
    pub fn notch_px(&self) -> f32 {
        (self.view.max(1.0).powf(2.0 / 3.0) * 1.2).clamp(90.0, 180.0)
    }

    /// Take the real position and size from the page. While gliding the page is where we put it, so only the
    /// limits are taken.
    pub fn sync(&mut self, offset: f32, max: f32, view: f32) {
        self.max = max.max(0.0);
        self.view = view;
        if self.active {
            self.target = self.target.clamp(0.0, self.max);
        } else {
            self.pos = offset;
            self.target = offset;
        }
    }

    /// The wheel turned `lines` notches (positive is up).
    pub fn notch(&mut self, lines: f32) {
        self.target = (self.target - lines * self.notch_px()).clamp(0.0, self.max);
        self.active = (self.target - self.pos).abs() > SETTLE;
    }

    /// A touchpad moved the page by `px` pixels (positive is up): apply it at once.
    pub fn jump(&mut self, px: f32) -> f32 {
        self.pos = (self.pos - px).clamp(0.0, self.max);
        self.target = self.pos;
        self.active = false;
        self.pos
    }

    /// Go straight to the target (reduced motion).
    pub fn snap(&mut self) -> f32 {
        self.pos = self.target;
        self.active = false;
        self.pos
    }

    /// Advance by `dt` seconds and return where the page should be drawn.
    pub fn step(&mut self, dt: f32) -> f32 {
        let k = 1.0 - (-dt.max(0.0) / TAU).exp();
        self.pos += (self.target - self.pos) * k;
        if (self.target - self.pos).abs() <= SETTLE {
            self.pos = self.target;
            self.active = false;
        }
        self.pos
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Smooth {
        let mut s = Smooth::default();
        s.sync(0.0, 2000.0, 800.0);
        s
    }

    #[test]
    fn a_notch_moves_further_than_iceds_sixty_pixels_and_grows_with_the_window() {
        let s = page();
        assert!(s.notch_px() > 90.0, "{}", s.notch_px());
        let mut tall = page();
        tall.sync(0.0, 2000.0, 1100.0);
        assert!(tall.notch_px() > s.notch_px());
        let mut tiny = page();
        tiny.sync(0.0, 2000.0, 100.0);
        assert_eq!(tiny.notch_px(), 90.0, "never less than 90");
        tiny.sync(0.0, 2000.0, 100_000.0);
        assert_eq!(tiny.notch_px(), 180.0, "never more than 180");
    }

    #[test]
    fn the_page_glides_to_the_target_without_overshooting_and_then_stops() {
        let mut s = page();
        s.notch(-1.0); // one notch down
        let goal = s.target;
        assert!(goal > 90.0 && s.active);
        let mut last = 0.0;
        for _ in 0..200 {
            let y = s.step(1.0 / 60.0);
            assert!(y >= last && y <= goal, "moves forward only, never past the target: {y}");
            last = y;
            if !s.active {
                break;
            }
        }
        assert!(!s.active && s.pos == goal, "arrives exactly, and stops asking for frames");
    }

    #[test]
    fn it_is_most_of_the_way_in_a_fifth_of_a_second() {
        let mut s = page();
        s.notch(-1.0);
        for _ in 0..12 {
            s.step(1.0 / 60.0);
        }
        assert!(s.pos > 0.9 * s.target, "{} of {}", s.pos, s.target);
        assert!(s.pos < s.target, "but it is a glide, not a jump");
    }

    #[test]
    fn several_notches_add_up_and_the_ends_hold() {
        let mut s = page();
        for _ in 0..5 {
            s.notch(-1.0);
        }
        assert!((s.target - 5.0 * s.notch_px()).abs() < 0.01);
        for _ in 0..100 {
            s.notch(-1.0);
        }
        assert_eq!(s.target, 2000.0, "stops at the bottom");
        for _ in 0..100 {
            s.notch(1.0);
        }
        assert_eq!(s.target, 0.0, "stops at the top");
    }

    #[test]
    fn scrolling_past_the_end_does_nothing() {
        let mut s = page();
        s.notch(1.0); // up, at the top already
        assert!(!s.active && s.target == 0.0, "no frames are requested for a notch that goes nowhere");
        let mut short = Smooth::default();
        short.sync(0.0, 0.0, 800.0);
        short.notch(-3.0);
        assert!(!short.active && short.target == 0.0, "a page that fits cannot scroll");
    }

    #[test]
    fn a_reversal_turns_around_from_where_it_is() {
        let mut s = page();
        s.notch(-3.0);
        for _ in 0..6 {
            s.step(1.0 / 60.0);
        }
        let mid = s.pos;
        s.notch(3.0);
        assert_eq!(s.target, 0.0);
        let y = s.step(1.0 / 60.0);
        assert!(y < mid, "heads back up at once");
    }

    #[test]
    fn touchpad_pixels_apply_immediately_and_cancel_a_glide() {
        let mut s = page();
        s.notch(-3.0);
        assert!(s.active);
        let y = s.jump(-40.0);
        assert_eq!(y, 40.0, "moved by exactly the pixels given");
        assert!(!s.active && s.target == y);
        assert_eq!(s.jump(1000.0), 0.0, "and clamped at the top");
    }

    #[test]
    fn the_real_position_is_taken_unless_the_page_is_gliding() {
        let mut s = page();
        s.sync(300.0, 2000.0, 800.0); // the scrollbar was dragged
        assert_eq!((s.pos, s.target), (300.0, 300.0));
        s.notch(-1.0);
        let target = s.target;
        s.sync(5.0, 2000.0, 800.0); // a stale report while gliding
        assert_eq!(s.target, target, "does not yank the glide back");
        s.sync(5.0, 100.0, 800.0); // the page got shorter
        assert_eq!(s.target, 100.0, "but the target stays inside the page");
    }

    #[test]
    fn reduced_motion_snaps() {
        let mut s = page();
        s.notch(-2.0);
        let y = s.snap();
        assert_eq!(y, s.target);
        assert!(!s.active);
    }

    #[test]
    fn a_long_pause_between_frames_still_lands_on_the_target() {
        let mut s = page();
        s.notch(-4.0);
        s.step(5.0);
        assert_eq!(s.pos, s.target);
        assert!(!s.active);
    }
}
