//! The theme built from the config, and how terminal colors resolve
//! against it.

use benterm_config::{Config, parse};
use benterm_core::{Color, Rgb};
use benterm_layout::WorkspaceColor;
use benterm_ui::program_icon::ProgramIcon;
use benterm_ui::theme::{ProgramColors, Theme};

fn from_toml(text: &str) -> Theme {
    Theme::from_config(&parse(text).unwrap().config)
}

#[test]
fn the_default_theme_is_the_dark_theme_of_the_mock() {
    let terminal = Theme::default().terminal;
    assert_eq!(terminal.background, Rgb(0x1a, 0x1b, 0x1e));
    assert_eq!(terminal.foreground, Rgb(0xd4, 0xd6, 0xdb));
    assert_eq!(terminal.cursor, terminal.foreground);
    assert_eq!(terminal.ansi[1], Rgb(0xef, 0x6f, 0x6f));
    assert_eq!(terminal.ansi[2], Rgb(0x7f, 0xc9, 0x7f));
    assert_eq!(terminal.ansi[3], Rgb(0xf0, 0xb3, 0x5a));
    assert_eq!(terminal.ansi[4], Rgb(0x6a, 0xa1, 0xff));
    assert_eq!(terminal.padding, 10.0);
    assert_eq!(terminal.font_size, 13.0);
}

#[test]
fn small_text_is_one_point_smaller_and_no_more() {
    let theme = Theme::default();
    assert_eq!(theme.sidebar.font_size, 13.0);
    assert_eq!(benterm_ui::theme::small_text(theme.sidebar.font_size), 12.0);
}

#[test]
fn the_default_color_resolves_to_none() {
    assert_eq!(Theme::default().terminal.resolve(Color::Default), None);
}

#[test]
fn rgb_colors_resolve_to_themselves() {
    let terminal = Theme::default().terminal;
    assert_eq!(terminal.resolve(Color::Rgb(1, 2, 3)), Some(Rgb(1, 2, 3)));
}

#[test]
fn the_first_16_indexes_are_the_ansi_colors() {
    let terminal = Theme::default().terminal;
    for index in 0..16u8 {
        assert_eq!(
            terminal.resolve(Color::Indexed(index)),
            Some(terminal.ansi[usize::from(index)])
        );
    }
}

#[test]
fn indexes_16_to_231_are_the_color_cube() {
    let terminal = Theme::default().terminal;
    let cube = |index| terminal.resolve(Color::Indexed(index)).unwrap();
    assert_eq!(cube(16), Rgb(0, 0, 0));
    assert_eq!(cube(21), Rgb(0, 0, 255));
    assert_eq!(cube(196), Rgb(255, 0, 0));
    assert_eq!(cube(231), Rgb(255, 255, 255));
    assert_eq!(cube(67), Rgb(95, 135, 175));
}

#[test]
fn indexes_232_to_255_are_the_gray_ramp() {
    let terminal = Theme::default().terminal;
    assert_eq!(terminal.resolve(Color::Indexed(232)), Some(Rgb(8, 8, 8)));
    assert_eq!(
        terminal.resolve(Color::Indexed(255)),
        Some(Rgb(238, 238, 238))
    );
}

#[test]
fn reported_colors_are_the_theme_colors() {
    let terminal = Theme::default().terminal;
    let reported = terminal.reported_colors();
    assert_eq!(reported.foreground, terminal.foreground);
    assert_eq!(reported.background, terminal.background);
    assert_eq!(reported.cursor, terminal.cursor);
    assert_eq!(reported.palette[4], terminal.ansi[4]);
    assert_eq!(reported.palette[232], Rgb(8, 8, 8));
}

#[test]
fn the_default_font_is_sarasa_fixed_j() {
    let terminal = Theme::default().terminal;
    assert_eq!(terminal.font_families[0], "Sarasa Fixed J");
    let installed = ["Menlo".to_owned(), "Sarasa Fixed J".to_owned()];
    assert_eq!(terminal.installed_font_family(&installed), "Sarasa Fixed J");
}

#[test]
fn a_missing_font_falls_back_to_the_system_monospace_font() {
    let terminal = Theme::default().terminal;
    let installed = ["Menlo".to_owned(), "Helvetica".to_owned()];
    assert_eq!(terminal.installed_font_family(&installed), "Menlo");
}

#[test]
fn the_default_theme_is_the_theme_of_the_default_config() {
    assert_eq!(Theme::default(), Theme::from_config(&Config::default()));
}

#[test]
fn terminal_colors_come_from_the_config() {
    let terminal = from_toml(
        r##"
        [colors.terminal]
        foreground = "#010203"
        background = "#040506"
        cursor = "#070809"
        cursor_text = "#0a0b0c"
        black = "#100000"
        red = "#110000"
        bright_black = "#180000"
        bright_white = "#1f0000"
        "##,
    )
    .terminal;
    assert_eq!(terminal.foreground, Rgb(1, 2, 3));
    assert_eq!(terminal.background, Rgb(4, 5, 6));
    assert_eq!(terminal.cursor, Rgb(7, 8, 9));
    assert_eq!(terminal.cursor_text, Rgb(10, 11, 12));
    assert_eq!(terminal.ansi[0], Rgb(0x10, 0, 0));
    assert_eq!(terminal.ansi[1], Rgb(0x11, 0, 0));
    assert_eq!(terminal.ansi[8], Rgb(0x18, 0, 0));
    assert_eq!(terminal.ansi[15], Rgb(0x1f, 0, 0));
}

#[test]
fn the_ansi_colors_follow_the_order_of_their_names() {
    let c = Config::default().colors.terminal;
    let names = [
        c.black,
        c.red,
        c.green,
        c.yellow,
        c.blue,
        c.magenta,
        c.cyan,
        c.white,
        c.bright_black,
        c.bright_red,
        c.bright_green,
        c.bright_yellow,
        c.bright_blue,
        c.bright_magenta,
        c.bright_cyan,
        c.bright_white,
    ];
    let terminal = Theme::default().terminal;
    for (index, color) in names.iter().enumerate() {
        assert_eq!(terminal.ansi[index], Rgb(color.r, color.g, color.b));
    }
}

#[test]
fn a_palette_color_reaches_the_terminal_through_its_default() {
    let terminal = from_toml("[palette]\nterminal_background = \"#202122\"").terminal;
    assert_eq!(terminal.background, Rgb(0x20, 0x21, 0x22));
    assert_eq!(terminal.cursor_text, Rgb(0x20, 0x21, 0x22));
}

#[test]
fn font_line_height_and_padding_come_from_the_config() {
    let terminal = from_toml(
        r#"
        [terminal]
        font_family = ["Fira Code", "Monaco"]
        font_size = 16
        line_height = 1.25
        padding = 4
        "#,
    )
    .terminal;
    assert_eq!(terminal.font_families, vec!["Fira Code", "Monaco"]);
    assert_eq!(terminal.font_size, 16.0);
    assert_eq!(terminal.line_height, 1.25);
    assert_eq!(terminal.padding, 4.0);
}

#[test]
fn the_first_installed_family_is_used() {
    let terminal =
        from_toml("[terminal]\nfont_family = [\"Nope\", \"Monaco\", \"Menlo\"]").terminal;
    let installed = ["Menlo".to_owned(), "Monaco".to_owned()];
    assert_eq!(terminal.installed_font_family(&installed), "Monaco");
}

#[test]
fn without_any_installed_family_the_system_monospace_font_is_used() {
    let terminal = from_toml("[terminal]\nfont_family = \"Nope\"").terminal;
    assert_eq!(terminal.installed_font_family(&[]), "Menlo");
}

#[test]
fn the_row_height_is_the_font_size_times_the_line_height_in_whole_pixels() {
    let terminal = from_toml("[terminal]\nfont_size = 12.5\nline_height = 1.5").terminal;
    // 18.75, rounded up so that rows meet without a seam.
    assert_eq!(terminal.row_height(), 19.0);
    let terminal = from_toml("[terminal]\nfont_size = 10\nline_height = 1.2").terminal;
    assert_eq!(terminal.row_height(), 12.0);
}

#[test]
fn the_notice_uses_the_palette_and_the_ui_font() {
    let notice = from_toml(
        r##"
        [palette]
        elevated = "#111111"
        text = "#222222"
        warning = "#333333"
        [ui]
        font_family = "Helvetica"
        font_size = 14
        "##,
    )
    .notice;
    assert_eq!(notice.background, Rgb(0x11, 0x11, 0x11));
    assert_eq!(notice.text, Rgb(0x22, 0x22, 0x22));
    assert_eq!(notice.accent, Rgb(0x33, 0x33, 0x33));
    assert_eq!(notice.font_family, "Helvetica");
    assert_eq!(notice.font_size, 14.0);
}

#[test]
fn the_tab_bar_takes_the_tab_colors_and_ui_font_of_the_config() {
    let tabs = Theme::default().tabs;
    assert_eq!(tabs.bar_background, Rgb(0x25, 0x26, 0x2a));
    assert_eq!(tabs.active_background, Rgb(0x1e, 0x1f, 0x22));
    assert_eq!(tabs.active_indicator, Rgb(0x6a, 0xa1, 0xff));
    assert_eq!(tabs.text, Rgb(0x8b, 0x8f, 0x98));
    assert_eq!(tabs.active_text, Rgb(0xd4, 0xd6, 0xdb));
    assert_eq!(tabs.secondary_text, Rgb(0x8b, 0x8f, 0x98));
    assert_eq!(tabs.separator, Rgb(0x39, 0x3b, 0x41));

    let tabs = from_toml(
        "[colors.tab]\nactive_indicator = \"#010203\"\nseparator = \"#040506\"\n\
         [ui]\nfont_family = \"Helvetica\"\nfont_size = 14",
    )
    .tabs;
    assert_eq!(tabs.active_indicator, Rgb(1, 2, 3));
    assert_eq!(tabs.separator, Rgb(4, 5, 6));
    assert_eq!(tabs.font_family, "Helvetica");
    assert_eq!(tabs.font_size, 14.0);
}

#[test]
fn the_new_tab_button_lights_up_like_the_new_workspace_button() {
    // The + in the tab bar is drawn as the + by the workspaces' heading:
    // the bar's muted text, and under the mouse the hover background and
    // the bright text.
    let theme = Theme::default();
    assert_eq!(
        theme.tabs.button_hover_background,
        theme.sidebar.item_hover_background
    );
    assert_eq!(theme.tabs.button_hover_background, Rgb(0x2d, 0x2f, 0x34));

    let tabs = from_toml("[palette]\nelevated = \"#010203\"").tabs;
    assert_eq!(tabs.button_hover_background, Rgb(1, 2, 3));
}

#[test]
fn the_pane_lines_take_the_pane_colors_of_the_config() {
    let panes = Theme::default().panes;
    assert_eq!(panes.divider, Rgb(0x39, 0x3b, 0x41));
    assert_eq!(panes.focus_outline, Rgb(0x6a, 0xa1, 0xff));

    let panes =
        from_toml("[colors.pane]\ndivider = \"#010203\"\nfocus_outline = \"#040506\"").panes;
    assert_eq!(panes.divider, Rgb(1, 2, 3));
    assert_eq!(panes.focus_outline, Rgb(4, 5, 6));
}

#[test]
fn the_pane_lines_follow_the_palette_through_their_defaults() {
    let panes = from_toml("[palette]\nborder = \"#010203\"\naccent = \"#040506\"").panes;
    assert_eq!(panes.divider, Rgb(1, 2, 3));
    assert_eq!(panes.focus_outline, Rgb(4, 5, 6));
}

#[test]
fn the_pane_headers_take_the_pane_colors_and_ui_font_of_the_config() {
    let panes = Theme::default().panes;
    assert!(panes.header);
    assert_eq!(panes.header_background, Rgb(0x25, 0x26, 0x2a));
    assert_eq!(panes.header_text, Rgb(0x8b, 0x8f, 0x98));
    assert_eq!(panes.header_border, Rgb(0x39, 0x3b, 0x41));

    let panes = from_toml(
        "[ui]\npane_header = false\nfont_size = 15\n\
         [colors.pane]\nheader_background = \"#010203\"\nheader_text = \"#040506\"",
    )
    .panes;
    assert!(!panes.header);
    assert_eq!(panes.font_size, 15.);
    assert_eq!(panes.header_background, Rgb(1, 2, 3));
    assert_eq!(panes.header_text, Rgb(4, 5, 6));
}

#[test]
fn the_panes_without_the_focus_take_the_dim_of_the_config() {
    assert_eq!(Theme::default().panes.unfocused_dim, 0.2);
    assert_eq!(
        from_toml("[ui]\nunfocused_pane_dim = 0.4")
            .panes
            .unfocused_dim,
        0.4
    );
}

/// The contrast ratio of WCAG 2 between two colors.
fn contrast(a: Rgb, b: Rgb) -> f32 {
    let luminance = |Rgb(r, g, b): Rgb| {
        let linear = |c: u8| {
            let c = f32::from(c) / 255.;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn the_default_dim_keeps_the_text_of_a_terminal_readable() {
    let theme = Theme::default();
    let (text, background) = (theme.terminal.foreground, theme.terminal.background);
    let dim = theme.panes.unfocused_dim;
    // The dim paints the background over the pane at that opacity.
    let mix = |t: u8, b: u8| (f32::from(t) * (1. - dim) + f32::from(b) * dim).round() as u8;
    let dimmed = Rgb(
        mix(text.0, background.0),
        mix(text.1, background.1),
        mix(text.2, background.2),
    );
    // The level AA of WCAG asks of body text.
    assert!(contrast(dimmed, background) >= 4.5);
    // And it is still clearly darker than the focused pane's text.
    assert!(contrast(dimmed, background) < contrast(text, background) * 0.9);
}

#[test]
fn the_sidebar_takes_the_sidebar_colors_and_ui_font_of_the_config() {
    let sidebar = Theme::default().sidebar;
    assert_eq!(sidebar.background, Rgb(0x25, 0x26, 0x2a));
    assert_eq!(sidebar.border, Rgb(0x39, 0x3b, 0x41));
    assert_eq!(sidebar.section_header_text, Rgb(0x8b, 0x8f, 0x98));
    assert_eq!(sidebar.item_text, Rgb(0xd4, 0xd6, 0xdb));
    assert_eq!(sidebar.item_secondary_text, Rgb(0x8b, 0x8f, 0x98));
    assert_eq!(sidebar.item_hover_background, Rgb(0x2d, 0x2f, 0x34));
    assert_eq!(sidebar.item_active_background, Rgb(0x34, 0x36, 0x3c));
    assert_eq!(sidebar.item_active_indicator, Rgb(0x6a, 0xa1, 0xff));

    let sidebar = from_toml(
        "[colors.sidebar]\nbackground = \"#010203\"\nitem_active_indicator = \"#040506\"\n\
         [ui]\nfont_family = \"Helvetica\"\nfont_size = 14",
    )
    .sidebar;
    assert_eq!(sidebar.background, Rgb(1, 2, 3));
    assert_eq!(sidebar.item_active_indicator, Rgb(4, 5, 6));
    assert_eq!(sidebar.font_family, "Helvetica");
    assert_eq!(sidebar.font_size, 14.0);
}

#[test]
fn every_workspace_color_is_read_from_the_config() {
    let sidebar = from_toml(
        "[colors.workspace]\nicon_1 = \"#010101\"\nicon_2 = \"#020202\"\n\
         icon_3 = \"#030303\"\nicon_4 = \"#040404\"\nicon_5 = \"#050505\"\n\
         icon_6 = \"#060606\"\nicon_text = \"#070707\"",
    )
    .sidebar;
    for color in WorkspaceColor::all() {
        let n = color.index() as u8 + 1;
        assert_eq!(sidebar.workspace_color(color), Rgb(n, n, n));
    }
    assert_eq!(sidebar.workspace_icon_text, Rgb(7, 7, 7));
}

#[test]
fn the_default_workspace_colors_all_differ() {
    let sidebar = Theme::default().sidebar;
    let colors = WorkspaceColor::all().map(|color| sidebar.workspace_color(color));
    assert_eq!(colors[0], Rgb(0x6a, 0xa1, 0xff));
    for (i, a) in colors.iter().enumerate() {
        for b in &colors[i + 1..] {
            assert_ne!(a, b);
        }
    }
}

#[test]
fn the_command_palette_is_drawn_like_the_mock_by_default() {
    let palette = Theme::default().command_palette;
    assert_eq!(palette.background, Rgb(0x2d, 0x2f, 0x34));
    assert_eq!(palette.border, Rgb(0x39, 0x3b, 0x41));
    assert_eq!(palette.text, Rgb(0xd4, 0xd6, 0xdb));
    assert_eq!(palette.secondary_text, Rgb(0x8b, 0x8f, 0x98));
    assert_eq!(palette.selected_background, Rgb(0x34, 0x36, 0x3c));
    assert_eq!(palette.accent, Rgb(0x6a, 0xa1, 0xff));
    assert_eq!(palette.input_background, Rgb(0x1e, 0x1f, 0x22));
    assert_eq!(palette.input_border, Rgb(0x39, 0x3b, 0x41));
}

#[test]
fn the_command_palette_uses_the_palette_the_input_colors_and_the_ui_font() {
    let palette = from_toml(
        r##"
        [palette]
        elevated = "#111111"
        text = "#222222"
        text_muted = "#333333"
        active = "#444444"
        accent = "#555555"
        border = "#666666"
        [colors.input]
        background = "#777777"
        border = "#888888"
        [ui]
        font_family = "Helvetica"
        font_size = 14
        "##,
    )
    .command_palette;
    assert_eq!(palette.background, Rgb(0x11, 0x11, 0x11));
    assert_eq!(palette.text, Rgb(0x22, 0x22, 0x22));
    assert_eq!(palette.secondary_text, Rgb(0x33, 0x33, 0x33));
    assert_eq!(palette.selected_background, Rgb(0x44, 0x44, 0x44));
    assert_eq!(palette.accent, Rgb(0x55, 0x55, 0x55));
    assert_eq!(palette.border, Rgb(0x66, 0x66, 0x66));
    assert_eq!(palette.input_background, Rgb(0x77, 0x77, 0x77));
    assert_eq!(palette.input_border, Rgb(0x88, 0x88, 0x88));
    assert_eq!(palette.font_family, "Helvetica");
    assert_eq!(palette.font_size, 14.0);
}

#[test]
fn the_attention_marks_take_the_warning_color_unless_the_config_sets_their_own() {
    let theme = Theme::default();
    let warning = Rgb(0xf0, 0xb3, 0x5a);
    assert_eq!(theme.tabs.attention, warning);
    assert_eq!(theme.sidebar.attention, warning);
    assert_eq!(theme.panes.attention, warning);

    let theme = from_toml("[palette]\nwarning = \"#010203\"");
    assert_eq!(theme.tabs.attention, Rgb(1, 2, 3));
    assert_eq!(theme.sidebar.attention, Rgb(1, 2, 3));
    assert_eq!(theme.panes.attention, Rgb(1, 2, 3));

    let theme = from_toml(
        "[colors.tab]\nattention = \"#040506\"\n[colors.sidebar]\nattention = \"#070809\"\n\
         [colors.pane]\nattention = \"#0a0b0c\"",
    );
    assert_eq!(theme.tabs.attention, Rgb(4, 5, 6));
    assert_eq!(theme.sidebar.attention, Rgb(7, 8, 9));
    assert_eq!(theme.panes.attention, Rgb(10, 11, 12));
}

#[test]
fn an_agent_awaiting_review_has_a_color_of_its_own_that_the_config_sets() {
    let sidebar = Theme::default().sidebar;
    assert_eq!(sidebar.session_review, Rgb(0xe8, 0x8f, 0xc4));
    assert_ne!(sidebar.session_review, sidebar.session_done);

    let sidebar = from_toml("[palette]\nreview = \"#010203\"").sidebar;
    assert_eq!(sidebar.session_review, Rgb(1, 2, 3));
    let sidebar = from_toml("[colors.status]\nreview = \"#040506\"").sidebar;
    assert_eq!(sidebar.session_review, Rgb(4, 5, 6));
}

/// The dot of a notification a program asked for has the color of the
/// mark that the same notification puts on its tab and its workspace.
#[test]
fn a_program_notification_has_the_color_of_the_attention_marks() {
    let theme = Theme::default();
    assert_eq!(theme.toast.message, theme.tabs.attention);
    assert_eq!(theme.toast.message, theme.sidebar.attention);

    let theme = from_toml("[palette]\nwarning = \"#010203\"");
    assert_eq!(theme.toast.message, Rgb(1, 2, 3));
}

#[test]
fn the_in_app_notifications_take_the_palette_unless_the_config_sets_their_own() {
    let toast = Theme::default().toast;
    assert_eq!(toast.background, Rgb(0x2d, 0x2f, 0x34));
    assert_eq!(toast.border, Rgb(0x39, 0x3b, 0x41));
    assert_eq!(toast.text, Rgb(0xd4, 0xd6, 0xdb));
    assert_eq!(toast.secondary_text, Rgb(0x8b, 0x8f, 0x98));
    assert_eq!(toast.hover_background, Rgb(0x34, 0x36, 0x3c));
    assert_eq!(toast.done, Rgb(0xe8, 0x8f, 0xc4));
    assert_eq!(toast.waiting, Rgb(0xf0, 0xb3, 0x5a));
    assert_eq!(toast.message, Rgb(0xf0, 0xb3, 0x5a));

    let toast = from_toml("[palette]\nreview = \"#010203\"\nelevated = \"#040506\"").toast;
    assert_eq!(toast.done, Rgb(1, 2, 3));
    assert_eq!(toast.background, Rgb(4, 5, 6));

    let toast = from_toml(
        "[colors.toast]\nbackground = \"#010203\"\nwaiting = \"#040506\"\n\
         message = \"#070809\"\n[ui]\nfont_size = 14",
    )
    .toast;
    assert_eq!(toast.background, Rgb(1, 2, 3));
    assert_eq!(toast.waiting, Rgb(4, 5, 6));
    assert_eq!(toast.message, Rgb(7, 8, 9));
    assert_eq!(toast.font_size, 14.0);
}

#[test]
fn the_progress_board_is_drawn_like_the_mock_by_default() {
    let board = Theme::default().board;
    assert_eq!(board.background, Rgb(0x1e, 0x1f, 0x22));
    assert_eq!(board.panel, Rgb(0x25, 0x26, 0x2a));
    assert_eq!(board.border, Rgb(0x39, 0x3b, 0x41));
    assert_eq!(board.title_text, Rgb(0xd4, 0xd6, 0xdb));
    assert_eq!(board.label_text, Rgb(0x8b, 0x8f, 0x98));
    assert_eq!(board.axis_text, Rgb(0x83, 0x87, 0x8f));
    assert_eq!(board.grid_line, Rgb(0x39, 0x3b, 0x41));
    assert_eq!(board.now_line, Rgb(0xd4, 0xd6, 0xdb));
    assert_eq!(board.row_hover_background, Rgb(0x2d, 0x2f, 0x34));
    assert_eq!(board.range_active_background, Rgb(0x34, 0x36, 0x3c));
    // The graph, as the mock's graph of issues.
    assert_eq!(board.node_background, Rgb(0x2d, 0x2f, 0x34));
    assert_eq!(board.link_line, Rgb(0x39, 0x3b, 0x41));
    assert_eq!(board.message_line, Rgb(0x8b, 0x8f, 0x98));
    assert_eq!(board.selected_border, Rgb(0x6a, 0xa1, 0xff));
    assert_eq!(board.idle, Rgb(0x83, 0x87, 0x8f));
    // The states take the colors of the agent states.
    assert_eq!(board.working, Rgb(0x6a, 0xa1, 0xff));
    assert_eq!(board.waiting, Rgb(0xf0, 0xb3, 0x5a));
    assert_eq!(board.review, Rgb(0xe8, 0x8f, 0xc4));
    assert_eq!(board.done, Rgb(0x7f, 0xc9, 0x7f));
    assert_eq!(board.error, Rgb(0xef, 0x6f, 0x6f));
}

#[test]
fn the_progress_board_takes_its_colors_and_the_state_colors_from_the_config() {
    let board = from_toml(
        "[colors.board]\npanel = \"#010203\"\nnow_line = \"#040506\"\n\
         [colors.status]\nrunning = \"#070809\"\nerror = \"#0a0b0c\"\n\
         [ui]\nfont_size = 14",
    )
    .board;
    assert_eq!(board.panel, Rgb(1, 2, 3));
    assert_eq!(board.now_line, Rgb(4, 5, 6));
    assert_eq!(board.working, Rgb(7, 8, 9));
    assert_eq!(board.error, Rgb(10, 11, 12));
    assert_eq!(board.font_size, 14.0);

    let board = from_toml("[palette]\nwarning = \"#010203\"\nactive = \"#040506\"").board;
    assert_eq!(board.waiting, Rgb(1, 2, 3));
    assert_eq!(board.range_active_background, Rgb(4, 5, 6));
}

const TRANSLUCENT_BACKGROUNDS: &str = "[colors.terminal]\nbackground = \"#04050680\"\n\
     [colors.sidebar]\nbackground = \"#01020340\"\n\
     [colors.tab]\nbar_background = \"#070809c0\"\n";

#[test]
fn the_window_is_opaque_and_the_backgrounds_drop_their_alpha_by_default() {
    let theme = Theme::default();
    assert!(!theme.window.blurred);
    assert_eq!(theme.terminal.background_alpha, 1.0);
    assert_eq!(theme.sidebar.background_alpha, 1.0);
    assert_eq!(theme.tabs.bar_background_alpha, 1.0);

    let theme = from_toml(TRANSLUCENT_BACKGROUNDS);
    assert!(!theme.window.blurred);
    assert_eq!(theme.terminal.background, Rgb(4, 5, 6));
    assert_eq!(theme.terminal.background_alpha, 1.0);
    assert_eq!(theme.sidebar.background, Rgb(1, 2, 3));
    assert_eq!(theme.sidebar.background_alpha, 1.0);
    assert_eq!(theme.tabs.bar_background, Rgb(7, 8, 9));
    assert_eq!(theme.tabs.bar_background_alpha, 1.0);
}

#[test]
fn a_blurred_window_keeps_the_alpha_of_the_backgrounds() {
    let theme = from_toml(&format!("{TRANSLUCENT_BACKGROUNDS}[window]\nblur = true\n"));
    assert!(theme.window.blurred);
    assert_eq!(theme.terminal.background, Rgb(4, 5, 6));
    assert_eq!(theme.terminal.background_alpha, 128. / 255.);
    assert_eq!(theme.sidebar.background, Rgb(1, 2, 3));
    assert_eq!(theme.sidebar.background_alpha, 64. / 255.);
    assert_eq!(theme.tabs.bar_background, Rgb(7, 8, 9));
    assert_eq!(theme.tabs.bar_background_alpha, 192. / 255.);
}

#[test]
fn a_blurred_window_with_opaque_colors_keeps_them_opaque() {
    let theme = from_toml("[window]\nblur = true\n");
    assert!(theme.window.blurred);
    assert_eq!(theme.terminal.background_alpha, 1.0);
    assert_eq!(theme.sidebar.background_alpha, 1.0);
    assert_eq!(theme.tabs.bar_background_alpha, 1.0);
}

#[test]
fn the_reported_colors_say_whether_the_pane_background_is_see_through() {
    let opaque = from_toml(TRANSLUCENT_BACKGROUNDS)
        .terminal
        .reported_colors();
    assert!(!opaque.background_is_translucent);
    let blurred = from_toml(&format!("{TRANSLUCENT_BACKGROUNDS}[window]\nblur = true\n"));
    assert!(blurred.terminal.reported_colors().background_is_translucent);
    let blurred_opaque = from_toml("[window]\nblur = true\n");
    assert!(
        !blurred_opaque
            .terminal
            .reported_colors()
            .background_is_translucent
    );
}

#[test]
fn each_kind_of_program_has_a_square_of_its_own_color() {
    let theme = Theme::default();
    let kinds = [
        ProgramIcon::ClaudeCode,
        ProgramIcon::Codex,
        ProgramIcon::Antigravity,
        ProgramIcon::Shell,
        ProgramIcon::Other,
    ];
    assert_eq!(
        kinds.map(|kind| theme.tabs.program_colors.of(kind)),
        [
            Rgb(0xd9, 0x77, 0x57),
            Rgb(0x2f, 0x9e, 0x8f),
            Rgb(0x4c, 0x8d, 0xf6),
            Rgb(0x6b, 0x72, 0x80),
            Rgb(0x8b, 0x6f, 0xd6),
        ]
    );
    // The header of a pane and its tab show the same icon.
    assert_eq!(theme.panes.program_colors, theme.tabs.program_colors);
}

#[test]
fn the_squares_of_the_programs_take_the_colors_of_the_config() {
    let theme = from_toml("[colors.program]\ncodex = \"#010203\"\n");
    assert_eq!(
        theme.tabs.program_colors.of(ProgramIcon::Codex),
        Rgb(1, 2, 3)
    );
    assert_eq!(
        theme.panes.program_colors.of(ProgramIcon::Codex),
        Rgb(1, 2, 3)
    );
    // The others keep their defaults.
    assert_eq!(
        theme.tabs.program_colors.of(ProgramIcon::Shell),
        Theme::default().tabs.program_colors.shell
    );
}

#[test]
fn the_mark_of_a_program_is_white_unless_its_square_is_light() {
    let white = Rgb(0xff, 0xff, 0xff);
    let defaults = Theme::default().tabs.program_colors;
    for square in [
        defaults.claude,
        defaults.codex,
        defaults.antigravity,
        defaults.shell,
        defaults.other,
        Rgb(0, 0, 0),
    ] {
        assert_eq!(ProgramColors::mark_on(square), white, "{square:?}");
    }
    for square in [white, Rgb(0xf0, 0xe6, 0x8c), Rgb(0xd4, 0xd6, 0xdb)] {
        assert_eq!(ProgramColors::mark_on(square), Rgb(0, 0, 0), "{square:?}");
    }
}

#[test]
fn the_theme_carries_the_shape_and_the_cards_of_the_mock() {
    let theme = Theme::default();
    assert_eq!(theme.shape, benterm_config::Shape::default());
    assert_eq!(theme.card.face, Rgb(0x2d, 0x2f, 0x34));
    assert_eq!(theme.card.border, Rgb(0x39, 0x3b, 0x41));
}

#[test]
fn the_cards_of_the_light_appearance_take_the_light_scheme() {
    let config = parse("[light]\ntheme = \"solarized-light\"")
        .unwrap()
        .config
        .for_appearance(benterm_config::Appearance::Light);
    let theme = Theme::from_config(&config);
    assert_eq!(theme.card.face, Rgb(0xff, 0xff, 0xff));
    let border = config.palette.border;
    assert_eq!(theme.card.border, Rgb(border.r, border.g, border.b));
}

#[test]
fn the_cards_follow_the_palette_the_user_wrote() {
    let theme = from_toml("[palette]\nelevated = \"#123456\"\nborder = \"#abcdef\"");
    assert_eq!(theme.card.face, Rgb(0x12, 0x34, 0x56));
    assert_eq!(theme.card.border, Rgb(0xab, 0xcd, 0xef));
}

/// The new values are only carried: what is drawn today keeps its
/// corners, gaps and colors when nothing is set.
#[test]
fn without_settings_what_is_drawn_today_looks_as_before() {
    use benterm_ui::theme::{RADIUS_CARD, RADIUS_CONTROL, RADIUS_PANEL};
    assert_eq!(RADIUS_CONTROL, 4.);
    assert_eq!(RADIUS_CARD, 6.);
    assert_eq!(RADIUS_PANEL, 8.);
    assert_eq!(benterm_ui::design::PANE_GAP, 6.);
    let theme = Theme::default();
    assert_eq!(theme.terminal.padding, 10.);
    assert_eq!(theme.sidebar.background, Rgb(0x25, 0x26, 0x2a));
    assert_eq!(theme.tabs.active_background, Rgb(0x1e, 0x1f, 0x22));
    assert_eq!(theme.panes.divider, Rgb(0x39, 0x3b, 0x41));
    assert_eq!(theme.panes.header_background, Rgb(0x25, 0x26, 0x2a));
    assert_eq!(theme.menu.background, Rgb(0x2d, 0x2f, 0x34));
    assert_eq!(theme.menu.border, Rgb(0x39, 0x3b, 0x41));
}
