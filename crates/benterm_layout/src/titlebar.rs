//! The title bar the window draws itself: where the macOS traffic lights
//! sit, how much of the top row they take, and when a press on the empty
//! part of the row moves the window.
//!
//! The window tells AppKit that it moves itself, so AppKit neither drags
//! it from the title bar nor holds back clicks there to tell a drag from a
//! double click. The row then has to start the move on its own, which
//! [`WindowDrag`] decides.

/// The distance of the close button from the left edge of the window.
pub const TRAFFIC_LIGHT_X: f32 = 12.;

/// The distance of the traffic lights from the top of the window, which
/// puts their middle level with the middle of the tab bar.
pub const TRAFFIC_LIGHT_Y: f32 = 14.;

/// Where the space the traffic lights need ends, counted from the left
/// edge of the window, with a gap after the third button.
pub const TRAFFIC_LIGHTS_END: f32 = 82.;

/// The height of the row the traffic lights are in: down to the bottom of
/// the tab bar, which has 4 px and the line around the pane area above it.
pub const TITLEBAR_HEIGHT: f32 = 37.;

/// The space to leave at the left of something whose left edge is `left`
/// from the left edge of the window and that is in the row of the traffic
/// lights. A full-screen window has no traffic lights, and so needs none.
pub fn leading_inset(fullscreen: bool, left: f32) -> f32 {
    if fullscreen {
        0.
    } else {
        (TRAFFIC_LIGHTS_END - left).max(0.)
    }
}

/// The space to leave at the top of something that starts at the top of
/// the window, under the traffic lights.
pub fn top_space(fullscreen: bool) -> f32 {
    if fullscreen { 0. } else { TITLEBAR_HEIGHT }
}

/// A press on the empty part of the title bar, followed until it moves the
/// window or ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowDrag {
    pressed: bool,
}

/// What a press on the empty part of the title bar does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// The window moves if the mouse moves before the button goes up.
    Armed,
    /// A double click, which does what one on the standard title bar does.
    DoubleClick,
}

impl WindowDrag {
    /// The left button went down on the empty part of the row, as the
    /// `click_count`th click in a row.
    pub fn press(&mut self, click_count: usize) -> Press {
        if click_count == 2 {
            self.pressed = false;
            Press::DoubleClick
        } else {
            self.pressed = true;
            Press::Armed
        }
    }

    /// The mouse moved, with the left button down or not. Returns whether
    /// the window is to start moving with the mouse, which it does once
    /// for a press.
    pub fn moved(&mut self, left_button_down: bool) -> bool {
        let start = self.pressed && left_button_down;
        self.pressed = false;
        start
    }

    /// The button went up, or went down somewhere else.
    pub fn release(&mut self) {
        self.pressed = false;
    }

    /// Whether a press is waiting for the mouse to move.
    pub fn is_armed(&self) -> bool {
        self.pressed
    }
}

/// The place of the tab nearest to `x` among tabs laid from left to right,
/// each from its left to its right edge: the tab `x` is on, or else the
/// one whose edge is nearest. A tab dropped there in the bar goes to that
/// place. There is none without tabs.
pub fn nearest_tab(spans: &[(f32, f32)], x: f32) -> Option<usize> {
    let distance = |&(left, right): &(f32, f32)| {
        if x < left {
            left - x
        } else if x > right {
            x - right
        } else {
            0.
        }
    };
    spans
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)))
        .map(|(place, _)| place)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPANS: [(f32, f32); 3] = [(10., 50.), (54., 100.), (104., 130.)];

    #[test]
    fn the_nearest_tab_is_the_one_under_the_mouse() {
        assert_eq!(nearest_tab(&SPANS, 30.), Some(0));
        assert_eq!(nearest_tab(&SPANS, 54.), Some(1));
        assert_eq!(nearest_tab(&SPANS, 130.), Some(2));
    }

    #[test]
    fn between_two_tabs_the_nearer_one_is_the_nearest() {
        assert_eq!(nearest_tab(&SPANS, 51.), Some(0));
        assert_eq!(nearest_tab(&SPANS, 53.), Some(1));
        assert_eq!(nearest_tab(&SPANS, 103.), Some(2));
    }

    #[test]
    fn beyond_the_ends_the_tab_at_that_end_is_the_nearest() {
        assert_eq!(nearest_tab(&SPANS, 0.), Some(0));
        assert_eq!(nearest_tab(&SPANS, 500.), Some(2));
        assert_eq!(nearest_tab(&[], 10.), None);
    }

    #[test]
    fn something_at_the_left_edge_leaves_room_for_the_traffic_lights() {
        assert_eq!(leading_inset(false, 0.), TRAFFIC_LIGHTS_END);
        assert_eq!(leading_inset(false, 49.), TRAFFIC_LIGHTS_END - 49.);
    }

    #[test]
    fn something_right_of_the_traffic_lights_needs_no_room() {
        assert_eq!(leading_inset(false, TRAFFIC_LIGHTS_END), 0.);
        assert_eq!(leading_inset(false, 240.), 0.);
    }

    #[test]
    fn a_full_screen_window_leaves_no_room() {
        assert_eq!(leading_inset(true, 0.), 0.);
        assert_eq!(top_space(true), 0.);
    }

    #[test]
    fn the_top_of_a_window_leaves_the_row_of_the_traffic_lights() {
        assert_eq!(top_space(false), TITLEBAR_HEIGHT);
    }

    #[test]
    fn a_press_and_a_move_start_one_window_move() {
        let mut drag = WindowDrag::default();
        assert_eq!(drag.press(1), Press::Armed);
        assert!(drag.is_armed());
        assert!(drag.moved(true));
        assert!(!drag.moved(true));
        assert!(!drag.is_armed());
    }

    #[test]
    fn a_move_without_a_press_does_not_move_the_window() {
        let mut drag = WindowDrag::default();
        assert!(!drag.moved(true));
        assert!(!drag.moved(false));
    }

    #[test]
    fn a_move_after_the_button_went_up_does_not_move_the_window() {
        let mut drag = WindowDrag::default();
        drag.press(1);
        drag.release();
        assert!(!drag.moved(true));

        // The button went up where the row did not see it.
        drag.press(1);
        assert!(!drag.moved(false));
        assert!(!drag.is_armed());
    }

    #[test]
    fn a_double_click_does_not_wait_for_a_move() {
        let mut drag = WindowDrag::default();
        drag.press(1);
        drag.release();
        assert_eq!(drag.press(2), Press::DoubleClick);
        assert!(!drag.is_armed());
        assert!(!drag.moved(true));
    }
}
