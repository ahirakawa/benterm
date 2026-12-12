//! The list of the panes of a tab, which a tab shows under it when the
//! mouse rests on it: the program, the directory and the state of the
//! agent of each pane, and a row to go to the pane with.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use benterm_layout::TabId;
use benterm_terminal::PtyConfig;
use benterm_ui::session_rows::SessionState;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{
    BentermWindow, PaneGrid, SelectNextWorkspace, SelectPreviousWorkspace, TabGroup, TabPaneRow,
    ToggleProgressBoard, bind_keys, open_terminal_window,
};
use gpui::{
    Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, WindowHandle,
    point, px, size,
};

/// A little less than the wait before the list shows.
const TOO_SOON: Duration = Duration::from_millis(300);
/// Longer than the wait before the list shows.
const LONG_ENOUGH: Duration = Duration::from_millis(700);

/// Opens a window whose panes all run `pty`, with the app's key
/// bindings.
fn open(
    pty: PtyConfig,
    cx: &mut TestAppContext,
) -> (WindowHandle<BentermWindow>, VisualTestContext) {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let window = cx
        .update(|cx| open_terminal_window(pty, ConfigFeed::defaults(), cx))
        .unwrap();
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.simulate_resize(size(px(1200.), px(800.)));
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    (window, vcx)
}

fn sh(script: &str) -> PtyConfig {
    PtyConfig::command("/bin/sh", ["-c", script])
}

fn tabs(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> Entity<TabGroup> {
    window
        .update(cx, |root, _, _| root.tabs().clone())
        .expect("the window is open")
}

fn ids(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> Vec<TabId> {
    tabs(window, cx).read_with(cx, |tabs, _| tabs.tabs())
}

fn grid_of(
    window: WindowHandle<BentermWindow>,
    id: TabId,
    cx: &mut VisualTestContext,
) -> Entity<PaneGrid> {
    tabs(window, cx).read_with(cx, |tabs, _| {
        tabs.grid(id).expect("the tab is open").clone()
    })
}

/// The tab whose list of panes is shown, if one is.
fn shown(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> Option<TabId> {
    tabs(window, cx).read_with(cx, |tabs, _| tabs.pane_list())
}

fn rows(
    window: WindowHandle<BentermWindow>,
    id: TabId,
    cx: &mut VisualTestContext,
) -> Vec<TabPaneRow> {
    let tabs = tabs(window, cx);
    cx.update(|_, cx| tabs.read(cx).pane_rows(id, cx))
}

/// Whether GPUI's focus, which decides where typed keys go, is on the
/// focused pane of tab `id`.
fn has_focus(window: WindowHandle<BentermWindow>, id: TabId, cx: &mut VisualTestContext) -> bool {
    let grid = grid_of(window, id, cx);
    let handle = grid.read_with(cx, |grid, cx| {
        grid.terminal(grid.focused())
            .unwrap()
            .read(cx)
            .focus_handle()
            .clone()
    });
    cx.update(|window, _| handle.is_focused(window))
}

/// Draws a frame, for what the last events changed to be on the screen.
fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn bounds(cx: &mut VisualTestContext, name: &str) -> Option<gpui::Bounds<Pixels>> {
    draw(cx);
    cx.debug_bounds(Box::leak(name.to_owned().into_boxed_str()))
}

fn tab_center(position: usize, cx: &mut VisualTestContext) -> Point<Pixels> {
    bounds(cx, &format!("tab-{position}"))
        .expect("the tab is in the tab bar")
        .center()
}

/// Moves the mouse to `at` and lets `wait` pass on the app's clock.
fn rest(cx: &mut VisualTestContext, at: Point<Pixels>, wait: Duration) {
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.run_until_parked();
    cx.executor().advance_clock(wait);
    draw(cx);
}

/// A place low in the window, on the panes.
fn on_the_panes() -> Point<Pixels> {
    point(px(700.), px(600.))
}

/// Lets the app run until `done` holds. The programs run in real time on
/// other threads, hence the polling.
fn wait_until(
    cx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        // The panes read the program in front on a timer of the app's
        // clock, which the test moves.
        cx.executor().advance_clock(Duration::from_millis(25));
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting until {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui::test]
fn resting_on_a_tab_shows_its_panes_under_it_after_a_while(cx: &mut TestAppContext) {
    let (window, mut cx) = open(sh("sleep 100"), cx);
    // A second tab with two panes, which is selected.
    cx.simulate_keystrokes("cmd-t cmd-d");
    let ids = ids(window, &mut cx);

    // The first tab, which has one pane: the list shows it too, once the
    // mouse has stopped on the tab for a while.
    let first = tab_center(0, &mut cx);
    rest(&mut cx, first, TOO_SOON);
    assert_eq!(shown(window, &mut cx), None);
    assert!(bounds(&mut cx, "tab-panes").is_none());
    cx.executor().advance_clock(LONG_ENOUGH - TOO_SOON);
    draw(&mut cx);
    assert_eq!(shown(window, &mut cx), Some(ids[0]));
    let list = bounds(&mut cx, "tab-panes").expect("the list is drawn");
    assert!(bounds(&mut cx, "tab-panes-0").is_some());
    assert!(bounds(&mut cx, "tab-panes-1").is_none());

    // Under the tab, leaving the tab bar to the tabs and to the window's
    // top row.
    let tab = bounds(&mut cx, "tab-0").unwrap();
    assert!(list.top() >= tab.bottom() - px(1.), "{list:?} {tab:?}");
    assert!(
        (list.left() - tab.left()).abs() <= px(1.),
        "{list:?} {tab:?}"
    );

    // The keyboard stays with the selected tab's pane.
    assert!(has_focus(window, ids[1], &mut cx));

    // Moving to another tab shows that tab's list without the wait.
    let second = tab_center(1, &mut cx);
    rest(&mut cx, second, Duration::ZERO);
    assert_eq!(shown(window, &mut cx), Some(ids[1]));
    assert!(bounds(&mut cx, "tab-panes-1").is_some());

    // Leaving the tab hides it.
    let away = on_the_panes();
    rest(&mut cx, away, Duration::ZERO);
    assert_eq!(shown(window, &mut cx), None);
    assert!(bounds(&mut cx, "tab-panes").is_none());
}

#[gpui::test]
fn the_list_stays_while_the_mouse_moves_from_the_tab_into_it(cx: &mut TestAppContext) {
    let (window, mut cx) = open(sh("sleep 100"), cx);
    let id = ids(window, &mut cx)[0];
    let tab = bounds(&mut cx, "tab-0").unwrap();
    rest(&mut cx, tab.center(), LONG_ENOUGH);
    assert_eq!(shown(window, &mut cx), Some(id));

    // Straight down from the tab into the list.
    let row = bounds(&mut cx, "tab-panes-0").unwrap();
    rest(&mut cx, point(tab.center().x, tab.bottom()), Duration::ZERO);
    rest(
        &mut cx,
        point(tab.center().x, row.center().y),
        Duration::ZERO,
    );
    assert_eq!(shown(window, &mut cx), Some(id));

    let away = on_the_panes();
    rest(&mut cx, away, Duration::ZERO);
    assert_eq!(shown(window, &mut cx), None);
}

#[gpui::test]
fn a_row_names_the_program_in_front_and_its_directory(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    // The kernel tells the directory with its links resolved.
    let real = dir.path().canonicalize().unwrap();
    let script = format!("cd '{}' && echo ready && exec sleep 100", real.display());
    let (window, mut cx) = open(sh(&script), cx);
    let id = ids(window, &mut cx)[0];
    let pane = grid_of(window, id, &mut cx).read_with(&cx, |grid, _| grid.focused());
    let wanted = TabPaneRow {
        pane,
        program: "sleep".into(),
        directory: Some(real.display().to_string()),
        state: None,
        focused: true,
    };
    wait_until(&mut cx, "the row names sleep in the directory", |cx| {
        rows(window, id, cx) == vec![wanted.clone()]
    });

    let tab = tab_center(0, &mut cx);
    rest(&mut cx, tab, LONG_ENOUGH);
    assert!(bounds(&mut cx, "tab-panes-0-program:sleep").is_some());
    assert!(
        bounds(
            &mut cx,
            &format!("tab-panes-0-directory:{}", real.display())
        )
        .is_some()
    );
}

#[gpui::test]
fn a_row_tells_the_state_of_the_agent_in_the_pane(cx: &mut TestAppContext) {
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    // A fake Claude Code at its prompt, with a turn over.
    let script = dir.path().join("claude");
    fs::write(
        &script,
        "#!/bin/sh\nprintf '\\033[H\\033[2J● Done.\\r\\n\\r\\n❯ \\r\\n  ? for shortcuts'\nwhile :; do sleep 1; done\n",
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let (window, mut cx) = open(PtyConfig::command(&script, Vec::<String>::new()), cx);
    let id = ids(window, &mut cx)[0];
    wait_until(&mut cx, "the row tells that the agent is idle", |cx| {
        rows(window, id, cx)
            .first()
            .is_some_and(|row| row.state == Some(SessionState::Idle))
    });

    let tab = tab_center(0, &mut cx);
    rest(&mut cx, tab, LONG_ENOUGH);
    assert!(bounds(&mut cx, "tab-panes-0-state:Idle").is_some());
}

#[gpui::test]
fn clicking_a_row_gives_that_pane_of_that_tab_the_keyboard(cx: &mut TestAppContext) {
    let (window, mut cx) = open(sh("sleep 100"), cx);
    // Two panes in the first tab, the right one focused, and a second
    // tab selected.
    cx.simulate_keystrokes("cmd-d cmd-t");
    let ids = ids(window, &mut cx);
    let grid = grid_of(window, ids[0], &mut cx);
    let [left, right] = grid.read_with(&cx, |grid, _| grid.panes())[..] else {
        panic!("expected two panes");
    };
    assert_eq!(grid.read_with(&cx, |grid, _| grid.focused()), right);
    let listed: Vec<_> = rows(window, ids[0], &mut cx)
        .into_iter()
        .map(|row| (row.pane, row.focused))
        .collect();
    assert_eq!(listed, vec![(left, false), (right, true)]);

    let tab = tab_center(0, &mut cx);
    rest(&mut cx, tab, LONG_ENOUGH);
    let row = bounds(&mut cx, "tab-panes-0").expect("the left pane has a row");
    // Into the list, then a click on the row.
    rest(&mut cx, point(tab.x, row.top() + px(1.)), Duration::ZERO);
    cx.simulate_click(row.center(), Modifiers::none());
    draw(&mut cx);

    let selected = tabs(window, &mut cx).read_with(&cx, |tabs, _| tabs.selected());
    assert_eq!(selected, ids[0]);
    assert_eq!(grid.read_with(&cx, |grid, _| grid.focused()), left);
    assert!(has_focus(window, ids[0], &mut cx));
    // The list has done its work.
    assert_eq!(shown(window, &mut cx), None);
    assert!(bounds(&mut cx, "tab-panes").is_none());
}

#[gpui::test]
fn pressing_a_tab_hides_its_list_and_the_tab_still_drags(cx: &mut TestAppContext) {
    let (window, mut cx) = open(sh("sleep 100"), cx);
    cx.simulate_keystrokes("cmd-t cmd-t");
    let ids = ids(window, &mut cx);

    let from = tab_center(0, &mut cx);
    let to = tab_center(2, &mut cx);
    rest(&mut cx, from, LONG_ENOUGH);
    assert_eq!(shown(window, &mut cx), Some(ids[0]));

    let none = Modifiers::none();
    cx.simulate_mouse_down(from, MouseButton::Left, none);
    draw(&mut cx);
    assert_eq!(shown(window, &mut cx), None);
    cx.simulate_mouse_move(from + point(px(10.), px(0.)), MouseButton::Left, none);
    cx.simulate_mouse_move(to, MouseButton::Left, none);
    // The tab the drag passes over shows no list while the button is
    // down.
    cx.executor().advance_clock(LONG_ENOUGH);
    draw(&mut cx);
    assert_eq!(shown(window, &mut cx), None);
    cx.simulate_mouse_up(to, MouseButton::Left, none);
    cx.run_until_parked();

    assert_eq!(self::ids(window, &mut cx), vec![ids[1], ids[2], ids[0]]);
    assert_eq!(shown(window, &mut cx), None);
}

/// Hides the tab bar with the action `away` and brings it back with
/// `back`, while the pointer moves from the first tab onto the panes. The
/// tab bar gets no word that the pointer left its tab, as nothing of it
/// is drawn in between. The actions are dispatched as a key press runs
/// them, without the frames the test's key presses draw for each
/// modifier, in which the tab would hear that the keyboard was used last.
/// `setup` are keys pressed first, and `wait` is how long the pointer
/// rests on the tab before `away`.
fn hide_and_come_back(
    setup: &str,
    away: impl gpui::Action,
    back: impl gpui::Action,
    wait: Duration,
    cx: &mut TestAppContext,
) -> (
    WindowHandle<BentermWindow>,
    VisualTestContext,
    Entity<TabGroup>,
) {
    let (window, mut cx) = open(sh("sleep 100"), cx);
    if !setup.is_empty() {
        cx.simulate_keystrokes(setup);
        draw(&mut cx);
    }
    let group = tabs(window, &mut cx);
    let tab = tab_center(0, &mut cx);
    rest(&mut cx, tab, wait);

    cx.dispatch_action(away);

    draw(&mut cx);
    // The wait ends, if it had not, while the tab bar is hidden.
    cx.executor().advance_clock(LONG_ENOUGH);
    draw(&mut cx);
    rest(&mut cx, on_the_panes(), Duration::ZERO);
    cx.dispatch_action(back);
    draw(&mut cx);
    assert_eq!(tabs(window, &mut cx), group, "the first tab bar is back");
    (window, cx, group)
}

/// Whether the list of the tab bar `group` is shown or drawn.
fn listed(group: &Entity<TabGroup>, cx: &mut VisualTestContext) -> bool {
    group.read_with(cx, |tabs, _| tabs.pane_list()).is_some() || bounds(cx, "tab-panes").is_some()
}

#[gpui::test]
fn a_list_shown_when_the_workspace_changes_is_gone_on_return(cx: &mut TestAppContext) {
    // A second workspace, and back to the first.
    let (_, mut cx, group) = hide_and_come_back(
        "cmd-n ctrl-cmd-[",
        SelectNextWorkspace,
        SelectPreviousWorkspace,
        LONG_ENOUGH,
        cx,
    );
    assert!(!listed(&group, &mut cx));
}

#[gpui::test]
fn a_list_waited_for_when_the_workspace_changes_is_not_shown_on_return(cx: &mut TestAppContext) {
    let (_, mut cx, group) = hide_and_come_back(
        "cmd-n ctrl-cmd-[",
        SelectNextWorkspace,
        SelectPreviousWorkspace,
        TOO_SOON,
        cx,
    );
    assert!(!listed(&group, &mut cx));
}

#[gpui::test]
fn a_list_shown_when_another_view_takes_the_panes_is_gone_on_return(cx: &mut TestAppContext) {
    let (_, mut cx, group) = hide_and_come_back(
        "",
        ToggleProgressBoard,
        ToggleProgressBoard,
        LONG_ENOUGH,
        cx,
    );
    assert!(!listed(&group, &mut cx));
}
