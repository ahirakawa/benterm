//! A window 1100 wide and 640 high, with the shelf, the rack and the
//! edge: the main buttons of each view are inside the window, where a
//! click reaches them, and the click does their work.

use std::rc::Rc;

use benterm_terminal::PtyConfig;
use benterm_ui::ipc;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, MainView, StartedTerminal, bind_keys};
use gpui::{
    Bounds, Modifiers, Pixels, TestAppContext, VisualTestContext, WindowHandle, point, px, size,
};

const WIDTH: f32 = 1100.;
const HEIGHT: f32 = 640.;

struct Benterm {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    _dir: tempfile::TempDir,
}

fn open(cx: &mut TestAppContext) -> Benterm {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let dir = tempfile::tempdir().unwrap();
    let session = Some(dir.path().join("state").join("session.json"));
    let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
    let pty = PtyConfig::command("/bin/sh", ["-c", "sleep 100"]);
    let window = cx
        .update(|cx| {
            ipc::open_session_window(pty, start, None, session, ConfigFeed::defaults(), cx)
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.update(|window, _| window.activate_window());
    cx.simulate_resize(size(px(WIDTH), px(HEIGHT)));
    cx.run_until_parked();
    let mut benterm = Benterm {
        window,
        cx,
        _dir: dir,
    };
    benterm.draw();
    benterm
}

impl Benterm {
    fn root<T>(&mut self, read: impl FnOnce(&BentermWindow, &gpui::App) -> T) -> T {
        self.window.read_with(&self.cx, read).unwrap()
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        self.cx.run_until_parked();
    }

    fn bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        self.draw();
        let selector: &'static str = selector.to_owned().leak();
        self.cx.debug_bounds(selector)
    }

    /// Fails unless `selector` is drawn all inside the window.
    fn assert_inside(&mut self, selector: &str) {
        let bounds = self
            .bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is not drawn"));
        let window = Bounds::new(point(px(0.), px(0.)), size(px(WIDTH), px(HEIGHT)));
        assert!(
            bounds.left() >= window.left()
                && bounds.top() >= window.top()
                && bounds.right() <= window.right()
                && bounds.bottom() <= window.bottom(),
            "{selector} is at {bounds:?}, not all inside the window"
        );
    }

    /// Clicks the middle of `selector`, once it is inside the window.
    fn press(&mut self, selector: &str) {
        self.assert_inside(selector);
        let at = self.bounds(selector).unwrap().center();
        self.cx.simulate_click(at, Modifiers::none());
        self.draw();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.draw();
    }

    fn tab_count(&mut self) -> usize {
        self.root(|root, cx| root.tabs().read(cx).tabs().len())
    }

    fn task_form_is_open(&mut self) -> bool {
        self.root(|root, _| root.task_form().is_some())
    }
}

#[gpui::test]
fn the_buttons_of_the_terminals_are_reached(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    for part in [
        "crew-shelf",
        "workspace-rack-closed",
        "rack-expand",
        "rack-new",
        "view-tab-terminals",
        "view-tab-diff",
        "view-tab-progress-board",
    ] {
        benterm.assert_inside(part);
    }
    assert_eq!(benterm.tab_count(), 1);
    benterm.press("tab-new");
    assert_eq!(benterm.tab_count(), 2);
}

#[gpui::test]
fn the_button_of_the_diff_is_reached(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    benterm.press("view-tab-diff");
    assert_eq!(benterm.root(|root, _| root.main_view()), MainView::Diff);
    benterm.assert_inside("diff-view");
    assert!(!benterm.task_form_is_open());
    benterm.press("diff-new-task");
    assert!(benterm.task_form_is_open());
}

#[gpui::test]
fn the_buttons_of_the_progress_board_are_reached(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    benterm.press("view-tab-progress-board");
    assert_eq!(
        benterm.root(|root, _| root.main_view()),
        MainView::ProgressBoard
    );
    benterm.assert_inside("progress-board");
    benterm.press("view-tab-terminals");
    assert_eq!(
        benterm.root(|root, _| root.main_view()),
        MainView::Terminals
    );
}

#[gpui::test]
fn the_issues_end_inside_the_window(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    benterm.keys("cmd-shift-i");
    assert_eq!(benterm.root(|root, _| root.main_view()), MainView::Issues);
    benterm.assert_inside("issue-graph-view");
    benterm.press("view-tab-terminals");
    assert_eq!(
        benterm.root(|root, _| root.main_view()),
        MainView::Terminals
    );
}

#[gpui::test]
fn the_settings_are_inside_the_window(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    benterm.keys("cmd-,");
    assert!(benterm.root(|root, _| root.settings_view().is_some()));
    benterm.assert_inside("settings-view");
}

#[gpui::test]
fn the_key_help_is_inside_the_window(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    benterm.keys("cmd-/");
    assert!(benterm.root(|root, _| root.key_help().is_some()));
    benterm.assert_inside("key-help");
}

#[gpui::test]
fn a_command_of_the_palette_is_reached(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    benterm.keys("cmd-k");
    assert!(benterm.root(|root, _| root.command_palette().is_some()));
    benterm.assert_inside("command-palette");
    benterm.press("command-0");
    assert!(benterm.root(|root, _| root.command_palette().is_none()));
}
