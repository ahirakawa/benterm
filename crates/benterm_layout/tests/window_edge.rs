//! The edge of the window, with `[ui] window_edge = true`: its color
//! tells that a session or a bot waits for the user or stopped on an
//! error, in any workspace.

use benterm_layout::window_edge::{self, Edge};

#[test]
fn the_edge_has_no_color_while_nothing_waits_or_failed() {
    assert_eq!(Edge::of(false, false), None);
}

#[test]
fn the_edge_has_the_color_of_what_waits_or_failed() {
    assert_eq!(Edge::of(true, false), Some(Edge::Waiting));
    assert_eq!(Edge::of(false, true), Some(Edge::Error));
}

#[test]
fn an_error_comes_before_a_wait() {
    assert_eq!(Edge::of(true, true), Some(Edge::Error));
}

#[test]
fn the_edge_is_thin() {
    const { assert!(window_edge::WIDTH > 0. && window_edge::WIDTH <= 2.) };
}

#[test]
fn the_edge_follows_the_round_corners_except_in_full_screen() {
    assert_eq!(window_edge::radius(true), 0.);
    // At least as round as the corners of a window of macOS, so that
    // they do not cut the edge off.
    assert!(window_edge::radius(false) >= 10.);
}
