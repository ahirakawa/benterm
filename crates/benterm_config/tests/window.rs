//! The `[window]` section: whether the window's background is blurred.

use benterm_config::{Config, WindowSettings, parse};

#[test]
fn the_window_is_opaque_by_default() {
    assert!(!Config::default().window.blur);
    assert_eq!(parse("").unwrap().config.window, WindowSettings::default());
}

#[test]
fn the_section_turns_the_blur_on() {
    let loaded = parse("[window]\nblur = true\n").unwrap();
    assert!(loaded.config.window.blur);
    assert_eq!(loaded.warnings, vec![]);
}

#[test]
fn a_blur_that_is_not_a_boolean_keeps_the_default_and_warns() {
    let loaded = parse("[window]\nblur = \"yes\"\n").unwrap();
    assert!(!loaded.config.window.blur);
    assert_eq!(loaded.warnings.len(), 1);
}

#[test]
fn an_unknown_key_is_warned_about() {
    let loaded = parse("[window]\nradius = 10\n").unwrap();
    assert!(!loaded.config.window.blur);
    assert_eq!(loaded.warnings.len(), 1);
}
