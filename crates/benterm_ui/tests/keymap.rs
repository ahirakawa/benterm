//! The `[keys]` of the settings: keys bound to the commands of the
//! palette beside the app's own, keys taken away, a setting that runs
//! another command than the app's key did, lines that are skipped, and a
//! saved change that applies at once, and the keys the palette shows.

use benterm_config::{ConfigEvent, parse};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, bind_keys, keymap, open_terminal_window};
use gpui::{TestAppContext, VisualTestContext, WindowHandle};

fn sh(script: &str) -> PtyConfig {
    PtyConfig::command("/bin/sh", ["-c", script])
}

/// Opens a window with the app's keys and the settings `text`.
fn open(text: &str, cx: &mut TestAppContext) -> (WindowHandle<BentermWindow>, VisualTestContext) {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let feed = ConfigFeed::new(parse(text).unwrap());
    let window = cx
        .update(|cx| open_terminal_window(sh("sleep 100"), feed, cx))
        .unwrap();
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    (window, vcx)
}

/// Saves the settings `text`, as the watcher of the file hands it over.
fn save(window: WindowHandle<BentermWindow>, text: &str, cx: &mut VisualTestContext) {
    let event = ConfigEvent::Applied(parse(text).unwrap());
    window
        .update(cx, |root, _, cx| root.apply_config(event, cx))
        .unwrap();
    cx.run_until_parked();
}

/// The panes of the selected tab, each by where its top is.
fn tops(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> Vec<f32> {
    window
        .update(cx, |root, _, cx| {
            let grid = root.grid(cx);
            let grid = grid.read(cx);
            grid.pane_bounds()
                .into_iter()
                .map(|(_, bounds)| f32::from(bounds.top()))
                .collect()
        })
        .unwrap()
}

fn panes(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> usize {
    tops(window, cx).len()
}

fn press(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

fn messages(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> Vec<String> {
    window
        .read_with(cx, |root, _| root.shown_messages())
        .unwrap()
}

#[gpui::test]
fn a_key_of_the_settings_runs_its_command_beside_the_apps_own(cx: &mut TestAppContext) {
    let (window, mut cx) = open("[keys]\n\"cmd-alt-d\" = \"Pane: Split Right\"\n", cx);
    press(&mut cx, "cmd-alt-d");
    assert_eq!(panes(window, &mut cx), 2);
    press(&mut cx, "cmd-d");
    assert_eq!(panes(window, &mut cx), 3);
    assert_eq!(messages(window, &mut cx), Vec::<String>::new());
}

#[gpui::test]
fn no_command_takes_the_key_away(cx: &mut TestAppContext) {
    let (window, mut cx) = open("[keys]\n\"cmd-d\" = \"\"\n", cx);
    press(&mut cx, "cmd-d");
    assert_eq!(panes(window, &mut cx), 1);
    // The other keys stay.
    press(&mut cx, "cmd-shift-d");
    assert_eq!(panes(window, &mut cx), 2);
}

#[gpui::test]
fn a_key_the_app_binds_runs_the_command_of_the_settings_and_the_bar_says_so(
    cx: &mut TestAppContext,
) {
    let (window, mut cx) = open("[keys]\n\"cmd-d\" = \"Pane: Split Down\"\n", cx);
    press(&mut cx, "cmd-d");
    let tops = tops(window, &mut cx);
    assert_eq!(tops.len(), 2);
    assert!(tops[0] != tops[1], "the panes are one above the other");
    let messages = messages(window, &mut cx);
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains("cmd-d"), "{messages:?}");
    assert!(messages[0].contains("Pane: Split Down"), "{messages:?}");
    assert!(messages[0].contains("Pane: Split Right"), "{messages:?}");
}

#[gpui::test]
fn a_line_with_an_unknown_command_or_an_unreadable_key_is_skipped_and_told(
    cx: &mut TestAppContext,
) {
    let (window, mut cx) = open(
        "[keys]\n\
         \"cmd-alt-q\" = \"No Such Command\"\n\
         \"cmd-bogus-x\" = \"Pane: Split Right\"\n\
         \"cmd-alt-e cmd-alt-f\" = \"Pane: Split Right\"\n\
         \"cmd-alt-d\" = \"Pane: Split Right\"\n",
        cx,
    );
    let messages = messages(window, &mut cx);
    assert_eq!(messages.len(), 3, "{messages:?}");
    for key in ["cmd-alt-q", "cmd-bogus-x", "cmd-alt-e cmd-alt-f"] {
        assert!(
            messages.iter().any(|message| message.contains(key)),
            "{key} in {messages:?}"
        );
    }
    // The good line applies all the same.
    press(&mut cx, "cmd-alt-d");
    assert_eq!(panes(window, &mut cx), 2);
}

#[gpui::test]
fn a_saved_change_of_the_keys_applies_at_once(cx: &mut TestAppContext) {
    let (window, mut cx) = open("", cx);
    save(
        window,
        "[keys]\n\"cmd-alt-d\" = \"Pane: Split Right\"\n\"cmd-d\" = \"\"\n",
        &mut cx,
    );
    press(&mut cx, "cmd-d");
    assert_eq!(panes(window, &mut cx), 1);
    press(&mut cx, "cmd-alt-d");
    assert_eq!(panes(window, &mut cx), 2);
    // Taken out of the settings, the keys run what they ran before.
    save(window, "", &mut cx);
    press(&mut cx, "cmd-alt-d");
    assert_eq!(panes(window, &mut cx), 2);
    press(&mut cx, "cmd-d");
    assert_eq!(panes(window, &mut cx), 3);
}

#[gpui::test]
fn the_key_shown_for_a_command_and_the_list_of_keys_follow_the_settings(cx: &mut TestAppContext) {
    let (_window, mut cx) = open(
        "[keys]\n\"cmd-alt-d\" = \"Pane: Split Right\"\n\"cmd-d\" = \"\"\n",
        cx,
    );
    cx.update(|_, cx| {
        let split = cx.build_action("pane::SplitRight", None).unwrap();
        assert_eq!(keymap::shortcut(split.as_ref(), cx).as_deref(), Some("⌥⌘D"));
        let keys = keymap::keys_in_effect(cx);
        let split_keys: Vec<&str> = keys
            .iter()
            .filter(|key| key.command == "Pane: Split Right")
            .map(|key| key.key.as_str())
            .collect();
        assert_eq!(split_keys, ["cmd-alt-d"]);
        let down = keys
            .iter()
            .find(|key| key.key == "cmd-shift-d")
            .expect("the app's own keys are listed");
        assert_eq!(down.command, "Pane: Split Down");
        assert_eq!(down.context.as_deref(), Some("PaneGrid"));
    });
}

/// The commands bound to `key` now.
fn bound_to(key: &str, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        keymap::keys_in_effect(cx)
            .into_iter()
            .filter(|info| info.key == key)
            .map(|info| info.command)
            .collect()
    })
}

/// Cmd-Q quits in any window, bound without a context.
#[gpui::test]
fn a_key_the_app_binds_everywhere_runs_the_command_of_the_settings_and_the_bar_says_so(
    cx: &mut TestAppContext,
) {
    let (window, mut cx) = open("[keys]\n\"cmd-q\" = \"Pane: Split Right\"\n", cx);
    assert_eq!(bound_to("cmd-q", &mut cx), ["Pane: Split Right"]);
    let messages = messages(window, &mut cx);
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains("cmd-q"), "{messages:?}");
    assert!(messages[0].contains("Quit"), "{messages:?}");
    // The menu shows the key in effect: none for Quit.
    cx.update(|_, cx| {
        let quit = cx.build_action("app::Quit", None).unwrap();
        assert_eq!(keymap::shortcut(quit.as_ref(), cx), None);
    });
    press(&mut cx, "cmd-q");
    assert_eq!(panes(window, &mut cx), 2);
}

#[gpui::test]
fn no_command_takes_away_a_key_the_app_binds_everywhere(cx: &mut TestAppContext) {
    let (_window, mut cx) = open("[keys]\n\"cmd-q\" = \"\"\n", cx);
    assert_eq!(bound_to("cmd-q", &mut cx), Vec::<String>::new());
}

/// What the palette shows for each command, opened over the focused
/// pane: its name and its keys.
fn palette_rows(
    window: WindowHandle<BentermWindow>,
    cx: &mut VisualTestContext,
) -> Vec<(String, String)> {
    press(cx, "cmd-k");
    let rows = window
        .update(cx, |root, _, cx| {
            root.command_palette()
                .expect("the palette is open")
                .read(cx)
                .shown(cx)
                .into_iter()
                .map(|command| (command.name, command.keys))
                .collect()
        })
        .unwrap();
    press(cx, "escape");
    rows
}

fn keys_in_palette(rows: &[(String, String)], name: &str) -> String {
    rows.iter()
        .find(|(shown, _)| shown == name)
        .unwrap_or_else(|| panic!("{name} is in {rows:?}"))
        .1
        .clone()
}

#[gpui::test]
fn the_palette_shows_the_keys_of_the_settings(cx: &mut TestAppContext) {
    let (window, mut cx) = open(
        "[keys]\n\"cmd-alt-d\" = \"Pane: Split Right\"\n\"cmd-shift-d\" = \"\"\n",
        cx,
    );
    let rows = palette_rows(window, &mut cx);
    assert_eq!(keys_in_palette(&rows, "Pane: Split Right"), "⌥⌘D");
    // A command whose key is taken away shows none.
    assert_eq!(keys_in_palette(&rows, "Pane: Split Down"), "");
    // The other commands keep their keys.
    assert_eq!(keys_in_palette(&rows, "Tab: New Tab"), "⌘T");
}

/// The bar tells about a key of the app that runs another command now;
/// the palette shows the keys in effect all the same.
#[gpui::test]
fn the_palette_shows_the_keys_in_effect_while_the_bar_tells_about_them(cx: &mut TestAppContext) {
    let (window, mut cx) = open("[keys]\n\"cmd-t\" = \"Pane: Split Down\"\n", cx);
    assert_eq!(messages(window, &mut cx).len(), 1);
    let rows = palette_rows(window, &mut cx);
    assert_eq!(keys_in_palette(&rows, "Pane: Split Down"), "⌘T");
    // The key went to the command of the settings.
    assert_eq!(keys_in_palette(&rows, "Tab: New Tab"), "");
    // A command the settings leave alone keeps its key.
    assert_eq!(keys_in_palette(&rows, "Pane: Split Right"), "⌘D");
    assert_eq!(keys_in_palette(&rows, "Tab: Close"), "⌘W");
}

/// A key with no cmd, ctrl or alt that types a character, or Enter, Tab,
/// Space or Backspace, would no longer reach the terminal: the line is
/// skipped and told, and the key types as before.
#[gpui::test]
fn a_key_that_types_into_the_terminal_is_skipped_and_told(cx: &mut TestAppContext) {
    let plain = [
        "a",
        "A",
        "shift-a",
        "7",
        "/",
        "enter",
        "tab",
        "space",
        "backspace",
        "shift-enter",
    ];
    let mut text = String::from("[keys]\n");
    for key in plain {
        text.push_str(&format!("\"{key}\" = \"Pane: Split Right\"\n"));
    }
    text.push_str("\"ctrl-a\" = \"Pane: Split Right\"\n");
    let (window, mut cx) = open(&text, cx);
    let messages = messages(window, &mut cx);
    assert_eq!(messages.len(), plain.len(), "{messages:?}");
    for key in plain {
        assert!(
            messages
                .iter()
                .any(|message| message.starts_with(&format!("keys.{key}:"))
                    && message.contains("terminal")),
            "{key} in {messages:?}"
        );
    }
    press(&mut cx, "a");
    press(&mut cx, "enter");
    assert_eq!(panes(window, &mut cx), 1);
    // A key with ctrl held is bound.
    press(&mut cx, "ctrl-a");
    assert_eq!(panes(window, &mut cx), 2);
}

/// Taking such a key away binds nothing to it, and is not told.
#[gpui::test]
fn taking_away_a_key_that_types_is_not_told(cx: &mut TestAppContext) {
    let (window, mut cx) = open("[keys]\n\"a\" = \"\"\n", cx);
    assert_eq!(messages(window, &mut cx), Vec::<String>::new());
}

/// A key name the keyboard has no key for, a key of modifiers alone, or
/// no key after the modifiers, does not read, for a binding or for
/// taking a key away.
#[gpui::test]
fn a_key_that_does_not_read_is_skipped_and_told(cx: &mut TestAppContext) {
    let unreadable = ["cmd-bogus", "cmd-shift", "cmd-", "ctrl-f99", "alt-enterr"];
    let mut text = String::from("[keys]\n");
    for key in unreadable {
        text.push_str(&format!("\"{key}\" = \"Pane: Split Right\"\n"));
    }
    text.push_str("\"cmd-nokey\" = \"\"\n");
    text.push_str("\"cmd-alt-f12\" = \"Pane: Split Right\"\n");
    text.push_str("\"cmd-alt--\" = \"Pane: Split Down\"\n");
    let (window, mut cx) = open(&text, cx);
    let messages = messages(window, &mut cx);
    assert_eq!(messages.len(), unreadable.len() + 1, "{messages:?}");
    for key in unreadable.iter().chain(&["cmd-nokey"]) {
        assert!(
            messages
                .iter()
                .any(|message| message.starts_with(&format!("keys.{key}:"))
                    && message.contains("is not a key")),
            "{key} in {messages:?}"
        );
    }
    assert_eq!(bound_to("cmd-bogus", &mut cx), Vec::<String>::new());
    assert_eq!(bound_to("cmd-alt-f12", &mut cx), ["Pane: Split Right"]);
    assert!(
        bound_to("cmd-alt--", &mut cx).contains(&"Pane: Split Down".to_string()),
        "a hyphen after the modifiers is the key -"
    );
}

/// 20,000 lines that each bind a key apply in about the time of a few
/// hundred: the work of a line does not grow with the commands of the
/// app or with the lines before it.
#[gpui::test]
fn many_lines_of_keys_apply_quickly(cx: &mut TestAppContext) {
    const LINES: usize = 20_000;
    let mut keys = Vec::new();
    let mut names: Vec<String> = ('a'..='z').chain('0'..='9').map(String::from).collect();
    names.extend(
        [
            "enter", "tab", "space", "escape", "up", "down", "home", "end",
        ]
        .map(String::from),
    );
    names.extend((1..=35).map(|n| format!("f{n}")));
    // Each order of each set of modifiers with one of cmd, ctrl, alt or fn.
    let mut orders: Vec<Vec<&str>> = vec![Vec::new()];
    for _ in 0..5 {
        let longer: Vec<Vec<&str>> = orders
            .iter()
            .flat_map(|order| {
                ["cmd", "ctrl", "alt", "shift", "fn"]
                    .into_iter()
                    .filter(|m| !order.contains(m))
                    .map(|m| [order.clone(), vec![m]].concat())
                    .collect::<Vec<_>>()
            })
            .collect();
        orders.extend(longer);
    }
    orders.sort();
    orders.dedup();
    orders.retain(|order| order.iter().any(|m| *m != "shift"));
    'all: for order in &orders {
        for name in &names {
            keys.push(benterm_config::KeySetting {
                key: format!("{}-{name}", order.join("-")),
                command: "Pane: Split Right".into(),
            });
            if keys.len() == LINES {
                break 'all;
            }
        }
    }
    assert_eq!(keys.len(), LINES);
    cx.update(bind_keys);
    // The time this thread ran, which a machine busy with other programs
    // does not stretch as it does the time on the wall.
    let started = thread_time();
    cx.update(|cx| keymap::apply(&keys, cx));
    let took = thread_time() - started;
    assert!(took < std::time::Duration::from_secs(2), "took {took:?}");
}

/// The time the calling thread has run for.
fn thread_time() -> std::time::Duration {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid timespec for the call to fill.
    let read = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut now) };
    assert_eq!(read, 0);
    std::time::Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
}
