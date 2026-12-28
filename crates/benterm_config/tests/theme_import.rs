//! Themes of Ghostty and color presets of iTerm2 turned into the tables
//! of the settings.

use benterm_config::{
    Appearance, Config, Rgba, ThemeFormat, import_theme, import_theme_for, parse,
};

const GHOSTTY: &str = "\
# A made-up theme.
palette = 0=#101010
palette = 1=#c03030
palette = 2=#30c030
palette = 3=#c0c030
palette = 4=#3030c0
palette = 5=#c030c0
palette = 6=#30c0c0
palette = 7=#c0c0c0
palette = 8=#404040
palette = 9=#ff5050
palette = 10=#50ff50
palette = 11=#ffff50
palette = 12=#5050ff
palette = 13=#ff50ff
palette = 14=#50ffff
palette = 15=#ffffff
background = 202020
foreground = #e0e0e0
cursor-color = #f0a000
cursor-text = #000000
selection-background = #405060
";

/// A color of an iTerm2 preset, its components between 0 and 1.
fn iterm_color(name: &str, (r, g, b): (f32, f32, f32), extra: &str) -> String {
    format!(
        "\t<key>{name}</key>\n\t<dict>\n\
         \t\t<key>Blue Component</key>\n\t\t<real>{b}</real>\n\
         \t\t<key>Green Component</key>\n\t\t<real>{g}</real>\n\
         \t\t<key>Red Component</key>\n\t\t<real>{r}</real>\n\
         {extra}\t</dict>\n"
    )
}

fn iterm(colors: &[String]) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n{}</dict>\n</plist>\n",
        colors.concat()
    )
}

fn hex(s: &str) -> Rgba {
    s.parse().unwrap()
}

#[test]
fn a_ghostty_theme_becomes_the_terminal_colors_and_a_palette_of_its_own() {
    let theme = import_theme("made-up", GHOSTTY).unwrap();
    assert_eq!(theme.format, ThemeFormat::Ghostty);
    assert_eq!(theme.skipped, Vec::<String>::new());

    let loaded = parse(&theme.toml).unwrap();
    assert_eq!(loaded.warnings, []);
    let config = loaded.config;
    let terminal = &config.colors.terminal;
    assert_eq!(terminal.background, hex("#202020"));
    assert_eq!(terminal.foreground, hex("#e0e0e0"));
    assert_eq!(terminal.cursor, hex("#f0a000"));
    assert_eq!(terminal.cursor_text, hex("#000000"));
    assert_eq!(terminal.selection_background, hex("#405060"));
    assert_eq!(terminal.black, hex("#101010"));
    assert_eq!(terminal.red, hex("#c03030"));
    assert_eq!(terminal.bright_blue, hex("#5050ff"));
    assert_eq!(terminal.bright_white, hex("#ffffff"));

    // The rest of the window follows the theme's colors.
    assert_eq!(config.palette.background, hex("#202020"));
    assert_eq!(config.palette.terminal_background, hex("#202020"));
    assert_eq!(config.palette.text, hex("#e0e0e0"));
    assert_eq!(config.palette.accent, hex("#3030c0"));
    assert_eq!(config.palette.success, hex("#30c030"));
    assert_eq!(config.palette.warning, hex("#c0c030"));
    assert_eq!(config.palette.error, hex("#c03030"));
    assert_eq!(config.palette.review, config.colors.terminal.magenta);
    // Panels lie between the background and the text, nearer the background.
    let panel = config.palette.panel;
    assert!(panel.r > 0x20 && panel.r < 0x50, "{panel}");
    assert!(config.palette.border.r > panel.r);
    assert!(config.palette.text_muted.r > config.palette.text_dim.r);
    assert!(config.palette.text_muted.r < 0xe0);
}

#[test]
fn what_a_ghostty_theme_has_and_the_settings_do_not_is_named_with_its_line() {
    let text = "\
background = #202020
selection-foreground = #ffffff
palette = 16=#123456
foreground = red
palette = 2=#30c030
nonsense
";
    let theme = import_theme("made-up", text).unwrap();
    assert_eq!(
        theme.skipped,
        [
            "line 2: selection-foreground: the settings have no such color",
            "line 3: palette 16: only the 16 ANSI colors, 0 to 15, are read",
            "line 4: foreground: \"red\" is not a color like #rrggbb",
            "line 6: \"nonsense\" is not a line like key = value",
        ]
    );
    let config = parse(&theme.toml).unwrap().config;
    assert_eq!(config.colors.terminal.background, hex("#202020"));
    assert_eq!(config.colors.terminal.green, hex("#30c030"));
    // Without a foreground the palette keeps its text.
    assert_eq!(config.palette.text, Config::default().palette.text);
}

#[test]
fn an_iterm2_preset_becomes_the_terminal_colors() {
    let text = iterm(&[
        iterm_color("Ansi 1 Color", (1.0, 0.0, 0.0), ""),
        iterm_color("Ansi 12 Color", (0.0, 0.0, 0.5), ""),
        iterm_color("Background Color", (0.1, 0.1, 0.1), ""),
        iterm_color(
            "Foreground Color",
            (0.9, 0.9, 0.9),
            "\t\t<key>Color Space</key>\n\t\t<string>sRGB</string>\n",
        ),
        iterm_color(
            "Selection Color",
            (0.25, 0.5, 0.75),
            "\t\t<key>Alpha Component</key>\n\t\t<real>0.5</real>\n",
        ),
        iterm_color("Cursor Color", (1.0, 1.0, 0.0), ""),
        iterm_color("Cursor Text Color", (0.0, 0.0, 0.0), ""),
    ]);
    let theme = import_theme("Made Up.itermcolors", &text).unwrap();
    assert_eq!(theme.format, ThemeFormat::Iterm2);
    assert_eq!(theme.skipped, Vec::<String>::new());

    let loaded = parse(&theme.toml).unwrap();
    assert_eq!(loaded.warnings, []);
    let terminal = &loaded.config.colors.terminal;
    assert_eq!(terminal.red, hex("#ff0000"));
    assert_eq!(terminal.bright_blue, hex("#000080"));
    assert_eq!(terminal.background, hex("#1a1a1a"));
    assert_eq!(terminal.foreground, hex("#e6e6e6"));
    assert_eq!(terminal.selection_background, hex("#4080bf80"));
    assert_eq!(terminal.cursor, hex("#ffff00"));
    assert_eq!(terminal.cursor_text, hex("#000000"));
    assert_eq!(loaded.config.palette.background, hex("#1a1a1a"));
}

#[test]
fn what_an_iterm2_preset_has_and_the_settings_do_not_is_named() {
    let text = iterm(&[
        iterm_color("Background Color", (0.0, 0.0, 0.0), ""),
        iterm_color("Bold Color", (1.0, 1.0, 1.0), ""),
        iterm_color(
            "Foreground Color",
            (1.0, 1.0, 1.0),
            "\t\t<key>Color Space</key>\n\t\t<string>P3</string>\n",
        ),
        "\t<key>Ansi 3 Color</key>\n\t<dict>\n\t\t<key>Red Component</key>\n\
         \t\t<real>1</real>\n\t</dict>\n"
            .to_owned(),
    ]);
    let theme = import_theme("made-up", &text).unwrap();
    assert_eq!(
        theme.skipped,
        [
            "Bold Color: the settings have no such color",
            "Foreground Color: the color space P3 is read as sRGB",
            "Ansi 3 Color: the color has no Green Component",
        ]
    );
    let config = parse(&theme.toml).unwrap().config;
    assert_eq!(config.colors.terminal.background, hex("#000000"));
    assert_eq!(config.colors.terminal.foreground, hex("#ffffff"));
}

#[test]
fn a_file_with_no_color_of_either_is_refused() {
    assert!(import_theme("x", "").is_err());
    assert!(import_theme("x", "font-size = 13\n").is_err());
    assert!(import_theme("x", "<?xml version=\"1.0\"?>\n<plist><dict><key>").is_err());
}

#[test]
fn a_property_list_nested_too_deep_is_refused_without_overflowing_the_stack() {
    let depth = 100_000;
    let text = format!(
        "<?xml version=\"1.0\"?>\n<plist version=\"1.0\"><dict><key>Ansi 0 Color</key>{}{}</dict></plist>\n",
        "<array>".repeat(depth),
        "</array>".repeat(depth),
    );
    let err = import_theme("x", &text).unwrap_err();
    assert!(err.contains("nested"), "{err}");
}

#[test]
fn a_byte_order_mark_at_the_start_is_passed_over() {
    let ghostty = import_theme("x", "\u{feff}background = #202020\n").unwrap();
    assert_eq!(ghostty.format, ThemeFormat::Ghostty);
    assert_eq!(ghostty.skipped, Vec::<String>::new());
    let config = parse(&ghostty.toml).unwrap().config;
    assert_eq!(config.colors.terminal.background, hex("#202020"));

    let text = format!(
        "\u{feff}{}",
        iterm(&[iterm_color("Background Color", (0.0, 0.0, 0.0), "")])
    );
    let iterm2 = import_theme("x", &text).unwrap();
    assert_eq!(iterm2.format, ThemeFormat::Iterm2);
    assert_eq!(iterm2.skipped, Vec::<String>::new());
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
fn the_dim_texts_and_the_warning_of_a_light_theme_are_made_readable() {
    let text = "\
background = #fafafa
foreground = #383a42
palette = 3=#e5c07b
";
    let theme = import_theme("made-up light", text).unwrap();
    let palette = parse(&theme.toml).unwrap().config.palette;
    let background = palette.background;
    for (key, color) in [
        ("text_dim", palette.text_dim),
        ("text_muted", palette.text_muted),
        ("warning", palette.warning),
    ] {
        let ratio = contrast(color, background);
        assert!(ratio >= READABLE, "{key} {color}: {ratio}");
    }
    // The dim text is still no darker than the muted one, nor the text.
    assert!(contrast(palette.text_dim, background) <= contrast(palette.text_muted, background));
    assert!(contrast(palette.text_muted, background) <= contrast(palette.text, background));
    // The warning moved toward the text, so it is still a dark yellow.
    assert!(palette.warning.r > palette.warning.b, "{}", palette.warning);
    // The comment says the color was moved.
    let line = theme
        .toml
        .lines()
        .find(|l| l.starts_with("warning = "))
        .unwrap();
    assert!(line.contains("toward foreground"), "{line}");
}

#[test]
fn a_color_that_can_already_be_read_is_kept() {
    let theme = import_theme("made-up", GHOSTTY).unwrap();
    let palette = parse(&theme.toml).unwrap().config.palette;
    assert_eq!(palette.warning, hex("#c0c030"));
    // The muted text of a dark theme is read at the amount of the default.
    assert_eq!(palette.text_muted, hex("#939393"));
}

#[test]
fn the_dim_text_of_the_default_palette_can_be_read() {
    let palette = Config::default().palette;
    for (key, color) in [
        ("text_dim", palette.text_dim),
        ("text_muted", palette.text_muted),
        ("warning", palette.warning),
    ] {
        let ratio = contrast(color, palette.background);
        assert!(ratio >= READABLE, "{key} {color}: {ratio}");
    }
}

#[test]
fn a_theme_can_be_imported_into_the_light_or_the_dark_set() {
    let base = import_theme("made-up", GHOSTTY).unwrap();
    for (appearance, table) in [(Appearance::Light, "light"), (Appearance::Dark, "dark")] {
        let theme = import_theme_for("made-up", GHOSTTY, Some(appearance)).unwrap();
        assert!(
            theme.toml.contains(&format!("\n[{table}.palette]\n")),
            "{}",
            theme.toml
        );
        assert!(
            theme
                .toml
                .contains(&format!("\n[{table}.colors.terminal]\n")),
            "{}",
            theme.toml
        );
        assert!(!theme.toml.contains("\n[palette]\n"), "{}", theme.toml);
        assert!(
            !theme.toml.contains("\n[colors.terminal]\n"),
            "{}",
            theme.toml
        );

        let loaded = parse(&theme.toml).unwrap();
        assert_eq!(loaded.warnings, vec![]);
        let config = loaded.config;
        let shown = config.for_appearance(appearance);
        assert_eq!(shown.colors.terminal.background, hex("#202020"));
        assert_eq!(shown.colors.terminal.red, hex("#c03030"));
        // The other set keeps the colors of today.
        let other = match appearance {
            Appearance::Light => Appearance::Dark,
            Appearance::Dark => Appearance::Light,
        };
        let other = config.for_appearance(other);
        assert_eq!(other.palette, Config::default().palette);
        assert_eq!(other.colors, Config::default().colors);
        // The same colors as without a set, only under another table.
        let plain = parse(&base.toml).unwrap().config;
        assert_eq!(shown.palette, plain.palette);
        assert_eq!(shown.colors, plain.colors);
    }
    assert_eq!(import_theme_for("made-up", GHOSTTY, None).unwrap(), base);
}
