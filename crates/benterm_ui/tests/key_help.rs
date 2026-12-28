//! The key help: Cmd-/ shows the keys in effect where the keyboard is, by
//! kind, and Escape gives the keyboard back to the pane it came from
//! with what was typed there kept.

use std::time::{Duration, Instant};

use benterm_layout::PaneId;
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{
    BentermWindow, NewTab, ShownKeyGroup, TerminalView, bind_keys, open_terminal_window,
};
use gpui::{Entity, KeyBinding, TestAppContext, VisualTestContext, WindowHandle};

fn sh(script: &str) -> PtyConfig {
    PtyConfig::command("/bin/sh", ["-c", script])
}

/// Opens a window whose panes all run `pty`, with the app's keys. The
/// terminals' worker threads wake the app from outside the test
/// scheduler, which the scheduler has to be told to accept.
fn open_with(
    pty: PtyConfig,
    cx: &mut TestAppContext,
) -> (WindowHandle<BentermWindow>, VisualTestContext) {
    cx.executor().allow_parking();
    cx.update(bind_keys);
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
    open_with(sh("sleep 100"), cx)
}

fn is_open(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> bool {
    cx.run_until_parked();
    window
        .update(cx, |root, _, _| root.key_help().is_some())
        .unwrap()
}

fn groups(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> Vec<ShownKeyGroup> {
    cx.run_until_parked();
    window
        .update(cx, |root, _, cx| {
            root.key_help()
                .expect("the key help is open")
                .read(cx)
                .groups()
                .to_vec()
        })
        .unwrap()
}

/// The keys of `name` in the group `kind`, if the key help lists it.
fn keys_of(groups: &[ShownKeyGroup], kind: &str, name: &str) -> Option<String> {
    groups
        .iter()
        .find(|group| group.kind == kind)?
        .commands
        .iter()
        .find(|command| command.name == name)
        .map(|command| command.keys.clone())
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

#[gpui::test]
fn cmd_slash_opens_the_key_help_and_takes_the_keys(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    assert!(!is_open(window, &mut cx));
    cx.simulate_keystrokes("cmd-/");
    assert!(is_open(window, &mut cx));
    assert!(!terminal_has_focus(window, &mut cx));
}

#[gpui::test]
fn escape_closes_it_and_gives_the_keys_back_to_the_pane(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    // The second pane has the keyboard before the key help opens.
    cx.simulate_keystrokes("cmd-d");
    cx.run_until_parked();
    let before = focused_pane(window, &mut cx);
    cx.simulate_keystrokes("cmd-/");
    assert!(is_open(window, &mut cx));
    cx.simulate_keystrokes("escape");
    assert!(!is_open(window, &mut cx));
    assert_eq!(focused_pane(window, &mut cx), before);
    assert!(terminal_has_focus(window, &mut cx));
}

#[gpui::test]
fn cmd_slash_again_closes_it(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    cx.simulate_keystrokes("cmd-/");
    cx.simulate_keystrokes("cmd-/");
    assert!(!is_open(window, &mut cx));
    assert!(terminal_has_focus(window, &mut cx));
}

#[gpui::test]
fn the_keys_are_listed_by_kind_with_their_keys(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    cx.simulate_keystrokes("cmd-/");
    let groups = groups(window, &mut cx);
    for (kind, name, keys) in [
        ("Pane", "Split Right", "⌘D"),
        ("Pane", "Split Down", "⇧⌘D"),
        ("Tab", "New Tab", "⌘T"),
        ("Workspace", "New Workspace", "⌘N"),
        ("Command Palette", "Toggle Command Palette", "⌘K"),
        ("Help", "Show Keys", "⌘/"),
    ] {
        assert_eq!(
            keys_of(&groups, kind, name).as_deref(),
            Some(keys),
            "{kind}: {name} is not listed with {keys} in {groups:?}"
        );
    }
    // Only commands with keys, and each kind once, in order of name.
    assert!(groups.iter().all(|group| {
        group
            .commands
            .iter()
            .all(|command| !command.keys.is_empty())
    }));
    let kinds: Vec<&str> = groups.iter().map(|group| group.kind.as_str()).collect();
    let mut sorted = kinds.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(kinds, sorted);
}

#[gpui::test]
fn the_keys_listed_are_the_keys_bound_now(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    cx.update(|_, cx| {
        cx.bind_keys([KeyBinding::new("cmd-alt-t", NewTab, Some("TabGroup"))]);
    });
    cx.simulate_keystrokes("cmd-/");
    let groups = groups(window, &mut cx);
    assert_eq!(keys_of(&groups, "Tab", "New Tab").as_deref(), Some("⌥⌘T"));
}

#[gpui::test]
fn the_palette_opens_the_key_help(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    cx.simulate_keystrokes("cmd-k");
    cx.simulate_input("show keys");
    cx.simulate_keystrokes("enter");
    assert!(is_open(window, &mut cx));
    cx.simulate_keystrokes("escape");
    assert!(!is_open(window, &mut cx));
    assert!(terminal_has_focus(window, &mut cx));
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
    let (window, mut cx) = open_with(hex_dump(), cx);
    let view = terminal(window, &mut cx);
    expect_read(&view, b"", &mut cx);
    cx.simulate_keystrokes("a b");
    expect_read(&view, b"ab", &mut cx);
    cx.simulate_keystrokes("cmd-/");
    assert!(is_open(window, &mut cx));
    cx.simulate_keystrokes("escape");
    assert!(!is_open(window, &mut cx));
    // Neither Cmd-/ nor Escape reached the program, and the next key
    // goes on from what was typed.
    cx.simulate_keystrokes("c");
    expect_read(&view, b"abc", &mut cx);
}
