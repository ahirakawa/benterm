//! The size of the terminal's text, changed with Cmd-+, Cmd-- and Cmd-0
//! or the commands of the palette: every pane of the window takes it at
//! once and tells its program the rows and columns that fit, and a config
//! read again keeps it while the size the config gives stays the same.

use std::time::{Duration, Instant};

use benterm_config::{ConfigEvent, FONT_SIZE_RANGE, parse};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, PaneGrid, TerminalView, bind_keys, keymap, open_terminal_window};
use gpui::{TestAppContext, VisualTestContext, WindowHandle};

/// Prints its size when it starts and again at every change of it.
const REPORTS_ITS_SIZE: &str = "stty -echo; trap 'stty size' WINCH; stty size; \
                                while :; do sleep 0.05; done";

fn open(
    script: &str,
    config: &str,
    cx: &mut TestAppContext,
) -> (WindowHandle<BentermWindow>, VisualTestContext) {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let feed = ConfigFeed::new(parse(config).unwrap());
    let pty = PtyConfig::command("/bin/sh", ["-c", script]);
    let window = cx.update(|cx| open_terminal_window(pty, feed, cx)).unwrap();
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    (window, vcx)
}

fn press(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

/// Saves the settings `text`, as the watcher of the file hands it over.
fn save(window: WindowHandle<BentermWindow>, text: &str, cx: &mut VisualTestContext) {
    let event = ConfigEvent::Applied(parse(text).unwrap());
    window
        .update(cx, |root, _, cx| root.apply_config(event, cx))
        .unwrap();
    cx.run_until_parked();
}

/// The size of the text each pane of the selected tab draws with.
fn sizes(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> Vec<f32> {
    window
        .update(cx, |root, _, cx| {
            let grid = root.grid(cx);
            let grid = grid.read(cx);
            grid.panes()
                .iter()
                .map(|&pane| {
                    grid.terminal(pane)
                        .unwrap()
                        .read(cx)
                        .theme()
                        .terminal
                        .font_size
                })
                .collect()
        })
        .unwrap()
}

fn grid(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> gpui::Entity<PaneGrid> {
    window.update(cx, |root, _, cx| root.grid(cx)).unwrap()
}

/// The last size the program of `view` printed.
fn last_stty_size(view: &TerminalView) -> Option<(u16, u16)> {
    let line = view
        .screen()
        .rows
        .iter()
        .map(|row| row.text())
        .rev()
        .find(|line| !line.trim().is_empty())?;
    let mut numbers = line.split_whitespace().map(|n| n.parse::<u16>().ok());
    Some((numbers.next()??, numbers.next()??))
}

/// The rows and columns of every pane of the selected tab, once each
/// program has printed the size its pane shows.
fn told_sizes(
    window: WindowHandle<BentermWindow>,
    cx: &mut VisualTestContext,
    done: impl Fn(&[(u16, u16)]) -> bool,
) -> Vec<(u16, u16)> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        let grid = grid(window, cx);
        let told = cx.update(|_, cx| {
            let grid = grid.read(cx);
            grid.panes()
                .iter()
                .map(|&pane| {
                    let view = grid.terminal(pane).unwrap().read(cx);
                    let size = view.screen().size;
                    (last_stty_size(view) == Some((size.rows, size.cols)))
                        .then_some((size.rows, size.cols))
                })
                .collect::<Option<Vec<_>>>()
        });
        if let Some(told) = told
            && done(&told)
        {
            return told;
        }
        assert!(Instant::now() < deadline, "the programs were not told");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui::test]
fn the_keys_change_the_size_of_every_pane_and_back(cx: &mut TestAppContext) {
    let (window, mut cx) = open("sleep 100", "[terminal]\nfont_size = 13", cx);
    press(&mut cx, "cmd-d");
    assert_eq!(sizes(window, &mut cx), [13., 13.]);

    press(&mut cx, "cmd-=");
    assert_eq!(sizes(window, &mut cx), [14., 14.]);
    // Cmd-+ is the same key with shift, as macOS may report it.
    press(&mut cx, "cmd-+");
    assert_eq!(sizes(window, &mut cx), [15., 15.]);
    press(&mut cx, "cmd--");
    assert_eq!(sizes(window, &mut cx), [14., 14.]);

    press(&mut cx, "cmd-0");
    assert_eq!(sizes(window, &mut cx), [13., 13.]);
}

#[gpui::test]
fn a_pane_opened_later_takes_the_size_of_the_keys(cx: &mut TestAppContext) {
    let (window, mut cx) = open("sleep 100", "[terminal]\nfont_size = 13", cx);
    press(&mut cx, "cmd-=");
    press(&mut cx, "cmd-d");
    assert_eq!(sizes(window, &mut cx), [14., 14.]);
}

#[gpui::test]
fn the_size_stops_at_the_limits(cx: &mut TestAppContext) {
    let (min, max) = FONT_SIZE_RANGE;
    let (window, mut cx) = open("sleep 100", &format!("[terminal]\nfont_size = {max}"), cx);
    press(&mut cx, "cmd-=");
    assert_eq!(sizes(window, &mut cx), [max]);

    save(window, &format!("[terminal]\nfont_size = {min}"), &mut cx);
    assert_eq!(sizes(window, &mut cx), [min]);
    press(&mut cx, "cmd--");
    assert_eq!(sizes(window, &mut cx), [min]);
}

#[gpui::test]
fn every_program_is_told_the_rows_and_columns_of_the_new_size(cx: &mut TestAppContext) {
    let (window, mut cx) = open(REPORTS_ITS_SIZE, "[terminal]\nfont_size = 13", cx);
    press(&mut cx, "cmd-d");
    let before = told_sizes(window, &mut cx, |told| told.len() == 2);

    for _ in 0..6 {
        press(&mut cx, "cmd-=");
    }
    let larger = told_sizes(window, &mut cx, |told| {
        told.iter()
            .zip(&before)
            .all(|(now, then)| now.0 < then.0 && now.1 < then.1)
    });

    press(&mut cx, "cmd-0");
    told_sizes(window, &mut cx, |told| told == before);
    assert_ne!(larger, before);
}

#[gpui::test]
fn the_size_of_the_keys_stays_while_the_config_keeps_its_size(cx: &mut TestAppContext) {
    let (window, mut cx) = open("sleep 100", "[terminal]\nfont_size = 13", cx);
    press(&mut cx, "cmd-=");
    press(&mut cx, "cmd-=");

    save(window, "[terminal]\nfont_size = 13\npadding = 5", &mut cx);
    assert_eq!(sizes(window, &mut cx), [15.]);

    // Another size in the file is the user's choice now.
    save(window, "[terminal]\nfont_size = 17", &mut cx);
    assert_eq!(sizes(window, &mut cx), [17.]);
    press(&mut cx, "cmd-=");
    press(&mut cx, "cmd-0");
    assert_eq!(sizes(window, &mut cx), [17.]);
}

#[gpui::test]
fn the_commands_are_in_the_palette_with_their_keys(cx: &mut TestAppContext) {
    let (window, mut cx) = open("sleep 100", "", cx);
    press(&mut cx, "cmd-k");
    let shown = window
        .update(&mut cx, |root, _, cx| {
            root.command_palette()
                .expect("the palette is open")
                .read(cx)
                .shown(cx)
        })
        .unwrap();
    let keys_of = |name: &str| {
        shown
            .iter()
            .find(|command| command.name == name)
            .unwrap_or_else(|| panic!("{name} is in the palette"))
            .keys
            .clone()
    };
    assert_eq!(keys_of("Font Size: Increase"), "⌘+");
    assert_eq!(keys_of("Font Size: Decrease"), "⌘-");
    assert_eq!(keys_of("Font Size: Reset"), "⌘0");
}

#[gpui::test]
fn the_keys_of_the_settings_run_the_commands(cx: &mut TestAppContext) {
    let config = "[terminal]\nfont_size = 13\n[keys]\n\
                  \"ctrl-alt-up\" = \"Font Size: Increase\"\n\
                  \"ctrl-alt-down\" = \"Font Size: Decrease\"\n\
                  \"ctrl-alt-r\" = \"Font Size: Reset\"\n";
    let (window, mut cx) = open("sleep 100", config, cx);
    press(&mut cx, "ctrl-alt-up");
    press(&mut cx, "ctrl-alt-up");
    assert_eq!(sizes(window, &mut cx), [15.]);
    press(&mut cx, "ctrl-alt-down");
    assert_eq!(sizes(window, &mut cx), [14.]);
    press(&mut cx, "ctrl-alt-r");
    assert_eq!(sizes(window, &mut cx), [13.]);

    let keys = cx.update(|_, cx| keymap::keys_in_effect(cx));
    for (key, command) in [
        ("cmd-=", "Font Size: Increase"),
        ("cmd--", "Font Size: Decrease"),
        ("cmd-0", "Font Size: Reset"),
    ] {
        assert!(
            keys.iter()
                .any(|info| info.key == key && info.command == command),
            "{key} runs {command}"
        );
    }
}
