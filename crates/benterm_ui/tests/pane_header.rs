//! The frame and the header row of each pane: the program and its
//! directory, the buttons that split, zoom and close the pane, and the
//! setting that hides the header.

use std::time::{Duration, Instant};

use benterm_layout::{Direction, PaneId};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, PaneGrid, PaneHeader, bind_keys, open_terminal_window};
use gpui::{
    Bounds, Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext,
    WindowHandle, point, px, size,
};

/// The space between two panes, which is also where the border between
/// them is grabbed.
const GAP: Pixels = px(6.);

fn sh(script: &str) -> PtyConfig {
    PtyConfig::command("/bin/sh", ["-c", script])
}

/// Opens a window whose panes all run `script`, with the app's key
/// bindings.
fn open(script: &str, cx: &mut TestAppContext) -> (WindowHandle<BentermWindow>, VisualTestContext) {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let window = cx
        .update(|cx| open_terminal_window(sh(script), ConfigFeed::defaults(), cx))
        .unwrap();
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    (window, vcx)
}

fn grid(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> Entity<PaneGrid> {
    window
        .update(cx, |root, _, cx| root.grid(cx))
        .expect("the window is open")
}

/// Lets the app run until `done` holds for the grid. The programs run in
/// real time on other threads, hence the polling.
fn wait_until(
    window: WindowHandle<BentermWindow>,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&PaneGrid, &gpui::App) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        // The pane reads the program in front on a timer of the app's
        // clock, which the test moves.
        cx.executor().advance_clock(Duration::from_millis(25));
        cx.run_until_parked();
        let grid = grid(window, cx);
        if cx.update(|_, cx| done(grid.read(cx), cx)) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting until {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn find(places: Vec<(PaneId, Bounds<Pixels>)>, id: PaneId) -> Bounds<Pixels> {
    places
        .into_iter()
        .find(|(pane, _)| *pane == id)
        .expect("the pane is on the screen")
        .1
}

/// Presses the button `name` in the header of pane `id`.
fn press(cx: &mut VisualTestContext, id: PaneId, name: &str) {
    let selector = format!("pane-{name}-{}", id.get());
    let button = cx
        .debug_bounds(Box::leak(selector.clone().into_boxed_str()))
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(button.center(), Modifiers::none());
    cx.run_until_parked();
}

fn header_bounds(cx: &mut VisualTestContext, id: PaneId) -> Option<Bounds<Pixels>> {
    let selector = format!("pane-header-{}", id.get());
    cx.debug_bounds(Box::leak(selector.into_boxed_str()))
}

#[gpui::test]
fn each_pane_has_a_frame_of_its_own_with_a_gap_between_them(cx: &mut TestAppContext) {
    let (window, mut cx) = open("sleep 100", cx);
    cx.simulate_keystrokes("cmd-d");
    cx.run_until_parked();
    let grid = grid(window, &mut cx);
    let [left, right] = grid.read_with(&cx, |grid, _| grid.panes())[..] else {
        panic!("expected two panes");
    };
    let frames = grid.read_with(&cx, |grid, _| grid.pane_frames());
    let (left_frame, right_frame) = (find(frames.clone(), left), find(frames, right));
    assert_eq!(right_frame.left() - left_frame.right(), GAP);
    assert_eq!(left_frame.top(), right_frame.top());

    for (id, frame) in [(left, left_frame), (right, right_frame)] {
        let header = header_bounds(&mut cx, id).expect("the pane has a header");
        assert_eq!(header.top(), frame.top());
        assert_eq!(header.left(), frame.left());
        assert_eq!(header.right(), frame.right());
        // The terminal is inside the frame, below the header.
        let content = grid.read_with(&cx, |grid, _| find(grid.pane_bounds(), id));
        assert_eq!(content.top(), header.bottom());
        assert!(content.left() > frame.left() && content.right() < frame.right());
        assert!(content.bottom() < frame.bottom());
    }
}

#[gpui::test]
fn the_header_names_the_program_in_front_and_its_directory(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    // The kernel tells the directory with its links resolved.
    let real = dir.path().canonicalize().unwrap();
    // The line printed wakes the pane, which reads the program in front
    // a little later: by then the shell has become sleep.
    let script = format!("cd '{}' && echo ready && exec sleep 100", real.display());
    let (window, mut cx) = open(&script, &mut *cx);
    let id = grid(window, &mut cx).read_with(&cx, |grid, _| grid.focused());
    let wanted = PaneHeader {
        name: "sleep".into(),
        detail: Some(real.display().to_string()),
    };
    wait_until(
        window,
        &mut cx,
        "the header names sleep in the directory",
        |grid, cx| grid.header(id, cx).as_ref() == Some(&wanted),
    );
}

#[gpui::test]
fn the_header_buttons_split_zoom_and_close_their_own_pane(cx: &mut TestAppContext) {
    let (window, mut cx) = open("sleep 100", cx);
    let grid = grid(window, &mut cx);
    let first = grid.read_with(&cx, |grid, _| grid.focused());

    press(&mut cx, first, "split-right");
    let panes = grid.read_with(&cx, |grid, _| grid.panes());
    let [_, right] = panes[..] else {
        panic!("the right button splits the pane in two: {panes:?}");
    };
    let frames = grid.read_with(&cx, |grid, _| grid.pane_frames());
    assert!(find(frames.clone(), first).right() < find(frames, right).left());
    assert_eq!(grid.read_with(&cx, |grid, _| grid.focused()), right);

    // The button of a pane that is not focused splits that pane.
    press(&mut cx, first, "split-down");
    let panes = grid.read_with(&cx, |grid, _| grid.panes());
    let [_, below, _] = panes[..] else {
        panic!("the down button splits the left pane: {panes:?}");
    };
    let frames = grid.read_with(&cx, |grid, _| grid.pane_frames());
    assert!(find(frames.clone(), first).bottom() < find(frames.clone(), below).top());
    assert_eq!(
        find(frames.clone(), first).left(),
        find(frames, below).left()
    );

    press(&mut cx, right, "zoom");
    assert_eq!(grid.read_with(&cx, |grid, _| grid.zoomed()), Some(right));
    assert_eq!(grid.read_with(&cx, |grid, _| grid.focused()), right);
    press(&mut cx, right, "zoom");
    assert_eq!(grid.read_with(&cx, |grid, _| grid.zoomed()), None);

    press(&mut cx, below, "close");
    assert_eq!(
        grid.read_with(&cx, |grid, _| grid.panes()),
        vec![first, right]
    );
}

#[gpui::test]
fn the_setting_hides_the_header_and_gives_its_room_to_the_terminal(cx: &mut TestAppContext) {
    let (window, mut cx) = open("sleep 100", cx);
    let grid = grid(window, &mut cx);
    let id = grid.read_with(&cx, |grid, _| grid.focused());
    assert!(header_bounds(&mut cx, id).is_some());
    let before = grid.read_with(&cx, |grid, _| find(grid.pane_bounds(), id));

    let config = benterm_config::parse("[ui]\npane_header = false").unwrap();
    window
        .update(&mut cx, |root, _, cx| {
            root.apply_config(benterm_config::ConfigEvent::Applied(config), cx)
        })
        .unwrap();
    cx.run_until_parked();

    assert!(!grid.read_with(&cx, |grid, _| grid.theme().panes.header));
    assert_eq!(header_bounds(&mut cx, id), None);
    let after = grid.read_with(&cx, |grid, _| find(grid.pane_bounds(), id));
    assert!(after.top() < before.top(), "{after:?} {before:?}");
    assert_eq!(after.bottom(), before.bottom());
    // Nor are there buttons to press.
    let close = format!("pane-close-{}", id.get());
    assert_eq!(cx.debug_bounds(Box::leak(close.into_boxed_str())), None);
}

#[gpui::test]
fn a_pane_closed_with_its_header_button_comes_back_with_cmd_shift_t(cx: &mut TestAppContext) {
    let (window, mut cx) = open("sleep 100", cx);
    cx.simulate_keystrokes("cmd-d");
    cx.run_until_parked();
    let grid = grid(window, &mut cx);
    let [first, second] = grid.read_with(&cx, |grid, _| grid.panes())[..] else {
        panic!("expected two panes");
    };
    let place = grid.read_with(&cx, |grid, _| find(grid.pane_frames(), second));

    press(&mut cx, second, "close");
    assert_eq!(grid.read_with(&cx, |grid, _| grid.panes()), vec![first]);

    cx.simulate_keystrokes("cmd-shift-t");
    cx.run_until_parked();
    let grid = self::grid(window, &mut cx);
    let panes = grid.read_with(&cx, |grid, _| grid.panes());
    assert_eq!(panes.len(), 2, "the pane is open again: {panes:?}");
    assert_eq!(panes[0], first);
    let again = grid.read_with(&cx, |grid, _| find(grid.pane_frames(), panes[1]));
    assert_eq!(again, place);
}

/// A point on the name at the left of the header of pane `id`, away
/// from its buttons.
fn on_the_name(cx: &mut VisualTestContext, id: PaneId) -> Point<Pixels> {
    let header = header_bounds(cx, id).expect("the pane has a header");
    point(header.left() + px(20.), header.center().y)
}

#[gpui::test]
fn dragging_a_header_onto_a_side_of_another_pane_moves_the_pane_there(cx: &mut TestAppContext) {
    let (window, mut cx) = open("sleep 100", cx);
    cx.simulate_keystrokes("cmd-d");
    cx.run_until_parked();
    let grid = grid(window, &mut cx);
    let [left, right] = grid.read_with(&cx, |grid, _| grid.panes())[..] else {
        panic!("expected two panes");
    };
    let right_frame = grid.read_with(&cx, |grid, _| find(grid.pane_frames(), right));
    let none = Modifiers::none();

    let from = on_the_name(&mut cx, left);
    cx.simulate_mouse_down(from, MouseButton::Left, none);
    cx.simulate_mouse_move(from + point(px(10.), px(0.)), MouseButton::Left, none);
    // Over the pane being dragged, there is nowhere to drop it.
    cx.simulate_mouse_move(from + point(px(20.), px(0.)), MouseButton::Left, none);
    assert_eq!(grid.read_with(&cx, |grid, _| grid.drop_target()), None);

    // Near the bottom of the other pane, its lower half is shown as the
    // place the pane goes to.
    let to = point(right_frame.center().x, right_frame.bottom() - px(10.));
    cx.simulate_mouse_move(to, MouseButton::Left, none);
    assert_eq!(
        grid.read_with(&cx, |grid, _| grid.drop_target()),
        Some((right, Direction::Down))
    );
    let near_left = point(right_frame.left() + px(10.), right_frame.center().y);
    cx.simulate_mouse_move(near_left, MouseButton::Left, none);
    assert_eq!(
        grid.read_with(&cx, |grid, _| grid.drop_target()),
        Some((right, Direction::Left))
    );

    cx.simulate_mouse_move(to, MouseButton::Left, none);
    cx.simulate_mouse_up(to, MouseButton::Left, none);
    cx.run_until_parked();
    assert_eq!(
        grid.read_with(&cx, |grid, _| grid.panes()),
        vec![right, left]
    );
    let frames = grid.read_with(&cx, |grid, _| grid.pane_frames());
    let (top, bottom) = (find(frames.clone(), right), find(frames, left));
    assert_eq!(top.left(), bottom.left());
    assert!(bottom.top() > top.bottom(), "{top:?} {bottom:?}");
    // The moved pane has the keys, and nothing is shown as a target.
    assert_eq!(grid.read_with(&cx, |grid, _| grid.focused()), left);
    assert_eq!(grid.read_with(&cx, |grid, _| grid.drop_target()), None);
}

#[gpui::test]
fn a_click_or_a_slight_move_on_the_header_moves_no_pane(cx: &mut TestAppContext) {
    let (window, mut cx) = open("sleep 100", cx);
    cx.simulate_keystrokes("cmd-d");
    cx.run_until_parked();
    let grid = grid(window, &mut cx);
    let [left, right] = grid.read_with(&cx, |grid, _| grid.panes())[..] else {
        panic!("expected two panes");
    };
    let frames = grid.read_with(&cx, |grid, _| grid.pane_frames());
    let none = Modifiers::none();

    // A click on the header focuses its pane, as before.
    let at = on_the_name(&mut cx, left);
    cx.simulate_click(at, none);
    cx.run_until_parked();
    assert_eq!(grid.read_with(&cx, |grid, _| grid.focused()), left);

    // A press that moves a pixel is still a click.
    let at = on_the_name(&mut cx, right);
    cx.simulate_mouse_down(at, MouseButton::Left, none);
    cx.simulate_mouse_move(at + point(px(1.), px(0.)), MouseButton::Left, none);
    cx.simulate_mouse_up(at + point(px(1.), px(0.)), MouseButton::Left, none);
    cx.run_until_parked();
    assert_eq!(grid.read_with(&cx, |grid, _| grid.focused()), right);
    assert_eq!(grid.read_with(&cx, |grid, _| grid.pane_frames()), frames);
    assert_eq!(grid.read_with(&cx, |grid, _| grid.drop_target()), None);
}

#[gpui::test]
fn a_header_button_pressed_with_a_shaky_hand_still_does_its_work(cx: &mut TestAppContext) {
    let (window, mut cx) = open("sleep 100", cx);
    let grid = grid(window, &mut cx);
    let id = grid.read_with(&cx, |grid, _| grid.focused());
    let selector = format!("pane-split-right-{}", id.get());
    let button = cx
        .debug_bounds(Box::leak(selector.into_boxed_str()))
        .expect("the button is drawn");
    let none = Modifiers::none();
    let at = button.center();
    let moved = at + point(px(4.), px(0.));
    cx.simulate_mouse_down(at, MouseButton::Left, none);
    cx.simulate_mouse_move(moved, MouseButton::Left, none);
    cx.simulate_mouse_up(moved, MouseButton::Left, none);
    cx.run_until_parked();
    assert_eq!(grid.read_with(&cx, |grid, _| grid.panes().len()), 2);
}

/// With big text, the buttons of a pane as narrow as a pane can be do
/// not all fit in its header. Those that fit are shown, the close button
/// the last to go, and none goes outside the header.
#[gpui::test]
fn a_header_too_narrow_for_its_buttons_shows_those_that_fit(cx: &mut TestAppContext) {
    let (window, mut cx) = open("sleep 100", cx);
    let config = benterm_config::parse("[ui]\nfont_size = 40").unwrap();
    window
        .update(&mut cx, |root, _, cx| {
            root.apply_config(benterm_config::ConfigEvent::Applied(config), cx)
        })
        .unwrap();
    cx.run_until_parked();
    let grid = grid(window, &mut cx);
    let first = grid.read_with(&cx, |grid, _| grid.focused());
    let button = |cx: &mut VisualTestContext, id: PaneId, name: &str| {
        let selector = format!("pane-{name}-{}", id.get());
        cx.debug_bounds(Box::leak(selector.into_boxed_str()))
    };
    for name in ["split-right", "split-down", "zoom", "close"] {
        assert!(
            button(&mut cx, first, name).is_some(),
            "{name} in a wide pane"
        );
    }

    // Split until the panes are too narrow to split again.
    for _ in 0..10 {
        cx.simulate_keystrokes("cmd-d");
        cx.run_until_parked();
    }
    let panes = grid.read_with(&cx, |grid, _| grid.panes());
    let frames = grid.read_with(&cx, |grid, _| grid.pane_frames());
    let narrowest = *panes
        .iter()
        .min_by(|a, b| {
            let (a, b) = (find(frames.clone(), **a), find(frames.clone(), **b));
            a.size.width.partial_cmp(&b.size.width).unwrap()
        })
        .unwrap();
    assert!(find(frames.clone(), narrowest).size.width < px(100.));

    let header = header_bounds(&mut cx, narrowest).expect("the pane has a header");
    let shown: Vec<_> = ["split-right", "split-down", "zoom", "close"]
        .into_iter()
        .filter_map(|name| Some((name, button(&mut cx, narrowest, name)?)))
        .collect();
    assert!(
        shown.iter().any(|(name, _)| *name == "close"),
        "the close button stays: {shown:?}"
    );
    assert!(shown.len() < 4, "not all the buttons fit: {shown:?}");
    for (name, bounds) in &shown {
        assert!(
            bounds.left() >= header.left() && bounds.right() <= header.right(),
            "{name} {bounds:?} is inside the header {header:?}"
        );
    }

    // The close button that stayed still closes its pane.
    press(&mut cx, narrowest, "close");
    assert!(
        !grid
            .read_with(&cx, |grid, _| grid.panes())
            .contains(&narrowest)
    );
}

/// The buttons that fit follow the size of the pane when only the window
/// changes size, with programs that print nothing: no other event comes
/// to draw the headers again.
#[gpui::test]
fn the_header_buttons_follow_a_resize_of_the_window_alone(cx: &mut TestAppContext) {
    let (window, mut cx) = open("sleep 100", cx);
    let config = benterm_config::parse("[ui]\nfont_size = 40").unwrap();
    window
        .update(&mut cx, |root, _, cx| {
            root.apply_config(benterm_config::ConfigEvent::Applied(config), cx)
        })
        .unwrap();
    cx.simulate_resize(size(px(1200.), px(700.)));
    cx.run_until_parked();
    let id = grid(window, &mut cx).read_with(&cx, |grid, _| grid.focused());
    let shown = |cx: &mut VisualTestContext| {
        ["split-right", "split-down", "zoom", "close"]
            .into_iter()
            .filter(|name| {
                let selector = format!("pane-{name}-{}", id.get());
                cx.debug_bounds(Box::leak(selector.into_boxed_str()))
                    .is_some()
            })
            .count()
    };
    assert_eq!(shown(&mut cx), 4, "all the buttons fit in a wide pane");

    cx.simulate_resize(size(px(260.), px(700.)));
    cx.run_until_parked();
    let header = header_bounds(&mut cx, id).expect("the pane has a header");
    assert!(
        header.size.width < px(100.),
        "the pane is narrow: {header:?}"
    );
    assert!(shown(&mut cx) < 4, "not all the buttons fit any more");

    cx.simulate_resize(size(px(1200.), px(700.)));
    cx.run_until_parked();
    assert_eq!(shown(&mut cx), 4, "all the buttons fit again");
}

#[gpui::test]
fn a_zoomed_pane_names_the_hidden_panes_and_has_a_button_to_unzoom(cx: &mut TestAppContext) {
    let (window, mut cx) = open("echo ready && exec sleep 100", cx);
    cx.simulate_keystrokes("cmd-d cmd-shift-d");
    cx.run_until_parked();
    let grid = grid(window, &mut cx);
    let [first, _, _] = grid.read_with(&cx, |grid, _| grid.panes())[..] else {
        panic!("expected three panes");
    };
    wait_until(window, &mut cx, "every header names sleep", |grid, cx| {
        grid.panes().into_iter().all(|id| {
            grid.header(id, cx)
                .is_some_and(|header| header.name == "sleep")
        })
    });
    cx.run_until_parked();
    assert!(header_bounds(&mut cx, first).is_some());
    assert!(cx.debug_bounds("pane-hidden-by-zoom").is_none());
    let hidden =
        |cx: &mut VisualTestContext| grid.read_with(cx, |grid, cx| grid.hidden_by_zoom(cx));
    assert!(hidden(&mut cx).is_empty());

    press(&mut cx, first, "zoom");
    assert_eq!(grid.read_with(&cx, |grid, _| grid.zoomed()), Some(first));
    assert_eq!(
        hidden(&mut cx),
        vec!["sleep".to_owned(), "sleep".to_owned()]
    );
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert!(cx.debug_bounds("pane-hidden-by-zoom").is_some());

    press(&mut cx, first, "unzoom");
    assert_eq!(grid.read_with(&cx, |grid, _| grid.zoomed()), None);
    assert!(hidden(&mut cx).is_empty());
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert!(cx.debug_bounds("pane-hidden-by-zoom").is_none());
}
