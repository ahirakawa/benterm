//! The themes built into the app, chosen by name in `[ui]`, `[light]`
//! and `[dark]`.

use benterm_config::{Appearance, Config, Problem, Rgba, builtin_themes, parse, parse_with_theme};

fn hex(s: &str) -> Rgba {
    s.parse().unwrap()
}

fn config(text: &str) -> Config {
    let loaded = parse(text).unwrap();
    assert_eq!(loaded.warnings, vec![], "{text}");
    loaded.config
}

/// The contrast ratio of WCAG 2 between two colors.
fn contrast(a: Rgba, b: Rgba) -> f32 {
    let luminance = |c: Rgba| {
        let linear = |c: u8| {
            let c = f32::from(c) / 255.;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The level AA of WCAG asks of body text.
const READABLE: f32 = 4.5;

#[test]
fn there_are_six_to_ten_themes_and_at_least_two_are_light() {
    let themes = builtin_themes();
    assert!((6..=10).contains(&themes.len()), "{}", themes.len());
    let light = themes
        .iter()
        .filter(|theme| theme.appearance == Appearance::Light)
        .count();
    assert!(light >= 2, "{light}");
    let mut names: Vec<_> = themes.iter().map(|theme| theme.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), themes.len());
}

#[test]
fn a_theme_chosen_by_name_gives_its_colors() {
    let config = config("[ui]\ntheme = \"dracula\"\n");
    assert_eq!(config.palette.background, hex("#282a36"));
    assert_eq!(config.palette.text, hex("#f8f8f2"));
    assert_eq!(config.colors.terminal.background, hex("#282a36"));
    assert_eq!(config.colors.terminal.red, hex("#ff5555"));
    assert_eq!(config.colors.terminal.bright_cyan, hex("#a4ffff"));
    // The components take the theme's palette.
    assert_eq!(config.colors.tab.active_background, hex("#282a36"));
    assert_eq!(
        config.colors.sidebar.item_active_indicator,
        config.palette.accent
    );
    // Both appearances have it.
    assert_eq!(config.light.palette, config.palette);
    assert_eq!(config.dark.colors, config.colors);
}

#[test]
fn the_colors_of_the_file_go_over_the_theme() {
    let config = config(
        "[ui]\ntheme = \"dracula\"\n\
         [palette]\naccent = \"#123456\"\n\
         [colors.terminal]\nred = \"#010203\"\n\
         [colors.tab]\ntext = \"#0a0b0c\"\n",
    );
    assert_eq!(config.palette.accent, hex("#123456"));
    assert_eq!(config.colors.terminal.red, hex("#010203"));
    assert_eq!(config.colors.tab.text, hex("#0a0b0c"));
    // A component made from the palette takes the color of the file.
    assert_eq!(config.colors.tab.active_indicator, hex("#123456"));
    // The rest is the theme's.
    assert_eq!(config.palette.background, hex("#282a36"));
    assert_eq!(config.colors.terminal.green, hex("#50fa7b"));
}

#[test]
fn light_and_dark_can_choose_other_themes() {
    let config = config(
        "[light]\ntheme = \"catppuccin-latte\"\n\
         [dark]\ntheme = \"dracula\"\n",
    );
    assert_eq!(config.light.palette.background, hex("#eff1f5"));
    assert_eq!(config.light.colors.terminal.red, hex("#d20f39"));
    assert_eq!(config.dark.palette.background, hex("#282a36"));
    assert_eq!(config.dark.colors.terminal.red, hex("#ff5555"));
    let light = config.for_appearance(Appearance::Light);
    assert_eq!(light.palette.background, hex("#eff1f5"));
    let dark = config.for_appearance(Appearance::Dark);
    assert_eq!(dark.colors.terminal.background, hex("#282a36"));
    // Without a theme of its own, the colors outside the two tables are
    // those of today.
    assert_eq!(config.palette, Config::default().palette);
}

#[test]
fn a_theme_of_light_goes_over_that_of_ui_and_under_the_colors_of_the_file() {
    let config = config(
        "[ui]\ntheme = \"dracula\"\n\
         [palette]\naccent = \"#123456\"\n\
         [light]\ntheme = \"catppuccin-latte\"\n\
         [light.colors.terminal]\nblue = \"#0000aa\"\n",
    );
    assert_eq!(config.dark.palette.background, hex("#282a36"));
    assert_eq!(config.light.palette.background, hex("#eff1f5"));
    assert_eq!(config.light.palette.accent, hex("#123456"));
    assert_eq!(config.dark.palette.accent, hex("#123456"));
    assert_eq!(config.light.colors.terminal.blue, hex("#0000aa"));
    assert_eq!(config.light.colors.terminal.red, hex("#d20f39"));
}

#[test]
fn every_theme_can_be_read() {
    for theme in builtin_themes() {
        let name = theme.name;
        let config = config(&format!("[ui]\ntheme = \"{name}\"\n"));
        let palette = &config.palette;
        for (key, color) in [
            ("text", palette.text),
            ("text_muted", palette.text_muted),
            ("text_dim", palette.text_dim),
        ] {
            let ratio = contrast(color, palette.background);
            assert!(ratio >= READABLE, "{name} {key} {color}: {ratio}");
        }
        let terminal = &config.colors.terminal;
        let ratio = contrast(terminal.foreground, terminal.background);
        assert!(ratio >= READABLE, "{name} terminal: {ratio}");
        // A light theme has a background brighter than its text.
        let light =
            contrast(palette.background, hex("#000000")) > contrast(palette.text, hex("#000000"));
        assert_eq!(
            light,
            theme.appearance == Appearance::Light,
            "{name} is {:?}",
            theme.appearance
        );
    }
}

#[test]
fn an_unknown_name_is_told_and_the_colors_stay_as_they_are() {
    let rest = "[palette]\naccent = \"#123456\"\n";
    let without = config(rest);
    for (text, key) in [
        (format!("[ui]\ntheme = \"no-such\"\n{rest}"), "ui.theme"),
        (
            format!("{rest}[light]\ntheme = \"no-such\"\n"),
            "light.theme",
        ),
        (format!("{rest}[dark]\ntheme = \"no-such\"\n"), "dark.theme"),
    ] {
        let loaded = parse(&text).unwrap();
        assert_eq!(loaded.warnings.len(), 1, "{text}");
        assert_eq!(loaded.warnings[0].key, key);
        assert_eq!(
            loaded.warnings[0].problem,
            Problem::NoTheme("no-such".into())
        );
        assert!(
            loaded.warnings[0].to_string().contains("no-such"),
            "{}",
            loaded.warnings[0]
        );
        assert_eq!(loaded.config.palette, without.palette);
        assert_eq!(loaded.config.colors, without.colors);
        assert_eq!(loaded.config.light, without.light);
        assert_eq!(loaded.config.dark, without.dark);
    }
}

#[test]
fn a_theme_that_is_not_a_string_is_told() {
    let loaded = parse("[ui]\ntheme = 3\n").unwrap();
    assert_eq!(loaded.warnings.len(), 1);
    assert_eq!(loaded.warnings[0].key, "ui.theme");
    assert_eq!(loaded.config.palette, Config::default().palette);
}

#[test]
fn a_file_without_a_theme_looks_as_it_did() {
    assert_eq!(config(""), Config::default());
}

#[test]
fn a_theme_tried_takes_the_place_of_those_of_the_file_in_both_appearances() {
    let text = "[ui]\ntheme = \"catppuccin-mocha\"\n\
                [palette]\naccent = \"#123456\"\n\
                [light]\ntheme = \"catppuccin-latte\"\n";
    let loaded = parse_with_theme(text, "dracula");
    assert_eq!(loaded.warnings, vec![]);
    let config = loaded.config;
    for scheme in [&config.light, &config.dark] {
        assert_eq!(scheme.palette.background, hex("#282a36"));
        assert_eq!(scheme.palette.accent, hex("#123456"));
    }
    // Text that is not TOML gives the theme alone.
    let config = parse_with_theme("not = = toml", "dracula").config;
    assert_eq!(config.dark.palette.background, hex("#282a36"));
}
