//! The rack on the left, with `[ui] workspace_rack = true`: a disc for
//! each workspace with its name under it, in place of the Workspaces
//! part of the sidebar. A disc turns only while a session of its
//! workspace is at work; one that waits or failed stands still and says
//! so. Only the open workspace and those with a session at work, waiting
//! or stopped on an error have a disc; the rest are in a bundle at the
//! bottom, which lists them. A press on a disc goes to its workspace.
//! The Bots and Sessions
//! parts come only when the sidebar is opened, and not at all when the
//! shelf of `crew_shelf` has them.
//!
//! The window is a real one, the programs are real, and the agents'
//! states come from made-up hook events over the real socket.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use benterm_agent::WaitReason;
use benterm_ipc::{Client, ClientError, Method, PaneId as ApiPaneId, ReportHook};
use benterm_layout::{PaneId, WorkspaceId};
use benterm_session::Session;
use benterm_terminal::PtyConfig;
use benterm_ui::session_rows::SessionState;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, StartedTerminal, ToggleSidebarCollapse, bind_keys, ipc};
use gpui::{
    Bounds, Modifiers, Pixels, TestAppContext, VisualTestContext, WindowHandle, point, px, size,
};

const TIMEOUT: Duration = Duration::from_secs(10);

/// Longer than GPUI's tooltip hover delay (500ms).
const TOOLTIP_WAIT: Duration = Duration::from_millis(700);

const RACK: &str = "[ui]\nworkspace_rack = true\ncrew_shelf = false\n";

/// The sidebar of before the rack and the shelf.
const OLD: &str = "[ui]\ncrew_shelf = false\nworkspace_rack = false\nwindow_edge = false\n";

/// What the panes run: a shell that reads lines.
const ANSWERS: &str = r#"stty -echo; echo ready; while read line; do echo "> $line"; done"#;

struct Benterm {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    socket: PathBuf,
    _dir: tempfile::TempDir,
}

/// Opens a window 900 high with the settings `config`, and the rack
/// opened.
fn open(cx: &mut TestAppContext, config: &str) -> Benterm {
    let mut benterm = open_from(cx, config, None);
    if benterm.root(|root, _| root.rack_shown()) {
        benterm.cx.dispatch_action(ToggleSidebarCollapse);
        benterm.draw();
    }
    benterm
}

/// Opens a window 900 high with the settings `config`, made from
/// `session` if one is given, as it starts.
fn open_from(cx: &mut TestAppContext, config: &str, session: Option<Session>) -> Benterm {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let socket = dir.path().join("benterm.sock");
    let session_path = dir.path().join("session.json");
    if let Some(saved) = session {
        fs::write(&session_path, saved.to_json().unwrap()).unwrap();
    }
    let session = session_path;
    let path = dir.path().join("claude");
    fs::write(&path, format!("#!/bin/sh\nexec /bin/sh -c '{ANSWERS}'\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    let pty = PtyConfig::command(path, Vec::<String>::new());
    let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
    let feed = ConfigFeed::new(benterm_config::parse(config).unwrap());
    let window = cx
        .update(|cx| {
            ipc::open_session_window(pty, start, Some(socket.clone()), Some(session), feed, cx)
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.simulate_resize(size(px(1200.), px(900.)));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    Benterm {
        window,
        cx,
        socket,
        _dir: dir,
    }
}

impl Benterm {
    fn root<T>(&mut self, read: impl FnOnce(&BentermWindow, &gpui::App) -> T) -> T {
        self.window.read_with(&self.cx, read).unwrap()
    }

    fn pass_time(&mut self) {
        self.cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
        self.cx.executor().advance_clock(Duration::from_millis(5));
        self.cx.run_until_parked();
    }

    fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.pass_time();
        }
    }

    fn call<M>(&mut self, request: M) -> Result<M::Output, ClientError>
    where
        M: Method + Send + 'static,
        M::Output: Send + 'static,
    {
        let (sender, answer) = mpsc::channel();
        let socket = self.socket.clone();
        std::thread::spawn(move || {
            let result = Client::connect(socket)
                .map_err(ClientError::Io)
                .and_then(|mut client| client.call(&request));
            let _ = sender.send(result);
        });
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.pass_time();
            if let Ok(result) = answer.recv_timeout(Duration::from_millis(5)) {
                return result;
            }
            assert!(Instant::now() < deadline, "no answer before the timeout");
        }
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        let _ = self
            .window
            .update(&mut self.cx, |_, window, _| window.refresh());
        self.cx.run_until_parked();
    }

    fn bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        self.draw();
        let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(selector)
    }

    fn drawn(&mut self, selector: &str) -> bool {
        self.bounds(selector).is_some()
    }

    fn click(&mut self, selector: &str) {
        let bounds = self
            .bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        self.cx.simulate_click(bounds.center(), Modifiers::none());
        self.cx.run_until_parked();
    }

    fn front(&mut self) -> PaneId {
        self.root(|root, cx| root.grid(cx).read(cx).focused())
    }

    fn selected(&mut self) -> WorkspaceId {
        self.root(|root, _| root.selected_workspace())
    }

    fn new_workspace(&mut self, name: &str) -> WorkspaceId {
        self.window
            .update(&mut self.cx, |root, window, cx| {
                root.new_workspace(window, cx);
                let id = root.selected_workspace();
                root.rename_workspace(id, name, cx).unwrap();
                id
            })
            .unwrap()
    }

    fn select(&mut self, id: WorkspaceId) {
        self.window
            .update(&mut self.cx, |root, window, cx| {
                root.select_workspace(id, window, cx)
            })
            .unwrap();
        self.draw();
    }

    fn hook(&mut self, pane: PaneId, event: &str) {
        let hook = ReportHook {
            pane: ApiPaneId::new(pane.get()),
            agent: "claude".into(),
            event: event.into(),
            tool_name: (event == "PermissionRequest").then(|| "Bash".into()),
            notification_type: None,
            session_id: Some("s1".into()),
            agent_id: None,
            tool_input: None,
            tool_response: None,
            ask: None,
        };
        self.call(hook).unwrap();
    }

    fn state(&mut self, pane: PaneId) -> Option<SessionState> {
        self.root(|root, cx| root.session_rows(cx))
            .into_iter()
            .find(|row| row.pane == pane)
            .map(|row| row.state)
    }

    /// Makes the agent of `pane` at work.
    fn work(&mut self, pane: PaneId) {
        self.hook(pane, "UserPromptSubmit");
        self.wait_until("the agent at work", |benterm| {
            benterm.state(pane) == Some(SessionState::Working)
        });
    }

    /// The agent of `pane` asks a permission.
    fn ask(&mut self, pane: PaneId) {
        self.hook(pane, "UserPromptSubmit");
        self.hook(pane, "PermissionRequest");
        self.wait_until("the permission", |benterm| {
            benterm.state(pane) == Some(SessionState::Waiting(WaitReason::Permission))
        });
    }

    fn terminal_is_focused(&mut self, pane: PaneId) -> bool {
        let handle = self.root(|root, cx| {
            root.grid(cx)
                .read(cx)
                .terminal(pane)
                .unwrap()
                .read(cx)
                .focus_handle()
                .clone()
        });
        self.cx.update(|window, _| handle.is_focused(window))
    }

    /// Makes workspaces named `w1` and up until there are `count`, and
    /// gives the front pane of each, the first one's first.
    fn workspaces(&mut self, count: usize) -> Vec<PaneId> {
        let mut fronts = vec![self.front()];
        for at in 1..count {
            self.new_workspace(&format!("w{at}"));
            fronts.push(self.front());
        }
        fronts
    }

    fn hover(&mut self, selector: &str) {
        let bounds = self
            .bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        self.cx
            .simulate_mouse_move(bounds.center(), None, Modifiers::none());
        self.cx.run_until_parked();
        self.cx.executor().advance_clock(TOOLTIP_WAIT);
        self.draw();
    }
}

fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    inner.left() >= outer.left()
        && inner.right() <= outer.right()
        && inner.top() >= outer.top()
        && inner.bottom() <= outer.bottom()
}

#[gpui::test]
fn with_no_settings_the_window_has_the_shelf_the_closed_rack_and_the_edge(cx: &mut TestAppContext) {
    let mut benterm = open_from(cx, "", None);
    let front = benterm.front();
    benterm.work(front);
    assert!(benterm.drawn("crew-shelf"));
    assert!(benterm.drawn("shelf-card-0"));
    assert!(benterm.drawn("workspace-rack-closed"));
    assert!(!benterm.drawn("rack-disc-0"));
    assert!(!benterm.drawn("workspace-list"));
    assert!(!benterm.drawn("section-heading-sessions"));
    // The edge has a color only while something waits or failed.
    assert!(!benterm.drawn("window-edge"));
    benterm.ask(front);
    assert!(benterm.drawn("window-edge:waiting"));
}

#[gpui::test]
fn with_the_three_off_the_window_has_the_sidebar_of_before(cx: &mut TestAppContext) {
    let mut benterm = open_from(cx, OLD, None);
    let front = benterm.front();
    benterm.ask(front);
    assert!(benterm.drawn("workspace-list"));
    assert!(benterm.drawn("section-heading-sessions"));
    assert!(benterm.drawn("section-heading-bots"));
    assert!(benterm.drawn("session-title-0"));
    assert!(!benterm.drawn("crew-shelf"));
    assert!(!benterm.drawn("workspace-rack"));
    assert!(!benterm.drawn("workspace-rack-closed"));
    assert!(!benterm.drawn("window-edge"));
}

#[gpui::test]
fn without_the_setting_the_sidebar_lists_the_workspaces(cx: &mut TestAppContext) {
    let mut benterm = open(cx, "[ui]\nworkspace_rack = false\ncrew_shelf = false\n");
    assert!(!benterm.drawn("workspace-rack"));
    assert!(!benterm.drawn("rack-disc-0"));
    assert!(benterm.drawn("workspace-list"));
    assert!(benterm.drawn("section-heading-sessions"));
}

#[gpui::test]
fn the_rack_has_a_disc_with_the_name_of_each_workspace_in_use(cx: &mut TestAppContext) {
    let mut benterm = open(cx, RACK);
    let fronts = benterm.workspaces(4);
    benterm.work(fronts[1]);
    benterm.work(fronts[2]);
    assert!(benterm.drawn("workspace-rack"));
    assert!(!benterm.drawn("workspace-list"));
    for at in 0..3 {
        assert!(benterm.drawn(&format!("rack-disc-{at}")), "disc {at}");
    }
    assert!(benterm.drawn("rack-name-0:w1"));
    assert!(benterm.drawn("rack-name-1:w2"));
    assert!(benterm.drawn("rack-name-2:w3"));
    assert!(benterm.drawn("rack-state-2:still"));
    assert!(!benterm.drawn("rack-disc-3"));
    // The selected one stands out.
    assert!(benterm.drawn("rack-disc-2-selected"));
}

#[gpui::test]
fn a_press_on_a_disc_goes_to_its_workspace(cx: &mut TestAppContext) {
    let mut benterm = open(cx, RACK);
    let first = benterm.selected();
    let front = benterm.front();
    let second = benterm.new_workspace("api");
    let other = benterm.front();
    benterm.work(front);
    benterm.work(other);
    assert_eq!(benterm.selected(), second);
    benterm.click("rack-disc-0");
    assert_eq!(benterm.selected(), first);
    benterm.click("rack-disc-1");
    assert_eq!(benterm.selected(), second);
}

#[gpui::test]
fn a_disc_turns_while_a_session_of_its_workspace_is_at_work(cx: &mut TestAppContext) {
    let mut benterm = open(cx, "[ui]\nworkspace_rack = true\nmotion = true\n");
    let first = benterm.selected();
    let front = benterm.front();
    benterm.new_workspace("api");
    assert!(!benterm.drawn("rack-turning-0"));

    benterm.work(front);
    assert!(benterm.drawn("rack-state-0:playing"));
    assert!(benterm.drawn("rack-turning-0"));
    // The other workspace has nobody at work.
    assert!(benterm.drawn("rack-state-1:still"));
    assert!(!benterm.drawn("rack-turning-1"));

    // It goes on turning without anything else being drawn.
    let before = benterm.root(|root, _| root.rack_angle());
    for _ in 0..20 {
        benterm.pass_time();
    }
    std::thread::sleep(Duration::from_millis(60));
    benterm
        .cx
        .executor()
        .advance_clock(Duration::from_millis(120));
    benterm.draw();
    assert_ne!(benterm.root(|root, _| root.rack_angle()), before);

    benterm.select(first);
    benterm.hook(front, "Stop");
    benterm.wait_until("the turn to end", |benterm| {
        benterm.state(front) != Some(SessionState::Working)
    });
    assert!(!benterm.drawn("rack-turning-0"));
}

#[gpui::test]
fn a_disc_that_waits_stands_still_and_says_so(cx: &mut TestAppContext) {
    let mut benterm = open(cx, RACK);
    let front = benterm.front();
    benterm.ask(front);
    assert!(benterm.drawn("rack-state-0:waiting"));
    assert!(benterm.drawn("rack-word-0:Waiting"));
    assert!(!benterm.drawn("rack-turning-0"));
}

#[gpui::test]
fn with_motion_off_a_disc_at_work_does_not_turn(cx: &mut TestAppContext) {
    let mut benterm = open(cx, "[ui]\nworkspace_rack = true\nmotion = false\n");
    let front = benterm.front();
    benterm.work(front);
    assert!(benterm.drawn("rack-state-0:playing"));
    assert!(!benterm.drawn("rack-turning-0"));
}

#[gpui::test]
fn ten_workspaces_fit_a_window_900_high_without_overlapping(cx: &mut TestAppContext) {
    let mut benterm = open(cx, RACK);
    let mut fronts = vec![benterm.front()];
    for at in 1..10 {
        benterm.new_workspace(&format!("a long workspace name {at}"));
        fronts.push(benterm.front());
    }
    for front in fronts {
        benterm.ask(front);
    }
    let window = Bounds::new(point(px(0.), px(0.)), size(px(1200.), px(900.)));
    let rack = benterm.bounds("workspace-rack").expect("the rack is drawn");
    assert!(inside(rack, window), "{rack:?}");
    let discs: Vec<Bounds<Pixels>> = (0..10)
        .map(|at| {
            benterm
                .bounds(&format!("rack-disc-{at}"))
                .unwrap_or_else(|| panic!("disc {at} is drawn"))
        })
        .collect();
    for (at, disc) in discs.iter().enumerate() {
        assert!(inside(*disc, rack), "disc {at} {disc:?} in {rack:?}");
    }
    for pair in discs.windows(2) {
        assert!(pair[0].bottom() <= pair[1].top(), "{pair:?}");
    }
}

#[gpui::test]
fn many_workspaces_in_use_make_the_rack_scroll(cx: &mut TestAppContext) {
    let mut benterm = open(cx, RACK);
    let fronts = benterm.workspaces(16);
    for front in fronts {
        benterm.ask(front);
    }
    let first = benterm.root(|root, _| root.workspaces()[0]);
    benterm.select(first);
    let rack = benterm.bounds("rack-scroll").expect("the rack is drawn");
    let last = benterm
        .bounds("rack-disc-15")
        .expect("the last disc is laid out");
    assert!(last.bottom() > rack.bottom(), "{last:?} {rack:?}");
}

#[gpui::test]
fn a_long_name_is_wrapped_and_shown_whole_on_hover(cx: &mut TestAppContext) {
    let mut benterm = open(cx, RACK);
    let name = "payments-reconciliation-service";
    benterm.new_workspace("api");
    let api = benterm.front();
    benterm.new_workspace(name);
    benterm.work(api);
    let short = benterm.bounds("rack-name-0:api").unwrap();
    let long = benterm.bounds(&format!("rack-name-1:{name}")).unwrap();
    assert!(long.size.height > short.size.height, "{long:?} {short:?}");
    benterm.hover("rack-disc-1");
    assert!(benterm.drawn(&format!("tooltip:{name}")));
}

#[gpui::test]
fn the_rack_alone_has_the_bots_and_sessions_only_when_opened(cx: &mut TestAppContext) {
    let mut benterm = open_from(cx, RACK, None);
    assert!(!benterm.drawn("section-heading-sessions"));
    assert!(!benterm.drawn("section-heading-bots"));
    benterm.cx.dispatch_action(ToggleSidebarCollapse);
    assert!(benterm.drawn("workspace-rack"));
    assert!(benterm.drawn("section-heading-sessions"));
    assert!(benterm.drawn("section-heading-bots"));
    // The workspaces are on the rack only.
    assert!(!benterm.drawn("workspace-list"));
    benterm.cx.dispatch_action(ToggleSidebarCollapse);
    assert!(!benterm.drawn("section-heading-sessions"));
    assert!(!benterm.drawn("rack-disc-0"));
}

#[gpui::test]
fn with_the_crew_shelf_too_the_sidebar_has_no_sessions_or_bots(cx: &mut TestAppContext) {
    let mut benterm = open(cx, "[ui]\nworkspace_rack = true\ncrew_shelf = true\n");
    let front = benterm.front();
    benterm.work(front);
    assert!(benterm.drawn("workspace-rack"));
    assert!(benterm.drawn("crew-shelf"));
    assert!(!benterm.drawn("section-heading-sessions"));
    assert!(!benterm.drawn("section-heading-bots"));
    assert!(!benterm.drawn("session-title-0"));
}

#[gpui::test]
fn the_crew_shelf_alone_keeps_the_sidebar_as_it_was(cx: &mut TestAppContext) {
    let mut benterm = open(cx, "[ui]\ncrew_shelf = true\nworkspace_rack = false\n");
    assert!(benterm.drawn("workspace-list"));
    assert!(benterm.drawn("section-heading-sessions"));
    assert!(benterm.drawn("section-heading-bots"));
}

#[gpui::test]
fn of_thirteen_workspaces_the_open_one_and_two_at_work_have_discs_and_the_rest_a_bundle(
    cx: &mut TestAppContext,
) {
    let mut benterm = open(cx, RACK);
    let fronts = benterm.workspaces(13);
    let first = benterm.root(|root, _| root.workspaces()[0]);
    benterm.select(first);
    benterm.work(fronts[3]);
    benterm.work(fronts[7]);
    for at in 0..3 {
        assert!(benterm.drawn(&format!("rack-disc-{at}")), "disc {at}");
    }
    assert!(!benterm.drawn("rack-disc-3"));
    assert!(benterm.drawn("rack-disc-0-selected"));
    assert!(benterm.drawn("rack-name-1:w3"));
    assert!(benterm.drawn("rack-name-2:w7"));
    assert!(benterm.drawn("rack-bundle-label:ほか 10"));
    // The bundle is the last thing on the rack.
    let bundle = benterm.bounds("rack-bundle").expect("the bundle is drawn");
    let last = benterm.bounds("rack-disc-2").unwrap();
    assert!(last.bottom() <= bundle.top(), "{last:?} {bundle:?}");
}

#[gpui::test]
fn a_workspace_in_the_bundle_that_waits_gets_its_disc(cx: &mut TestAppContext) {
    let mut benterm = open(cx, RACK);
    let fronts = benterm.workspaces(13);
    let first = benterm.root(|root, _| root.workspaces()[0]);
    benterm.select(first);
    benterm.work(fronts[3]);
    benterm.work(fronts[7]);
    assert!(benterm.drawn("rack-bundle-label:ほか 10"));
    let open = benterm.bounds("rack-disc-0").unwrap();

    benterm.ask(fronts[5]);
    assert!(benterm.drawn("rack-name-2:w5"));
    assert!(benterm.drawn("rack-state-2:waiting"));
    assert!(benterm.drawn("rack-disc-3"));
    assert!(benterm.drawn("rack-bundle-label:ほか 9"));
    // The disc of the open workspace stays where it was.
    assert_eq!(benterm.bounds("rack-disc-0").unwrap(), open);
    assert!(benterm.drawn("rack-disc-0-selected"));
}

#[gpui::test]
fn with_every_workspace_in_use_there_is_no_bundle(cx: &mut TestAppContext) {
    let mut benterm = open(cx, RACK);
    let fronts = benterm.workspaces(3);
    benterm.work(fronts[0]);
    benterm.ask(fronts[1]);
    assert!(benterm.drawn("rack-disc-2"));
    assert!(!benterm.drawn("rack-bundle"));
}

#[gpui::test]
fn the_bundle_lists_the_rest_and_a_row_goes_to_its_workspace(cx: &mut TestAppContext) {
    let mut benterm = open(cx, RACK);
    benterm.workspaces(3);
    let second = benterm.root(|root, _| root.workspaces()[1]);
    assert!(benterm.drawn("rack-bundle-label:ほか 2"));
    assert!(!benterm.drawn("rack-list"));
    benterm.click("rack-bundle");
    assert!(benterm.drawn("rack-list"));
    assert!(benterm.drawn("rack-list-row-1:w1"));
    assert!(!benterm.drawn("rack-list-row-2"));
    benterm.click("rack-list-row-1");
    assert_eq!(benterm.selected(), second);
    assert!(!benterm.drawn("rack-list"));
}

#[gpui::test]
fn escape_closes_the_list_and_gives_the_keyboard_back_to_the_pane(cx: &mut TestAppContext) {
    let mut benterm = open(cx, RACK);
    let fronts = benterm.workspaces(3);
    let selected = benterm.selected();
    assert!(benterm.terminal_is_focused(fronts[2]));
    benterm.click("rack-bundle");
    assert!(benterm.drawn("rack-list"));
    assert!(!benterm.terminal_is_focused(fronts[2]));
    benterm.cx.simulate_keystrokes("escape");
    benterm.draw();
    assert!(!benterm.drawn("rack-list"));
    assert_eq!(benterm.selected(), selected);
    assert!(benterm.terminal_is_focused(fronts[2]));
}

#[gpui::test]
fn a_workspace_in_the_bundle_is_still_gone_to_with_the_keys(cx: &mut TestAppContext) {
    let mut benterm = open(cx, RACK);
    benterm.workspaces(3);
    let first = benterm.root(|root, _| root.workspaces()[0]);
    assert!(benterm.drawn("rack-bundle-label:ほか 2"));
    // From the last workspace, the next one is the first, in the bundle.
    benterm.cx.simulate_keystrokes("ctrl-cmd-]");
    benterm.draw();
    assert_eq!(benterm.selected(), first);
    assert!(benterm.drawn("rack-disc-0-selected"));
    assert!(!benterm.drawn("rack-disc-1"));
    assert!(benterm.drawn("rack-bundle-label:ほか 2"));
}

#[gpui::test]
fn the_rack_starts_closed_and_its_key_and_button_open_it(cx: &mut TestAppContext) {
    let mut benterm = open_from(cx, RACK, None);
    assert!(benterm.drawn("workspace-rack-closed"));
    assert!(!benterm.drawn("rack-disc-0"));
    // The terminal has the room.
    let closed = benterm.bounds("sidebar").unwrap();
    assert!(closed.size.width < px(40.), "{closed:?}");

    benterm.click("rack-expand");
    assert!(benterm.drawn("rack-disc-0"));
    assert!(!benterm.drawn("workspace-rack-closed"));
    benterm.click("rack-expand");
    assert!(!benterm.drawn("rack-disc-0"));
    benterm.cx.dispatch_action(ToggleSidebarCollapse);
    assert!(benterm.drawn("rack-disc-0"));
}

#[gpui::test]
fn with_the_crew_shelf_the_rack_starts_closed_too(cx: &mut TestAppContext) {
    let mut benterm = open_from(cx, "[ui]\nworkspace_rack = true\ncrew_shelf = true\n", None);
    assert!(benterm.drawn("workspace-rack-closed"));
    assert!(!benterm.drawn("rack-disc-0"));
    benterm.cx.dispatch_action(ToggleSidebarCollapse);
    assert!(benterm.drawn("rack-disc-0"));
    assert!(!benterm.drawn("section-heading-sessions"));
}

#[gpui::test]
fn the_rack_is_made_again_open_or_closed_as_it_was(cx: &mut TestAppContext) {
    let mut benterm = open_from(cx, RACK, None);
    assert!(!benterm.root(|root, cx| root.session(cx).rack_open));
    benterm.cx.dispatch_action(ToggleSidebarCollapse);
    let saved = benterm.root(|root, cx| root.session(cx));
    assert!(saved.rack_open);

    let mut again = open_from(cx, RACK, Some(saved));
    assert!(again.drawn("rack-disc-0"));
    assert!(!again.drawn("workspace-rack-closed"));
}
