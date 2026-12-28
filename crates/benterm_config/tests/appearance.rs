//! Colors for the light and the dark appearance of macOS: `[light]` and
//! `[dark]` over the tables of the file, and `ui.appearance`.

use benterm_config::{Appearance, AppearanceSetting, Config, Problem, Rgba, parse};

fn color(s: &str) -> Rgba {
    s.parse().unwrap()
}

#[test]
fn a_file_with_one_set_of_colors_looks_the_same_in_both_appearances() {
    let text = "[palette]\ntext = \"#101010\"\n[colors.tab]\nactive_text = \"#202020\"\n";
    let loaded = parse(text).unwrap();
    assert_eq!(loaded.warnings, vec![]);
    let config = loaded.config;
    for system in [Appearance::Light, Appearance::Dark] {
        let shown = config.for_appearance(system);
        assert_eq!(shown.palette, config.palette);
        assert_eq!(shown.colors, config.colors);
    }
    assert_eq!(config.palette.text, color("#101010"));
    assert_eq!(config.colors.tab.active_text, color("#202020"));
}

#[test]
fn no_file_keeps_the_dark_colors_of_today_in_both_appearances() {
    let config = Config::default();
    assert_eq!(config.ui.appearance, AppearanceSetting::System);
    for system in [Appearance::Light, Appearance::Dark] {
        assert_eq!(config.for_appearance(system), config);
    }
}

#[test]
fn a_light_table_changes_the_colors_only_in_the_light_appearance() {
    let text = "[palette]\naccent = \"#0000aa\"\n\
                [light.palette]\nbackground = \"#ffffff\"\ntext = \"#111111\"\n";
    let loaded = parse(text).unwrap();
    assert_eq!(loaded.warnings, vec![]);
    let config = loaded.config;

    let light = config.for_appearance(Appearance::Light);
    assert_eq!(light.palette.background, color("#ffffff"));
    assert_eq!(light.palette.text, color("#111111"));
    // What [light] does not set comes from the tables outside it.
    assert_eq!(light.palette.accent, color("#0000aa"));
    // Component colors follow the palette of the appearance.
    assert_eq!(light.colors.tab.active_text, color("#111111"));
    assert_eq!(light.colors.terminal.foreground, color("#111111"));

    let dark = config.for_appearance(Appearance::Dark);
    assert_eq!(dark.palette, config.palette);
    assert_eq!(dark.colors, config.colors);
    assert_eq!(dark.palette.accent, color("#0000aa"));
    assert_ne!(dark.palette.text, color("#111111"));
}

#[test]
fn component_colors_of_the_file_hold_in_both_and_light_colors_go_over_them() {
    let text = "[colors.terminal]\nbackground = \"#010101\"\ncursor = \"#020202\"\n\
                [light.palette]\ntext = \"#111111\"\n\
                [light.colors.terminal]\nbackground = \"#fefefe\"\n\
                [dark.colors.terminal]\nbackground = \"#000000\"\n";
    let loaded = parse(text).unwrap();
    assert_eq!(loaded.warnings, vec![]);
    let config = loaded.config;

    let light = config.for_appearance(Appearance::Light);
    assert_eq!(light.colors.terminal.background, color("#fefefe"));
    assert_eq!(light.colors.terminal.cursor, color("#020202"));
    assert_eq!(light.colors.terminal.foreground, color("#111111"));

    let dark = config.for_appearance(Appearance::Dark);
    assert_eq!(dark.colors.terminal.background, color("#000000"));
    assert_eq!(dark.colors.terminal.cursor, color("#020202"));
}

#[test]
fn a_bad_light_color_keeps_the_color_outside_light_and_is_named() {
    let text = "[palette]\ntext = \"#101010\"\n\
                [light.palette]\ntext = \"blue\"\n\
                [light.colors.tab]\nactive_text = 3\n";
    let loaded = parse(text).unwrap();
    let keys: Vec<_> = loaded.warnings.iter().map(|w| w.key.as_str()).collect();
    assert_eq!(keys, ["light.palette.text", "light.colors.tab.active_text"]);
    assert_eq!(
        loaded.warnings[0].problem,
        Problem::InvalidColor("blue".into())
    );
    let light = loaded.config.for_appearance(Appearance::Light);
    assert_eq!(light.palette.text, color("#101010"));
    assert_eq!(light.colors.tab.active_text, color("#101010"));
}

#[test]
fn a_warning_of_the_tables_outside_light_is_given_once() {
    let text = "[palette]\ntext = \"blue\"\n[light.palette]\nbackground = \"#ffffff\"\n";
    let loaded = parse(text).unwrap();
    let keys: Vec<_> = loaded.warnings.iter().map(|w| w.key.as_str()).collect();
    assert_eq!(keys, ["palette.text"]);
}

#[test]
fn unknown_keys_under_light_and_dark_are_named() {
    let text =
        "[light]\nterminal = 1\n[dark.colors]\nnope = 1\n[dark.palette]\nfoo = \"#000000\"\n";
    let loaded = parse(text).unwrap();
    let mut keys: Vec<_> = loaded.warnings.iter().map(|w| w.key.clone()).collect();
    keys.sort();
    assert_eq!(
        keys,
        ["dark.colors.nope", "dark.palette.foo", "light.terminal"]
    );
    assert!(
        loaded
            .warnings
            .iter()
            .all(|w| w.problem == Problem::UnknownKey)
    );
}

#[test]
fn the_appearance_can_be_fixed_to_light_or_dark() {
    let sets = "[light.palette]\ntext = \"#111111\"\n[dark.palette]\ntext = \"#eeeeee\"\n";
    let read = |appearance: &str| {
        let text = format!("[ui]\nappearance = \"{appearance}\"\n{sets}");
        let loaded = parse(&text).unwrap();
        assert_eq!(loaded.warnings, vec![]);
        loaded.config
    };

    let system = read("system");
    assert_eq!(system.ui.appearance, AppearanceSetting::System);
    assert_eq!(system.appearance(Appearance::Light), Appearance::Light);
    assert_eq!(system.appearance(Appearance::Dark), Appearance::Dark);

    let light = read("light");
    assert_eq!(light.ui.appearance, AppearanceSetting::Light);
    for system in [Appearance::Light, Appearance::Dark] {
        assert_eq!(light.appearance(system), Appearance::Light);
        assert_eq!(light.for_appearance(system).palette.text, color("#111111"));
    }

    let dark = read("dark");
    assert_eq!(dark.ui.appearance, AppearanceSetting::Dark);
    for system in [Appearance::Light, Appearance::Dark] {
        assert_eq!(dark.for_appearance(system).palette.text, color("#eeeeee"));
    }
}

#[test]
fn a_bad_appearance_follows_the_system_and_is_named() {
    let loaded = parse("[ui]\nappearance = \"auto\"\n").unwrap();
    assert_eq!(loaded.config.ui.appearance, AppearanceSetting::System);
    assert_eq!(loaded.warnings.len(), 1);
    assert_eq!(loaded.warnings[0].key, "ui.appearance");
}
