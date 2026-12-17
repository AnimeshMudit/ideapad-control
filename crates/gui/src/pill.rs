//! A row of mutually exclusive options with a pill that slides to the chosen one.
//!
//! The pill sits behind the buttons. Its place comes from how selected each option is right now (the
//! app already eases that per option), so while one fades out and the next fades in the pill travels
//! between them, and with reduced motion it simply is where it belongs.

use iced::widget::text::Wrapping;
use iced::widget::{button, container, row, space, stack, text};
use iced::{Element, Length};

use crate::theme::{self, Look};

/// One option.
pub struct Seg<M> {
    pub label: String,
    /// How selected it is, 0..=1.
    pub glow: f32,
    /// Sent when pressed; `None` for the chosen one, or when changing is not allowed.
    pub press: Option<M>,
}

/// Space between options.
pub fn gap(look: Look) -> f32 {
    match look {
        Look::Accent => 2.0,
        Look::Tab => 4.0,
    }
}

/// Width of one option for a label of this many characters (an estimate: the font is proportional).
pub fn label_width(chars: usize, size: f32, pad_x: f32) -> f32 {
    (chars as f32 * size * 0.56 + 2.0 * pad_x).ceil()
}

pub fn option_height(size: f32) -> f32 {
    (size * 1.3).ceil() + 14.0
}

/// The widths of the options: all the widest one's for `Accent` (so a pill slides by a fixed step), each its own
/// for `Tab`.
pub fn option_widths(chars: &[usize], size: f32, pad_x: f32, look: Look) -> Vec<f32> {
    let own: Vec<f32> = chars.iter().map(|c| label_width(*c, size, pad_x)).collect();
    match look {
        Look::Tab => own,
        Look::Accent => vec![own.iter().copied().fold(0.0, f32::max); own.len()],
    }
}

/// Where the pill is: `(left, width, visibility 0..=1)`. It is a blend of the options by how selected each is, so
/// between two options it is part way along and part way in width. `None` when nothing is selected.
pub fn pill_rect(glows: &[f32], widths: &[f32], gap: f32) -> Option<(f32, f32, f32)> {
    let sum: f32 = glows.iter().sum();
    if sum < 0.02 {
        return None;
    }
    let (mut x, mut left, mut width) = (0.0, 0.0, 0.0);
    for (g, w) in glows.iter().zip(widths) {
        left += g * x;
        width += g * w;
        x += w + gap;
    }
    Some((left / sum, width / sum, sum.min(1.0)))
}

pub fn segmented<'a, M: Clone + 'a>(segs: Vec<Seg<M>>, size: f32, pad_x: f32, look: Look) -> Element<'a, M> {
    let chars: Vec<usize> = segs.iter().map(|s| s.label.chars().count()).collect();
    let widths = option_widths(&chars, size, pad_x, look);
    let h = option_height(size);
    let gap = gap(look);
    let glows: Vec<f32> = segs.iter().map(|s| s.glow).collect();

    let under: Element<'a, M> = match pill_rect(&glows, &widths, gap) {
        Some((left, w, alpha)) => row![space::horizontal().width(Length::Fixed(left)), container(space::vertical()).width(w).height(h).style(theme::pill(look, alpha))].into(),
        None => space::horizontal().into(),
    };
    let buttons = row(segs.into_iter().zip(&widths).map(|(s, w)| {
        let label = container(text(s.label).size(size).wrapping(Wrapping::None)).center(Length::Fill);
        let b = button(label).width(*w).height(h).padding(0).style(theme::pill_option(look, s.glow));
        match s.press {
            Some(m) => b.on_press(m),
            None => b,
        }
        .into()
    }))
    .spacing(gap);

    let total = widths.iter().sum::<f32>() + widths.len().saturating_sub(1) as f32 * gap;
    stack![under, buttons].width(Length::Fixed(total)).height(Length::Fixed(h)).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: [f32; 3] = [100.0, 100.0, 100.0];

    #[test]
    fn the_pill_rests_on_the_chosen_option() {
        assert_eq!(pill_rect(&[0.0, 1.0, 0.0], &W, 2.0), Some((102.0, 100.0, 1.0)));
        assert_eq!(pill_rect(&[1.0, 0.0, 0.0], &W, 2.0), Some((0.0, 100.0, 1.0)));
        assert_eq!(pill_rect(&[0.0, 0.0, 1.0], &W, 2.0), Some((204.0, 100.0, 1.0)));
    }

    #[test]
    fn the_pill_travels_between_two_options_while_they_fade() {
        let (left, w, alpha) = pill_rect(&[0.75, 0.25, 0.0], &W, 2.0).unwrap();
        assert!((left - 25.5).abs() < 1e-4 && w == 100.0 && alpha == 1.0, "a quarter of the way from the first to the second: {left}");
    }

    #[test]
    fn a_pill_between_tabs_of_different_widths_changes_width_as_it_goes() {
        let widths = [60.0, 100.0];
        let (left, w, _) = pill_rect(&[0.5, 0.5], &widths, 4.0).unwrap();
        assert!((left - 32.0).abs() < 1e-4, "half way between 0 and 64: {left}");
        assert!((w - 80.0).abs() < 1e-4, "half way between 60 and 100: {w}");
        assert_eq!(pill_rect(&[0.0, 1.0], &widths, 4.0), Some((64.0, 100.0, 1.0)), "at rest it covers exactly its own option");
    }

    #[test]
    fn with_nothing_chosen_there_is_no_pill() {
        assert_eq!(pill_rect(&[0.0, 0.0, 0.0], &W, 2.0), None);
        assert_eq!(pill_rect(&[], &[], 2.0), None);
    }

    #[test]
    fn segmented_choices_share_a_width_and_tabs_keep_their_own() {
        let chars = [4, 11, 8];
        let equal = option_widths(&chars, 13.0, 16.0, Look::Accent);
        assert!(equal.iter().all(|w| *w == equal[0]) && equal[0] >= label_width(11, 13.0, 16.0));
        let own = option_widths(&chars, 13.0, 16.0, Look::Tab);
        assert!(own[0] < own[2] && own[2] < own[1]);
    }

    #[test]
    fn the_five_tabs_fit_in_the_narrowest_layout() {
        // Stacked top bar below 680 px: the tabs share the row with 16 px of padding on each side.
        let chars: Vec<usize> = ["Overview", "Controls", "Insights", "Shortcuts", "Settings"].iter().map(|s| s.chars().count()).collect();
        let tabs: f32 = option_widths(&chars, 14.0, 11.0, Look::Tab).iter().sum::<f32>() + 4.0 * gap(Look::Tab);
        assert!(tabs + 8.0 + 32.0 <= 500.0, "{tabs} px of tabs");
    }

    #[test]
    fn options_are_tall_enough_to_click() {
        assert!(option_height(13.0) >= 30.0);
        assert!(label_width(1, 13.0, 16.0) >= 32.0);
    }
}
