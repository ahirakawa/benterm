//! The built-in themes in the command palette: each is listed by name,
//! and choosing one draws the window with it for a while and says what
//! line of the config file keeps it.

use benterm_config::{Appearance, ConfigEvent, builtin_themes, parse, parse_with_theme};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::theme::Theme;
use benterm_ui::{BentermWindow, TryTheme, bind_keys, open_terminal_window};
use gpui::{Action, TestAppContext, VisualTestContext, WindowHandle};

fn open(cx: &mut TestAppContext) -> (WindowHandle<BentermWindow>, VisualTestContext) {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let pty = PtyConfig::command("/bin/sh", ["-c", "sleep 100"]);
    let window = cx
        .update(|cx| open_terminal_window(pty, ConfigFeed::defaults(), cx))
        .unwrap();
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    (window, vcx)
}

fn names(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.run_until_parked();
    window
        .update(cx, |root, _, cx| {
            let palette = root.command_palette().expect("the palette is open");
            palette
                .read(cx)
                .shown(cx)
                .into_iter()
                .map(|command| command.name)
                .collect()
        })
        .unwrap()
}

fn dispatch(window: WindowHandle<BentermWindow>, action: impl Action, cx: &mut VisualTestContext) {
    window
        .update(cx, |_, window, cx| {
            window.dispatch_action(action.boxed_clone(), cx)
        })
        .unwrap();
    cx.run_until_parked();
}

/// The theme the panes of the selected tab draw with.
fn drawn(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> Theme {
    window
        .update(cx, |root, _, cx| root.grid(cx).read(cx).theme().clone())
        .unwrap()
}

fn notice(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> Option<String> {
    window
        .update(cx, |root, _, _| root.theme_notice().map(str::to_owned))
        .unwrap()
}

#[gpui::test]
fn the_palette_lists_every_built_in_theme(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    cx.simulate_keystrokes("cmd-k");
    let names = names(window, &mut cx);
    for theme in builtin_themes() {
        let name = format!("Theme: {}", theme.name);
        assert!(names.contains(&name), "{name} in {names:?}");
    }
}

#[gpui::test]
fn trying_a_theme_draws_with_it_and_says_the_line_to_write(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    let before = drawn(window, &mut cx);
    assert_eq!(notice(window, &mut cx), None);

    dispatch(window, TryTheme("catppuccin-latte".into()), &mut cx);
    let config = parse_with_theme("", "catppuccin-latte").config;
    // The window has no appearance of macOS in a test: it is drawn with
    // the colors of the dark one.
    let wanted = Theme::from_config(&config.for_appearance(Appearance::Dark));
    let theme = drawn(window, &mut cx);
    assert_eq!(theme.terminal.background, wanted.terminal.background);
    assert_eq!(theme.terminal.ansi, wanted.terminal.ansi);
    assert_ne!(theme.terminal.background, before.terminal.background);
    let told = notice(window, &mut cx).expect("a notice");
    assert!(told.contains("[ui]"), "{told}");
    assert!(told.contains("theme = \"catppuccin-latte\""), "{told}");

    // Saving the file draws with its colors again.
    let event = ConfigEvent::Applied(parse("").unwrap());
    window
        .update(&mut cx, |root, _, cx| root.apply_config(event, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        drawn(window, &mut cx).terminal.background,
        before.terminal.background
    );
    assert_eq!(notice(window, &mut cx), None);
}
