//! The settings screen: Cmd-, shows the settings in use without changing
//! them, and the hints the user hid, each of which it shows again.
//! Escape gives the keyboard back to the pane it came from.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use benterm_layout::{Hint, PaneId};
use benterm_session::{read_hidden_hints, write_hidden_hints};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{
    BentermWindow, TerminalView, ToggleProgressBoard, bind_keys, open_terminal_window, start_hints,
};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, WindowHandle};

fn sh(script: &str) -> PtyConfig {
    PtyConfig::command("/bin/sh", ["-c", script])
}

/// Opens a window whose panes all run `pty`, with the app's keys and the
/// hints file `hints`. The terminals' worker threads wake the app from
/// outside the test scheduler, which the scheduler has to be told to
/// accept.
fn open_with(
    pty: PtyConfig,
    hints: Option<PathBuf>,
    cx: &mut TestAppContext,
) -> (WindowHandle<BentermWindow>, VisualTestContext) {
    cx.executor().allow_parking();
    cx.update(|cx| {
        bind_keys(cx);
        start_hints(hints, cx);
    });
    let window = cx
        .update(|cx| open_terminal_window(pty, ConfigFeed::defaults(), cx))
        .unwrap();
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    // Focus changes are only reported in the active window.
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    (window, vcx)
}

fn open(cx: &mut TestAppContext) -> (WindowHandle<BentermWindow>, VisualTestContext) {
    open_with(sh("sleep 100"), None, cx)
}

fn is_open(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> bool {
    cx.run_until_parked();
    window
        .update(cx, |root, _, _| root.settings_view().is_some())
        .unwrap()
}

fn terminal(
    window: WindowHandle<BentermWindow>,
    cx: &mut VisualTestContext,
) -> Entity<TerminalView> {
    window.update(cx, |root, _, cx| root.terminal(cx)).unwrap()
}

fn terminal_has_focus(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> bool {
    let handle = terminal(window, cx).read_with(cx, |view, _| view.focus_handle().clone());
    cx.update(|window, _| handle.is_focused(window))
}

fn focused_pane(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> PaneId {
    window
        .update(cx, |root, _, cx| root.grid(cx).read(cx).focused())
        .unwrap()
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.run_until_parked();
    cx.debug_bounds(selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    cx.run_until_parked();
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn cmd_comma_opens_the_settings_and_escape_gives_the_keys_back(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    cx.simulate_keystrokes("cmd-d");
    cx.run_until_parked();
    let before = focused_pane(window, &mut cx);
    cx.simulate_keystrokes("cmd-,");
    assert!(is_open(window, &mut cx));
    assert!(!terminal_has_focus(window, &mut cx));
    cx.simulate_keystrokes("escape");
    assert!(!is_open(window, &mut cx));
    assert_eq!(focused_pane(window, &mut cx), before);
    assert!(terminal_has_focus(window, &mut cx));
}

#[gpui::test]
fn cmd_comma_again_closes_the_settings(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    cx.simulate_keystrokes("cmd-,");
    cx.simulate_keystrokes("cmd-,");
    assert!(!is_open(window, &mut cx));
    assert!(terminal_has_focus(window, &mut cx));
}

#[gpui::test]
fn the_settings_in_use_are_shown_by_section(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    cx.simulate_keystrokes("cmd-,");
    cx.run_until_parked();
    let (names, pane_header, file) = window
        .update(&mut cx, |root, _, cx| {
            let view = root.settings_view().expect("the settings are open");
            let view = view.read(cx);
            let names: Vec<&'static str> = view.sections().iter().map(|s| s.name).collect();
            let pane_header = view
                .sections()
                .iter()
                .find(|s| s.name == "ui")
                .and_then(|s| s.settings.iter().find(|s| s.key == "pane_header"))
                .map(|s| s.value.clone());
            (names, pane_header, view.file().map(PathBuf::from))
        })
        .unwrap();
    assert_eq!(names, ["ui", "terminal", "keys", "tasks", "stall"]);
    assert_eq!(pane_header.as_deref(), Some("true"));
    // The defaults come from no file.
    assert_eq!(file, None);
    assert!(drawn(&mut cx, "settings-view"));
}

#[gpui::test]
fn the_palette_lists_the_settings_after_the_key_help(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    cx.simulate_keystrokes("cmd-k");
    cx.run_until_parked();
    let names: Vec<String> = window
        .update(&mut cx, |root, _, cx| {
            let palette = root.command_palette().expect("the palette is open");
            palette
                .read(cx)
                .shown(cx)
                .into_iter()
                .map(|command| command.name)
                .collect()
        })
        .unwrap();
    assert_eq!(names[..2], ["Help: Show Keys", "Settings: Show Settings"]);
    cx.simulate_input("show settings");
    cx.simulate_keystrokes("enter");
    assert!(is_open(window, &mut cx));
}

/// Shown once the program reads the keys raw.
const READY: &str = "ready ";

/// A program that prints every byte it reads as two hex digits.
fn hex_dump() -> PtyConfig {
    let script = format!(
        "stty raw -echo; printf '{READY}'; \
         exec perl -e '$| = 1; while (sysread(STDIN, $b, 1)) {{ printf \"%02x \", ord $b }}'"
    );
    PtyConfig::command("/bin/sh", ["-c", script.as_str()])
}

/// Waits until the program has read exactly `bytes`.
fn expect_read(view: &Entity<TerminalView>, bytes: &[u8], cx: &mut VisualTestContext) {
    let wanted: String = bytes.iter().map(|byte| format!("{byte:02x} ")).collect();
    let wanted = wanted.trim_end().to_owned();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        let got = view.read_with(cx, |view, _| {
            let text: String = view.screen().rows.iter().map(|row| row.text()).collect();
            text.split_once(READY)
                .map(|(_, dump)| dump.trim_end().to_owned())
        });
        if got.as_deref() == Some(wanted.as_str()) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the program read {got:?}, expected {wanted:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui::test]
fn opening_it_while_typing_loses_nothing_that_was_typed(cx: &mut TestAppContext) {
    let (window, mut cx) = open_with(hex_dump(), None, cx);
    let view = terminal(window, &mut cx);
    expect_read(&view, b"", &mut cx);
    cx.simulate_keystrokes("a b");
    expect_read(&view, b"ab", &mut cx);
    cx.simulate_keystrokes("cmd-,");
    assert!(is_open(window, &mut cx));
    cx.simulate_keystrokes("escape");
    assert!(!is_open(window, &mut cx));
    cx.simulate_keystrokes("c");
    expect_read(&view, b"abc", &mut cx);
}

#[gpui::test]
fn a_hidden_hint_is_kept_in_the_file_and_the_settings_show_it_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("state").join("hints.json");
    let (window, mut cx) = open_with(sh("sleep 100"), Some(file.clone()), cx);
    // The progress board has no agent yet, and says how to start one.
    cx.dispatch_action(ToggleProgressBoard);
    assert!(drawn(&mut cx, "hint-agents"));
    click(&mut cx, "hint-hide-agents");
    assert!(!drawn(&mut cx, "hint-agents"));
    let deadline = Instant::now() + Duration::from_secs(10);
    while read_hidden_hints(&file) != ["agents"] {
        assert!(
            Instant::now() < deadline,
            "the file has {:?}",
            read_hidden_hints(&file)
        );
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }

    cx.simulate_keystrokes("cmd-,");
    let hidden = window
        .update(&mut cx, |root, _, cx| {
            root.settings_view().unwrap().read(cx).hidden_hints(cx)
        })
        .unwrap();
    assert_eq!(hidden, vec![Hint::Agents]);
    click(&mut cx, "settings-restore-agents");
    let hidden = window
        .update(&mut cx, |root, _, cx| {
            root.settings_view().unwrap().read(cx).hidden_hints(cx)
        })
        .unwrap();
    assert!(hidden.is_empty());
    // Escape gives the keyboard back to the pane, and the terminals come
    // on view, as after the palette.
    cx.simulate_keystrokes("escape");
    cx.dispatch_action(ToggleProgressBoard);
    assert!(drawn(&mut cx, "hint-agents"));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !read_hidden_hints(&file).is_empty() {
        assert!(Instant::now() < deadline);
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui::test]
fn the_hints_hidden_before_a_restart_stay_hidden(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("hints.json");
    write_hidden_hints(&file, &["agents".to_owned()]).unwrap();
    let (_, mut cx) = open_with(sh("sleep 100"), Some(file.clone()), cx);
    cx.dispatch_action(ToggleProgressBoard);
    cx.run_until_parked();
    // The board is drawn without the hint.
    assert!(!drawn(&mut cx, "hint-agents"));
    assert!(fs::metadata(&file).is_ok());
}
