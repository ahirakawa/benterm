//! The icon of the program in front of a pane, at the left of its tab's
//! name and at the left end of its header.

use std::time::{Duration, Instant};

use benterm_layout::PaneId;
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, PaneGrid, bind_keys, open_terminal_window};
use gpui::{Bounds, Entity, Pixels, TestAppContext, VisualTestContext, WindowHandle};

/// Opens a window whose first pane stays in its shell and whose later
/// panes become `sleep`, a program that is neither an agent nor a shell.
fn open(
    cx: &mut TestAppContext,
) -> (
    WindowHandle<BentermWindow>,
    VisualTestContext,
    tempfile::TempDir,
) {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("first");
    let script = format!(
        "if [ -e '{0}' ]; then echo later && exec sleep 100; \
         else touch '{0}'; echo first; sleep 100; fi",
        marker.display()
    );
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let pty = PtyConfig::command("/bin/sh", ["-c", &script]);
    let window = cx
        .update(|cx| open_terminal_window(pty, ConfigFeed::defaults(), cx))
        .unwrap();
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    (window, vcx, dir)
}

fn grid(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> Entity<PaneGrid> {
    window
        .update(cx, |root, _, cx| root.grid(cx))
        .expect("the window is open")
}

fn bounds(cx: &mut VisualTestContext, selector: String) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(Box::leak(selector.into_boxed_str()))
}

/// Lets the app run until the element `selector` is drawn. The programs
/// run in real time, and the panes read the program in front on a timer
/// of the app's clock, which the test moves.
fn wait_for(cx: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.executor().advance_clock(Duration::from_millis(25));
        cx.run_until_parked();
        if let Some(found) = bounds(cx, selector.to_owned()) {
            return found;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {selector}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn header_icon(id: PaneId, kind: &str) -> String {
    format!("pane-icon-{}-{kind}", id.get())
}

#[gpui::test]
fn the_header_shows_the_icon_of_the_program_at_its_left_end(cx: &mut TestAppContext) {
    let (window, mut cx, _dir) = open(cx);
    let first = grid(window, &mut cx).read_with(&cx, |grid, _| grid.focused());
    let icon = wait_for(&mut cx, &header_icon(first, "shell"));
    let header = bounds(&mut cx, format!("pane-header-{}", first.get())).expect("a header");
    assert!(header.contains(&icon.origin) && header.contains(&icon.bottom_right()));
    assert!(
        icon.left() - header.left() < icon.size.width,
        "{icon:?} {header:?}"
    );

    cx.simulate_keystrokes("cmd-d");
    let second = grid(window, &mut cx).read_with(&cx, |grid, _| grid.focused());
    wait_for(&mut cx, &header_icon(second, "program"));
    // Each pane has the icon of its own program.
    assert!(bounds(&mut cx, header_icon(first, "shell")).is_some());
}

#[gpui::test]
fn a_tab_shows_the_icon_of_its_focused_pane_left_of_its_name(cx: &mut TestAppContext) {
    let (window, mut cx, _dir) = open(cx);
    let icon = wait_for(&mut cx, "tab-0-icon-shell");
    let tab = bounds(&mut cx, "tab-0".to_owned()).expect("the tab is drawn");
    assert!(tab.contains(&icon.origin) && tab.contains(&icon.bottom_right()));
    let name = bounds(&mut cx, "tab-0-label".to_owned()).expect("the name is drawn");
    assert!(icon.right() <= name.left(), "{icon:?} {name:?}");

    // The new pane has the focus, and the tab its icon.
    cx.simulate_keystrokes("cmd-d");
    wait_for(&mut cx, "tab-0-icon-program");
    assert_eq!(bounds(&mut cx, "tab-0-icon-shell".to_owned()), None);

    cx.simulate_keystrokes("cmd-alt-left");
    wait_for(&mut cx, "tab-0-icon-shell");
    let _ = grid(window, &mut cx);
}

#[gpui::test]
fn a_tab_shows_its_icon_then_its_name_then_its_progress(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let script = r#"printf '\033]7501;state=working:app=deploy:progress=40\033\\'; sleep 100"#;
    let pty = PtyConfig::command("/bin/sh", ["-c", script]);
    let window = cx
        .update(|cx| open_terminal_window(pty, ConfigFeed::defaults(), cx))
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let progress = wait_for(&mut cx, "tab-progress-0");
    let name = bounds(&mut cx, "tab-0-label".to_owned()).expect("the name is drawn");
    let icon = ["shell", "program", "claude-code", "codex", "antigravity"]
        .into_iter()
        .find_map(|kind| bounds(&mut cx, format!("tab-0-icon-{kind}")))
        .expect("the icon is drawn");
    assert!(icon.right() <= name.left(), "{icon:?} {name:?}");
    assert!(name.right() <= progress.left(), "{name:?} {progress:?}");
}
