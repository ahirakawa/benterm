//! The window's top row, which takes the place of the title bar: the
//! traffic lights, the tabs, and the empty parts that move the window.

#[path = "common/old_look.rs"]
mod old_look;
use old_look::old_look;

use std::cell::Cell;
use std::rc::Rc;

use benterm_layout::TabId;
use benterm_layout::titlebar::{TITLEBAR_HEIGHT, TRAFFIC_LIGHTS_END};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::titlebar::TitlebarCalls;
use benterm_ui::{BentermWindow, MainView, bind_keys, open_terminal_window};
use gpui::{
    Bounds, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext,
    VisualTestContext, WindowHandle, point, px, size,
};

/// A window with the app's key bindings, and the calls the top row makes
/// on it counted instead of made: the test platform's window cannot move.
struct Benterm {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    moves: Rc<Cell<usize>>,
    double_clicks: Rc<Cell<usize>>,
}

fn open(cx: &mut TestAppContext) -> Benterm {
    open_with(ConfigFeed::defaults(), cx)
}

/// The window of before, whose sidebar has the Workspaces part at its
/// top, under the traffic lights.
fn open_old(cx: &mut TestAppContext) -> Benterm {
    open_with(
        ConfigFeed::new(benterm_config::parse(&old_look("")).unwrap()),
        cx,
    )
}

fn open_with(feed: ConfigFeed, cx: &mut TestAppContext) -> Benterm {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let (moves, double_clicks) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    cx.update(|cx| {
        let (m, d) = (moves.clone(), double_clicks.clone());
        cx.set_global(TitlebarCalls::new(
            move |_| m.set(m.get() + 1),
            move |_| d.set(d.get() + 1),
        ));
    });
    let pty = PtyConfig::command("/bin/sh", ["-c", "sleep 100"]);
    let window = cx.update(|cx| open_terminal_window(pty, feed, cx)).unwrap();
    let cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    Benterm {
        window,
        cx,
        moves,
        double_clicks,
    }
}

impl Benterm {
    /// The bounds of the element with debug selector `name`, in a frame
    /// drawn after the last change.
    fn bounds(&mut self, name: &'static str) -> Bounds<Pixels> {
        self.cx.run_until_parked();
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
        self.cx
            .debug_bounds(name)
            .unwrap_or_else(|| panic!("{name} is not drawn"))
    }

    fn drawn(&mut self, name: &'static str) -> bool {
        self.cx.run_until_parked();
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
        self.cx.debug_bounds(name).is_some()
    }

    fn width(&mut self) -> Pixels {
        self.cx.update(|window, _| window.viewport_size().width)
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn full_screen(&mut self) {
        self.cx.update(|window, _| window.toggle_fullscreen());
        self.cx.run_until_parked();
    }

    fn tabs(&mut self) -> Vec<TabId> {
        self.window
            .update(&mut self.cx, |root, _, cx| root.tabs().read(cx).tabs())
            .unwrap()
    }

    /// Presses the left button at `at`, moves the mouse a pixel with it
    /// down, as the first move of a drag may be, and lets it go. Returns how many times the window was asked
    /// to move with the mouse.
    fn drag(&mut self, at: Point<Pixels>) -> usize {
        let before = self.moves.get();
        let none = Modifiers::none();
        let to = at + point(px(1.), px(0.));
        self.cx.simulate_mouse_down(at, MouseButton::Left, none);
        self.cx.simulate_mouse_move(to, MouseButton::Left, none);
        self.cx.simulate_mouse_up(to, MouseButton::Left, none);
        self.cx.run_until_parked();
        self.moves.get() - before
    }

    /// Double-clicks at `at`. Returns how many times the window was told
    /// of a double click on its title bar.
    fn double_click(&mut self, at: Point<Pixels>) -> usize {
        let before = self.double_clicks.get();
        for click_count in [1, 2] {
            self.cx.simulate_event(MouseDownEvent {
                position: at,
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count,
                first_mouse: false,
            });
            self.cx.simulate_event(MouseUpEvent {
                position: at,
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count,
            });
        }
        self.cx.run_until_parked();
        self.double_clicks.get() - before
    }

    /// Asserts that a drag at `at` moves the window once and a double
    /// click there reaches the window once.
    fn assert_moves_the_window(&mut self, at: Point<Pixels>, place: &str) {
        assert_eq!(self.drag(at), 1, "a drag {place} at {at:?}");
        assert_eq!(self.double_click(at), 1, "a double click {place} at {at:?}");
        assert_eq!(self.drag(at), 1, "a second drag {place} at {at:?}");
    }

    fn assert_leaves_the_window(&mut self, at: Point<Pixels>, place: &str) {
        assert_eq!(self.drag(at), 0, "a drag {place} at {at:?}");
        assert_eq!(self.double_click(at), 0, "a double click {place} at {at:?}");
    }

    /// Opens the peek at the pane of a second tab, with the first tab on
    /// view.
    fn peek_at_another_tab(&mut self) {
        self.keys("cmd-t");
        let pane = self
            .window
            .update(&mut self.cx, |root, _, cx| root.grid(cx).read(cx).focused())
            .unwrap();
        self.keys("cmd-1");
        let opened = self
            .window
            .update(&mut self.cx, |root, window, cx| root.peek(pane, window, cx))
            .unwrap();
        assert!(opened);
    }

    fn show(&mut self, view: MainView) {
        self.window
            .update(&mut self.cx, |root, window, cx| {
                root.show_view(view, window, cx)
            })
            .unwrap();
        self.cx.run_until_parked();
        assert!(self.drawn("view-bar"), "{view:?} has the bar of a view");
    }
}

fn middle_left(bounds: Bounds<Pixels>, by: f32) -> Point<Pixels> {
    point(bounds.left() + px(by), bounds.center().y)
}

#[gpui::test]
fn the_tabs_and_the_sidebar_leave_the_traffic_lights_alone(cx: &mut TestAppContext) {
    let mut benterm = open_old(cx);

    // The open sidebar is under the traffic lights, and starts below them.
    assert!(benterm.bounds("tab-0").left() >= px(TRAFFIC_LIGHTS_END));
    assert!(benterm.bounds("workspace-new").top() >= px(TITLEBAR_HEIGHT));

    // The collapsed one is narrower than they are: the tabs move right.
    benterm.keys("cmd-shift-\\");
    let tab = benterm.bounds("tab-0");
    assert!(tab.left() >= px(TRAFFIC_LIGHTS_END), "{tab:?}");
    assert!(benterm.bounds("sidebar-expand").top() >= px(TITLEBAR_HEIGHT));
}

#[gpui::test]
fn a_full_screen_window_leaves_no_room_for_traffic_lights(cx: &mut TestAppContext) {
    let mut benterm = open_old(cx);
    benterm.full_screen();
    // The open sidebar starts at the top.
    assert!(benterm.bounds("workspace-new").top() < px(TITLEBAR_HEIGHT));

    benterm.keys("cmd-shift-\\");
    assert!(benterm.bounds("tab-0").left() < px(TRAFFIC_LIGHTS_END));
    assert!(benterm.bounds("sidebar-expand").top() < px(TITLEBAR_HEIGHT));
}

#[gpui::test]
fn the_empty_parts_of_the_top_row_move_the_window(cx: &mut TestAppContext) {
    let mut benterm = open_old(cx);
    benterm.keys("cmd-t cmd-t");
    let width = benterm.width();
    let tab = benterm.bounds("tab-0");
    let next = benterm.bounds("tab-1");
    let end = benterm.bounds("tab-bar-end");
    let switch = benterm.bounds("view-switch");

    benterm.assert_moves_the_window(end.center(), "on the end of the tab bar");
    benterm.assert_moves_the_window(middle_left(switch, 10.), "left of the view switch");
    benterm.assert_moves_the_window(point(px(100.), px(18.)), "over the sidebar");
    benterm.assert_moves_the_window(point(tab.center().x, px(2.)), "at the top edge");
    benterm.assert_moves_the_window(point(width - px(4.), px(20.)), "at the right edge");
    benterm.assert_moves_the_window(
        point(tab.center().x, tab.top() - px(2.)),
        "right above a tab",
    );
    benterm.assert_moves_the_window(
        point(tab.center().x, tab.bottom() + px(2.)),
        "right below a tab",
    );
    benterm.assert_moves_the_window(
        point((tab.right() + next.left()) / 2., tab.center().y),
        "between two tabs",
    );

    // With the sidebar collapsed, the space under the traffic lights.
    benterm.keys("cmd-shift-\\");
    benterm.assert_moves_the_window(point(px(60.), px(20.)), "under the traffic lights");
}

#[gpui::test]
fn the_tabs_and_buttons_of_the_top_row_do_not_move_the_window(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    benterm.keys("cmd-t");
    let tab = benterm.bounds("tab-1");
    benterm.assert_leaves_the_window(tab.center(), "on a tab");
    let switch = benterm.bounds("view-tab-terminals");
    benterm.assert_leaves_the_window(switch.center(), "on a view switch");
    let new = benterm.bounds("tab-new");
    assert_eq!(
        benterm.drag(new.center()),
        0,
        "a drag on the new tab button"
    );
}

#[gpui::test]
fn the_top_row_of_another_view_moves_the_window_once(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    benterm.show(MainView::ProgressBoard);
    let bar = benterm.bounds("view-bar");
    let switch = benterm.bounds("view-switch");

    // The switch is over the bar: the two are one empty part.
    benterm.assert_moves_the_window(middle_left(switch, 10.), "left of the view switch");
    benterm.assert_moves_the_window(middle_left(bar, 200.), "on the bar of the view");
}

#[gpui::test]
fn the_bar_of_another_view_leaves_the_traffic_lights_alone(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    benterm.keys("cmd-shift-\\");
    benterm.show(MainView::ProgressBoard);
    assert!(benterm.bounds("view-bar-label").left() >= px(TRAFFIC_LIGHTS_END));

    benterm.full_screen();
    assert!(benterm.bounds("view-bar-label").left() < px(TRAFFIC_LIGHTS_END));
}

#[gpui::test]
fn the_bar_of_the_peek_leaves_the_traffic_lights_alone_and_moves_the_window(
    cx: &mut TestAppContext,
) {
    let mut benterm = open(cx);
    benterm.keys("cmd-shift-\\");
    benterm.peek_at_another_tab();
    let label = benterm.bounds("peek-label");
    assert!(label.left() >= px(TRAFFIC_LIGHTS_END), "{label:?}");

    benterm.assert_moves_the_window(middle_left(label, -20.), "left of the peek label");
    let title = benterm.bounds("peek-title");
    benterm.assert_moves_the_window(title.center(), "on the title of the peek");
    // The press closes the peek, so only one.
    let close = benterm.bounds("peek-close");
    assert_eq!(
        benterm.drag(close.center()),
        0,
        "a drag on a button of the peek"
    );
}

#[gpui::test]
fn the_bar_of_the_peek_in_full_screen_leaves_no_room(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    benterm.keys("cmd-shift-\\");
    benterm.peek_at_another_tab();
    benterm.full_screen();
    assert!(benterm.bounds("peek-label").left() < px(TRAFFIC_LIGHTS_END));
}

/// Settings of the window of before with a key of a bad value, which
/// the notice bar reports.
fn broken_old_config() -> ConfigFeed {
    ConfigFeed::new(benterm_config::load(&old_look(
        "[terminal]\nfont_size = \"big\"\n",
    )))
}

#[gpui::test]
fn the_notice_bar_leaves_the_top_row_to_the_traffic_lights_and_the_tabs(cx: &mut TestAppContext) {
    let mut benterm = open_with(broken_old_config(), cx);
    let notice = benterm.bounds("notice-bar");
    assert!(notice.top() >= px(TITLEBAR_HEIGHT), "{notice:?}");
    let tab = benterm.bounds("tab-0");
    assert!(tab.bottom() <= px(TITLEBAR_HEIGHT), "{tab:?}");

    benterm.assert_moves_the_window(point(px(100.), px(18.)), "over the sidebar");
    let end = benterm.bounds("tab-bar-end");
    benterm.assert_moves_the_window(end.center(), "on the end of the tab bar");

    // In full screen too, the top row is the tabs'.
    benterm.keys("cmd-shift-\\");
    benterm.full_screen();
    let tab = benterm.bounds("tab-0");
    assert!(tab.left() < px(TRAFFIC_LIGHTS_END), "{tab:?}");
    assert!(tab.bottom() <= px(TITLEBAR_HEIGHT), "{tab:?}");
}

#[gpui::test]
fn the_file_browser_starts_below_the_top_row_which_moves_the_window(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    benterm.keys("cmd-shift-e");
    let browser = benterm.bounds("file-browser");
    assert!(browser.top() >= px(TITLEBAR_HEIGHT), "{browser:?}");
    benterm.assert_moves_the_window(point(browser.center().x, px(18.)), "over the file browser");

    benterm.full_screen();
    assert!(benterm.bounds("file-browser").top() < px(TITLEBAR_HEIGHT));
}

#[gpui::test]
fn a_full_screen_window_is_not_moved_from_its_top_row(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    benterm.full_screen();
    let end = benterm.bounds("tab-bar-end");
    benterm.assert_leaves_the_window(end.center(), "on the end of the tab bar");
}

#[gpui::test]
fn a_tab_dragged_over_the_empty_parts_of_the_bar_does_not_move_the_window(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    // Wide enough for three tabs, each with the icon of its program, to
    // leave an empty end of the bar.
    benterm.cx.simulate_resize(size(px(1200.), px(700.)));
    benterm.keys("cmd-t cmd-t");
    let ids = benterm.tabs();
    let from = benterm.bounds("tab-0").center();
    let end = benterm.bounds("tab-bar-end");
    assert!(end.size.width > px(20.), "{end:?}");
    let end = end.center();
    let none = Modifiers::none();
    let cx = &mut benterm.cx;
    cx.simulate_mouse_down(from, MouseButton::Left, none);
    cx.simulate_mouse_move(from + point(px(10.), px(0.)), MouseButton::Left, none);
    cx.simulate_mouse_move(end, MouseButton::Left, none);
    cx.simulate_mouse_move(end + point(px(10.), px(0.)), MouseButton::Left, none);
    cx.simulate_mouse_up(end, MouseButton::Left, none);
    cx.run_until_parked();

    assert_eq!(benterm.tabs(), vec![ids[1], ids[2], ids[0]]);
    assert_eq!(benterm.moves.get(), 0);
}

/// Drags the first of three tabs to `to`, and returns the order of the
/// tabs after.
fn drop_first_of_three_at(
    to: impl Fn(&[Bounds<Pixels>]) -> Point<Pixels>,
    cx: &mut TestAppContext,
) -> (Vec<TabId>, Vec<TabId>) {
    let mut benterm = open(cx);
    benterm.keys("cmd-t cmd-t");
    let before = benterm.tabs();
    let tabs = [
        benterm.bounds("tab-0"),
        benterm.bounds("tab-1"),
        benterm.bounds("tab-2"),
    ];
    let from = tabs[0].center();
    let to = to(&tabs);
    let none = Modifiers::none();
    let cx = &mut benterm.cx;
    cx.simulate_mouse_down(from, MouseButton::Left, none);
    cx.simulate_mouse_move(from + point(px(10.), px(0.)), MouseButton::Left, none);
    cx.simulate_mouse_move(to, MouseButton::Left, none);
    cx.simulate_mouse_up(to, MouseButton::Left, none);
    cx.run_until_parked();
    assert_eq!(benterm.moves.get(), 0);
    (before, benterm.tabs())
}

#[gpui::test]
fn a_tab_dropped_between_two_tabs_goes_to_the_nearer(cx: &mut TestAppContext) {
    // Nearer the third tab than the second.
    let (ids, after) = drop_first_of_three_at(
        |tabs| point(tabs[2].left() - px(1.), tabs[2].center().y),
        cx,
    );
    assert_eq!(after, vec![ids[1], ids[2], ids[0]]);
}

#[gpui::test]
fn a_tab_dropped_above_another_goes_to_its_place(cx: &mut TestAppContext) {
    let (ids, after) =
        drop_first_of_three_at(|tabs| point(tabs[1].center().x, tabs[1].top() - px(2.)), cx);
    assert_eq!(after, vec![ids[1], ids[0], ids[2]]);
}

#[gpui::test]
fn a_tab_dropped_below_another_goes_to_its_place(cx: &mut TestAppContext) {
    let (ids, after) = drop_first_of_three_at(
        |tabs| point(tabs[2].center().x, tabs[2].bottom() + px(2.)),
        cx,
    );
    assert_eq!(after, vec![ids[1], ids[2], ids[0]]);
}

#[gpui::test]
fn a_view_switch_pressed_and_moved_shows_its_view(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let switch = benterm.bounds("view-tab-progress-board");
    assert_eq!(benterm.drag(switch.center()), 0);
    let shown = benterm
        .window
        .read_with(&benterm.cx, |root, _| root.main_view())
        .unwrap();
    assert_eq!(shown, MainView::ProgressBoard);
}

#[gpui::test]
fn the_heading_of_a_view_says_whose_it_is(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let name = benterm
        .window
        .read_with(&benterm.cx, |root, cx| {
            root.shown_workspace(root.selected_workspace(), cx)
                .unwrap()
                .name
        })
        .unwrap();

    // The diff is of the selected workspace.
    benterm.show(MainView::Diff);
    let diff: &'static str = format!("view-bar-heading:Diff · {name}").leak();
    assert!(benterm.drawn(diff), "{diff}");

    // The progress board is of every workspace.
    benterm.show(MainView::ProgressBoard);
    assert!(benterm.drawn("view-bar-heading:Progress · All workspaces"));
}
