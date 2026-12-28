//! The size of the terminal's text as the keys change it: a point at a
//! time, between the limits of the config, back to the config's size on
//! reset, and kept while the config's size stays the same.

use benterm_config::{FONT_SIZE_RANGE, FontZoom};

#[test]
fn it_starts_at_the_size_of_the_config() {
    assert_eq!(FontZoom::new(13.).size(), 13.);
}

#[test]
fn larger_and_smaller_move_a_point_at_a_time() {
    let mut zoom = FontZoom::new(13.);
    assert!(zoom.larger());
    assert!(zoom.larger());
    assert_eq!(zoom.size(), 15.);
    assert!(zoom.smaller());
    assert_eq!(zoom.size(), 14.);
}

#[test]
fn reset_goes_back_to_the_size_of_the_config() {
    let mut zoom = FontZoom::new(13.);
    zoom.larger();
    zoom.larger();
    assert!(zoom.reset());
    assert_eq!(zoom.size(), 13.);
    assert!(!zoom.reset(), "at the size of the config, nothing changes");
}

#[test]
fn larger_stops_at_the_upper_limit() {
    let (_, max) = FONT_SIZE_RANGE;
    let mut zoom = FontZoom::new(max - 1.5);
    assert!(zoom.larger());
    assert!(zoom.larger());
    assert_eq!(zoom.size(), max);
    assert!(!zoom.larger());
    assert_eq!(zoom.size(), max);
}

#[test]
fn smaller_stops_at_the_lower_limit() {
    let (min, _) = FONT_SIZE_RANGE;
    let mut zoom = FontZoom::new(min + 1.5);
    assert!(zoom.smaller());
    assert!(zoom.smaller());
    assert_eq!(zoom.size(), min);
    assert!(!zoom.smaller());
    assert_eq!(zoom.size(), min);
}

#[test]
fn a_config_read_again_with_the_same_size_keeps_the_size_of_the_keys() {
    let mut zoom = FontZoom::new(13.);
    zoom.larger();
    zoom.follow(13.);
    assert_eq!(zoom.size(), 14.);
    // Reset still goes back to the size of the config.
    zoom.reset();
    assert_eq!(zoom.size(), 13.);
}

#[test]
fn a_config_read_again_with_another_size_takes_that_size() {
    let mut zoom = FontZoom::new(13.);
    zoom.larger();
    zoom.follow(16.);
    assert_eq!(zoom.size(), 16.);
    zoom.larger();
    zoom.reset();
    assert_eq!(zoom.size(), 16.);
}
