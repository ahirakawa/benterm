//! The sizes and the card colors the theme gives to what is drawn from
//! the mock of 2026-12-26 on.

use benterm_config::{Appearance, CardColors, Config, Rgba, Shape, builtin_themes, parse};

fn hex(s: &str) -> Rgba {
    s.parse().unwrap()
}

fn config(text: &str) -> Config {
    let loaded = parse(text).unwrap();
    assert_eq!(loaded.warnings, vec![], "{text}");
    loaded.config
}

fn luma(c: Rgba) -> f32 {
    0.299 * f32::from(c.r) + 0.587 * f32::from(c.g) + 0.114 * f32::from(c.b)
}

#[test]
fn the_shape_follows_the_css_of_the_mock() {
    let shape = Shape::default();
    assert_eq!(shape.radius_small, 7.);
    assert_eq!(shape.radius_inset, 10.);
    assert_eq!(shape.radius_row, 12.);
    assert_eq!(shape.radius_card, 14.);
    assert_eq!(shape.radius_float, 18.);
    assert_eq!(shape.radius_pill, 999.);
    assert_eq!(shape.space_small, 4.);
    assert_eq!(shape.space, 8.);
    assert_eq!(shape.space_large, 12.);
    assert_eq!(shape.line, 2.);
    assert_eq!(shape.line_thin, 1.5);
}

#[test]
fn on_the_default_dark_palette_a_card_is_the_raised_surface_with_the_border() {
    let palette = Config::default().palette;
    let card = CardColors::from_palette(&palette);
    assert_eq!(card.face, palette.elevated);
    assert_eq!(card.border, palette.border);
    assert!(luma(card.face) > luma(palette.background));
    assert!(luma(card.face) > luma(palette.panel));
}

#[test]
fn on_a_light_palette_a_card_is_white_as_in_the_mock() {
    let config = config("[light]\ntheme = \"solarized-light\"");
    let palette = config.for_appearance(Appearance::Light).palette;
    let card = CardColors::from_palette(&palette);
    assert_eq!(card.face, hex("#ffffff"));
    assert_eq!(card.border, palette.border);
}

#[test]
fn the_card_colors_follow_the_palette_the_user_wrote() {
    let palette = config(
        r##"
        [palette]
        elevated = "#123456"
        border = "#abcdef"
        "##,
    )
    .palette;
    let card = CardColors::from_palette(&palette);
    assert_eq!(card.face, hex("#123456"));
    assert_eq!(card.border, hex("#abcdef"));
}

#[test]
fn on_every_builtin_theme_a_card_is_no_darker_than_the_background() {
    for theme in builtin_themes() {
        let palette = config(&format!("[ui]\ntheme = \"{}\"", theme.name)).palette;
        let card = CardColors::from_palette(&palette);
        assert!(
            luma(card.face) >= luma(palette.background),
            "{}: {} on {}",
            theme.name,
            card.face,
            palette.background
        );
        assert_eq!(card.border, palette.border, "{}", theme.name);
    }
}

#[test]
fn the_disc_behind_a_bot_is_the_unbleached_color_of_the_mock() {
    // `--yk` and `--ykl` of the mock, in each appearance.
    let dark = CardColors::from_palette(&Config::default().palette);
    assert_eq!(dark.disc, hex("#f4ecdc"));
    assert_eq!(dark.disc_border, hex("#ffffff29"));
    let config = config("[light]\ntheme = \"solarized-light\"");
    let light = CardColors::from_palette(&config.for_appearance(Appearance::Light).palette);
    assert_eq!(light.disc, hex("#f6efe2"));
    assert_eq!(light.disc_border, hex("#e0d2b8"));
}

/// The contrast of two colors, as WCAG counts it.
fn contrast(a: Rgba, b: Rgba) -> f32 {
    let channel = |v: u8| {
        let v = f32::from(v) / 255.;
        if v <= 0.039_28 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = |c: Rgba| 0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b);
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn on_every_theme_and_appearance_the_record_stands_apart_from_the_rack() {
    for theme in builtin_themes() {
        for appearance in [Appearance::Dark, Appearance::Light] {
            let text = format!("[ui]\ntheme = \"{}\"", theme.name);
            let config = config(&text).for_appearance(appearance);
            let card = CardColors::from_palette(&config.palette);
            let rack = config.colors.sidebar.background;
            assert!(
                contrast(card.record, rack) >= 2.,
                "{}: the record {} on {}",
                theme.name,
                card.record,
                rack
            );
            assert!(
                contrast(card.record_rim, card.record) >= 1.5,
                "{}: the rim {} of {}",
                theme.name,
                card.record_rim,
                card.record
            );
        }
    }
    let dark = Config::default();
    let card = CardColors::from_palette(&dark.palette);
    assert!(contrast(card.record, dark.colors.sidebar.background) >= 2.);
}
