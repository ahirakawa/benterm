//! The settings as the settings screen shows them: by section, each key
//! with its value as the file writes it and what it does.

use benterm_config::{Config, ShownSection, parse, shown_settings};

fn value<'a>(sections: &'a [ShownSection], section: &str, key: &str) -> Option<&'a str> {
    sections
        .iter()
        .find(|shown| shown.name == section)?
        .settings
        .iter()
        .find(|setting| setting.key == key)
        .map(|setting| setting.value.as_str())
}

#[test]
fn the_sections_come_in_the_order_of_the_screen() {
    let sections = shown_settings(&Config::default());
    let names: Vec<&str> = sections.iter().map(|section| section.name).collect();
    assert_eq!(names, ["ui", "terminal", "keys", "tasks", "stall"]);
}

#[test]
fn the_defaults_are_shown_as_the_file_would_write_them() {
    let sections = shown_settings(&Config::default());
    assert_eq!(value(&sections, "ui", "appearance"), Some("\"system\""));
    assert_eq!(value(&sections, "ui", "pane_header"), Some("true"));
    assert_eq!(value(&sections, "ui", "unfocused_pane_dim"), Some("0.2"));
    assert_eq!(value(&sections, "terminal", "line_height"), Some("1.5"));
    assert_eq!(
        value(&sections, "terminal", "clipboard_write"),
        Some("\"ask\"")
    );
    assert_eq!(value(&sections, "tasks", "default_agent"), Some("なし"));
    assert_eq!(value(&sections, "stall", "after_seconds"), Some("600"));
    // No key of the file, no row.
    let keys = sections
        .iter()
        .find(|section| section.name == "keys")
        .unwrap();
    assert!(keys.settings.is_empty());
}

#[test]
fn the_values_of_the_file_are_shown() {
    let loaded = parse(
        r#"
[ui]
pane_header = false
[terminal]
font_family = ["Menlo", "Monaco"]
font_size = 15
[keys]
"cmd-alt-d" = "Pane: Split Down"
[tasks]
default_agent = { agent = "codex", model = "gpt-5" }
[stall]
after_seconds = 120
"#,
    )
    .unwrap();
    let sections = shown_settings(&loaded.config);
    assert_eq!(value(&sections, "ui", "pane_header"), Some("false"));
    assert_eq!(
        value(&sections, "terminal", "font_family"),
        Some(r#"["Menlo", "Monaco"]"#)
    );
    assert_eq!(value(&sections, "terminal", "font_size"), Some("15"));
    assert_eq!(
        value(&sections, "keys", "cmd-alt-d"),
        Some("\"Pane: Split Down\"")
    );
    assert_eq!(
        value(&sections, "tasks", "default_agent"),
        Some(r#"{ agent = "codex", model = "gpt-5" }"#)
    );
    assert_eq!(value(&sections, "stall", "after_seconds"), Some("120"));
}

#[test]
fn every_setting_but_a_key_says_what_it_does() {
    for section in shown_settings(&Config::default()) {
        for setting in &section.settings {
            assert!(
                !setting.note.is_empty(),
                "{}.{} has no note",
                section.name,
                setting.key
            );
        }
    }
}

#[test]
fn the_new_look_is_shown_on_and_can_be_turned_back() {
    let sections = shown_settings(&Config::default());
    for key in [
        "session_icons",
        "crew_shelf",
        "workspace_rack",
        "window_edge",
    ] {
        assert_eq!(value(&sections, "ui", key), Some("true"), "{key}");
    }
    let loaded =
        parse("[ui]\ncrew_shelf = false\nworkspace_rack = false\nwindow_edge = false\n").unwrap();
    let sections = shown_settings(&loaded.config);
    for key in ["crew_shelf", "workspace_rack", "window_edge"] {
        assert_eq!(value(&sections, "ui", key), Some("false"), "{key}");
    }
}
