//! Back and Forward through the panes the user was in, across tabs and
//! workspaces, from the keys and from the command palette.

#[path = "common/old_look.rs"]
mod old_look;
use old_look::old_look;

use benterm_layout::{PaneId, TabId, WorkspaceId};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, bind_keys, open_terminal_window};
use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, WindowHandle};

const BACK: &str = "cmd-alt-[";
const FORWARD: &str = "cmd-alt-]";

/// Opens a window whose panes all sleep, with the app's key bindings.
fn open(cx: &mut TestAppContext) -> (WindowHandle<BentermWindow>, VisualTestContext) {
    open_with(ConfigFeed::defaults(), cx)
}

/// The window of before, whose sidebar has the Workspaces part with the
/// rows and the field of a name.
fn open_old(cx: &mut TestAppContext) -> (WindowHandle<BentermWindow>, VisualTestContext) {
    open_with(
        ConfigFeed::new(benterm_config::parse(&old_look("")).unwrap()),
        cx,
    )
}

fn open_with(
    feed: ConfigFeed,
    cx: &mut TestAppContext,
) -> (WindowHandle<BentermWindow>, VisualTestContext) {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let pty = PtyConfig::command("/bin/sh", ["-c", "sleep 100"]);
    let window = cx.update(|cx| open_terminal_window(pty, feed, cx)).unwrap();
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    (window, vcx)
}

/// The workspace, the tab and the pane the user is in.
fn place(
    window: WindowHandle<BentermWindow>,
    cx: &mut VisualTestContext,
) -> (WorkspaceId, TabId, PaneId) {
    cx.run_until_parked();
    window
        .update(cx, |root, _, cx| {
            (
                root.selected_workspace(),
                root.tabs().read(cx).selected(),
                root.grid(cx).read(cx).focused(),
            )
        })
        .unwrap()
}

fn focused(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> PaneId {
    place(window, cx).2
}

/// Whether the keys go to the focused pane of the selected tab.
fn terminal_has_keyboard(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> bool {
    let handle = window
        .update(cx, |root, _, cx| {
            root.terminal(cx).read(cx).focus_handle().clone()
        })
        .unwrap();
    cx.update(|window, _| handle.is_focused(window))
}

fn press(keys: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

#[gpui::test]
fn back_goes_to_the_pane_before_and_forward_comes_again(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    let first = focused(window, &mut cx);
    press("cmd-d", &mut cx);
    let second = focused(window, &mut cx);
    assert_ne!(first, second);

    press(BACK, &mut cx);
    assert_eq!(focused(window, &mut cx), first);
    assert!(terminal_has_keyboard(window, &mut cx));

    press(FORWARD, &mut cx);
    assert_eq!(focused(window, &mut cx), second);
    assert!(terminal_has_keyboard(window, &mut cx));
}

#[gpui::test]
fn back_and_forward_cross_tabs_and_workspaces(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    let first = place(window, &mut cx);
    press("cmd-t", &mut cx);
    let in_new_tab = place(window, &mut cx);
    press("cmd-n", &mut cx);
    let in_new_workspace = place(window, &mut cx);
    assert_eq!(first.0, in_new_tab.0);
    assert_ne!(first.1, in_new_tab.1);
    assert_ne!(in_new_tab.0, in_new_workspace.0);

    press(BACK, &mut cx);
    assert_eq!(place(window, &mut cx), in_new_tab);
    press(BACK, &mut cx);
    assert_eq!(place(window, &mut cx), first);
    assert!(terminal_has_keyboard(window, &mut cx));

    press(FORWARD, &mut cx);
    assert_eq!(place(window, &mut cx), in_new_tab);
    press(FORWARD, &mut cx);
    assert_eq!(place(window, &mut cx), in_new_workspace);
    assert!(terminal_has_keyboard(window, &mut cx));
}

#[gpui::test]
fn a_closed_pane_is_passed_over(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    let first = focused(window, &mut cx);
    press("cmd-d", &mut cx);
    let closed = focused(window, &mut cx);
    press("cmd-t", &mut cx);
    let in_new_tab = focused(window, &mut cx);
    press("cmd-1", &mut cx);
    assert_eq!(focused(window, &mut cx), closed);
    press("cmd-w", &mut cx);
    assert_eq!(focused(window, &mut cx), first);

    press(BACK, &mut cx);
    assert_eq!(focused(window, &mut cx), in_new_tab);
    press(BACK, &mut cx);
    assert_eq!(focused(window, &mut cx), first);
    // Nothing is before the first pane: the closed one is not.
    press(BACK, &mut cx);
    assert_eq!(focused(window, &mut cx), first);
    assert!(terminal_has_keyboard(window, &mut cx));
}

#[gpui::test]
fn the_palette_lists_back_and_forward_with_their_keys_and_runs_them(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    let first = focused(window, &mut cx);
    press("cmd-d", &mut cx);

    press("cmd-k", &mut cx);
    let shown = window
        .update(&mut cx, |root, _, cx| {
            let palette = root.command_palette().expect("the palette is open");
            palette
                .read(cx)
                .shown(cx)
                .into_iter()
                .map(|command| (command.name, command.keys))
                .collect::<Vec<_>>()
        })
        .unwrap();
    for (name, keys) in [
        ("Pane History: Back", "⌥⌘["),
        ("Pane History: Forward", "⌥⌘]"),
    ] {
        assert!(
            shown.contains(&(name.to_owned(), keys.to_owned())),
            "{name} {keys} is not in {shown:?}"
        );
    }

    cx.simulate_input("Pane History: Back");
    press("enter", &mut cx);
    assert_eq!(focused(window, &mut cx), first);
    assert!(terminal_has_keyboard(window, &mut cx));
}

fn grid_zoomed(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> bool {
    window
        .update(cx, |root, _, cx| root.grid(cx).read(cx).zoomed().is_some())
        .unwrap()
}

/// Chooses `name` in the menu a right click on `selector` opens.
fn choose_in_menu(
    window: WindowHandle<BentermWindow>,
    selector: &'static str,
    name: &str,
    cx: &mut VisualTestContext,
) {
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        let _ = window.update(cx, |_, window, _| window.refresh());
        cx.run_until_parked();
    };
    draw(cx);
    let at = cx.debug_bounds(selector).expect("drawn").center();
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    draw(cx);
    let names: Vec<String> = window
        .update(cx, |root, _, cx| {
            let menu = root.context_menu().expect("the menu is open");
            menu.read(cx)
                .items()
                .iter()
                .map(|item| item.name.clone())
                .collect()
        })
        .unwrap();
    let index = names
        .iter()
        .position(|item| item == name)
        .unwrap_or_else(|| panic!("the menu has no {name}: {names:?}"));
    let selector: &'static str = format!("context-menu-item-{index}").leak();
    let at = cx.debug_bounds(selector).expect("drawn").center();
    cx.simulate_click(at, Modifiers::none());
    draw(cx);
}

#[gpui::test]
fn going_to_another_pane_after_back_drops_what_was_ahead(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    let first = focused(window, &mut cx);
    press("cmd-d", &mut cx);
    let second = focused(window, &mut cx);
    press("cmd-d", &mut cx);
    press(BACK, &mut cx);
    assert_eq!(focused(window, &mut cx), second);

    press("cmd-alt-left", &mut cx);
    assert_eq!(focused(window, &mut cx), first);
    press(FORWARD, &mut cx);
    assert_eq!(focused(window, &mut cx), first);
    press(BACK, &mut cx);
    assert_eq!(focused(window, &mut cx), second);
}

#[gpui::test]
fn closing_the_pane_back_went_to_drops_what_was_ahead(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    let first = focused(window, &mut cx);
    press("cmd-d", &mut cx);
    let closed = focused(window, &mut cx);
    press("cmd-d", &mut cx);
    let last = focused(window, &mut cx);
    press(BACK, &mut cx);
    assert_eq!(focused(window, &mut cx), closed);

    // The grid gives the focus to a neighbor of the closed pane.
    press("cmd-w", &mut cx);
    let after = focused(window, &mut cx);
    assert_ne!(after, closed);
    press(FORWARD, &mut cx);
    assert_eq!(focused(window, &mut cx), after);
    if after == last {
        press(BACK, &mut cx);
        assert_eq!(focused(window, &mut cx), first);
    }
}

#[gpui::test]
fn the_panes_of_a_closed_tab_are_passed_over(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    let first = focused(window, &mut cx);
    press("cmd-t cmd-d", &mut cx);
    press("cmd-t", &mut cx);
    let last = place(window, &mut cx);

    choose_in_menu(window, "tab-1", "Close", &mut cx);
    let tabs = window
        .update(&mut cx, |root, _, cx| root.tabs().read(cx).tabs().len())
        .unwrap();
    assert_eq!(tabs, 2);
    assert_eq!(place(window, &mut cx), last);

    press(BACK, &mut cx);
    assert_eq!(focused(window, &mut cx), first);
    press(FORWARD, &mut cx);
    assert_eq!(place(window, &mut cx), last);
}

#[gpui::test]
fn the_panes_of_a_closed_workspace_are_passed_over(cx: &mut TestAppContext) {
    let (window, mut cx) = open_old(cx);
    let first = place(window, &mut cx);
    press("cmd-n cmd-d", &mut cx);
    press("cmd-n", &mut cx);
    let last = place(window, &mut cx);

    choose_in_menu(window, "workspace-1", "Close", &mut cx);
    cx.simulate_prompt_answer("Close Workspace");
    cx.run_until_parked();
    let workspaces = window
        .update(&mut cx, |root, _, _| root.workspaces().len())
        .unwrap();
    assert_eq!(workspaces, 2);
    assert_eq!(place(window, &mut cx), last);

    press(BACK, &mut cx);
    assert_eq!(place(window, &mut cx), first);
    assert!(terminal_has_keyboard(window, &mut cx));
    press(FORWARD, &mut cx);
    assert_eq!(place(window, &mut cx), last);
}

#[gpui::test]
fn back_to_another_pane_of_a_zoomed_tab_ends_the_zoom(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    let first = focused(window, &mut cx);
    press("cmd-d", &mut cx);
    press("cmd-shift-enter", &mut cx);
    assert!(grid_zoomed(window, &mut cx));

    press(BACK, &mut cx);
    assert_eq!(focused(window, &mut cx), first);
    assert!(!grid_zoomed(window, &mut cx));
    assert!(terminal_has_keyboard(window, &mut cx));
}

#[gpui::test]
fn back_from_the_palette_closes_it_and_goes_back(cx: &mut TestAppContext) {
    let (window, mut cx) = open(cx);
    let first = focused(window, &mut cx);
    press("cmd-d", &mut cx);
    press("cmd-k", &mut cx);
    cx.simulate_input("Split");

    press(BACK, &mut cx);
    let palette_open = window
        .update(&mut cx, |root, _, _| root.command_palette().is_some())
        .unwrap();
    assert!(!palette_open);
    assert_eq!(focused(window, &mut cx), first);
    assert!(terminal_has_keyboard(window, &mut cx));
}

#[gpui::test]
fn back_from_a_workspace_name_being_typed_leaves_the_name_and_goes_back(cx: &mut TestAppContext) {
    let (window, mut cx) = open_old(cx);
    let first = focused(window, &mut cx);
    press("cmd-d", &mut cx);
    press("cmd-shift-r", &mut cx);
    cx.simulate_input("x");

    press(BACK, &mut cx);
    let (renaming, name) = window
        .update(&mut cx, |root, _, _| {
            let id = root.selected_workspace();
            (root.renaming(), root.workspace_name(id).unwrap())
        })
        .unwrap();
    assert_eq!(renaming, None);
    assert_eq!(name, "Workspace 1");
    assert_eq!(focused(window, &mut cx), first);
    assert!(terminal_has_keyboard(window, &mut cx));
}
