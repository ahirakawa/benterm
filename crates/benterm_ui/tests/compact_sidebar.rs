//! A sidebar that keeps more in its height: workspace rows of one line,
//! session rows of one line when the settings ask for them, and sections
//! that fold to their headings, which still count the agents that wait,
//! failed or stalled. What was folded comes back after a restart.
//!
//! The window is a real one, the programs are real, and the agents'
//! states come from made-up hook events over the real socket.

#[path = "common/old_look.rs"]
mod old_look;
use old_look::old_look;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use benterm_ipc::{Client, ClientError, Method, PaneId as ApiPaneId, ReportHook, SpawnAgent};
use benterm_layout::{PaneId, SidebarSection};
use benterm_terminal::PtyConfig;
use benterm_ui::session_rows::{SessionOrder, SessionRow, SessionState};
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, FocusSidebar, NewWorkspace, StartedTerminal, bind_keys, ipc};
use gpui::{Action, Bounds, Modifiers, Pixels, TestAppContext, VisualTestContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(10);

/// What every pane and agent runs: a shell that reads lines.
const ANSWERS: &str = r#"stty -echo; echo ready; while read line; do echo "> $line"; done"#;

/// The settings that ask for session rows of one line.
const COMPACT: &str = "[ui]\ncompact_session_rows = true\n";

/// A directory of its own for the socket and the session file, which a
/// window opened again finds.
struct Place {
    dir: tempfile::TempDir,
}

struct Benterm {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    socket: PathBuf,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        Self { dir }
    }

    /// Opens the window with the settings `config`, from the session
    /// file if there is one.
    fn open(&self, cx: &mut TestAppContext, config: &str) -> Benterm {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let socket = self.dir.path().join("benterm.sock");
        let _ = fs::remove_file(&socket);
        let session = self.dir.path().join("session.json");
        let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
        let pty = PtyConfig::command("/bin/sh", ["-c", ANSWERS]);
        let feed = ConfigFeed::new(benterm_config::parse(&old_look(config)).unwrap());
        let window = cx
            .update(|cx| {
                ipc::open_session_window(pty, start, Some(socket.clone()), Some(session), feed, cx)
            })
            .unwrap();
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        Benterm { window, cx, socket }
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
        self.pass_time();
    }

    fn dispatch(&mut self, action: impl Action) {
        self.window
            .update(&mut self.cx, |_, window, cx| {
                window.dispatch_action(action.boxed_clone(), cx)
            })
            .unwrap();
        self.pass_time();
    }

    fn folded(&mut self, section: SidebarSection) -> bool {
        self.root(|root, _| root.section_folded(section))
    }

    fn rows(&mut self) -> Vec<SessionRow> {
        self.root(|root, cx| root.session_rows(cx))
    }

    fn front(&mut self) -> PaneId {
        self.root(|root, cx| root.grid(cx).read(cx).focused())
    }

    /// Starts an agent behind the window, and returns its terminal once
    /// it has a row.
    fn spawn(&mut self, name: &str) -> PaneId {
        let parent = self.front();
        let request = SpawnAgent {
            name: name.into(),
            command: vec!["/bin/sh".into(), "-c".into(), ANSWERS.into()],
            parent: Some(ApiPaneId::new(parent.get())),
            ..SpawnAgent::default()
        };
        let number = self.call(request).expect("the agent starts").pane.get();
        self.wait_until("the row", |benterm| {
            benterm.rows().iter().any(|row| row.pane.get() == number)
        });
        self.rows()
            .into_iter()
            .find(|row| row.pane.get() == number)
            .unwrap()
            .pane
    }

    fn hook(&mut self, pane: PaneId, agent: &str, event: &str) {
        let hook = ReportHook {
            pane: ApiPaneId::new(pane.get()),
            agent: agent.into(),
            event: event.into(),
            tool_name: None,
            notification_type: None,
            session_id: Some("s1".into()),
            agent_id: None,
            tool_input: None,
            tool_response: None,
            ask: None,
        };
        self.call(hook).unwrap();
    }

    fn wait_for_state(&mut self, pane: PaneId, state: SessionState) {
        self.wait_until("the state of the row", |benterm| {
            benterm
                .rows()
                .iter()
                .any(|row| row.pane == pane && row.state == state)
        });
    }

    /// How many rows named `prefix` and a number from 0 are drawn whole
    /// inside what `list` was drawn in.
    fn rows_in_view(&mut self, list: &str, prefix: &str, count: usize) -> usize {
        let list = self.bounds(list).expect("the list is drawn");
        (0..count)
            .filter_map(|at| self.bounds(&format!("{prefix}{at}")))
            .filter(|row| row.top() >= list.top() && row.bottom() <= list.bottom())
            .count()
    }
}

/// A workspace's row is one line, so twelve fit in the height a window
/// gives the list; two lines a row, ten did.
#[gpui::test]
fn the_rows_of_the_workspaces_are_one_line_and_more_of_them_fit(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut benterm = place.open(cx, "");
    for _ in 1..12 {
        benterm.dispatch(NewWorkspace);
    }

    let row = benterm.bounds("workspace-3").expect("the row is drawn");
    let icon = benterm
        .bounds("workspace-icon-3")
        .expect("the icon is drawn");
    let tabs = benterm
        .bounds("workspace-tabs-3")
        .expect("the tabs are counted");
    assert!(
        row.size.height <= icon.size.height + gpui::px(16.),
        "a row of one line: {row:?} with an icon of {icon:?}"
    );
    assert!(
        tabs.top() >= icon.top() - gpui::px(4.) && tabs.bottom() <= icon.bottom() + gpui::px(4.)
    );
    assert!(
        tabs.left() > icon.right(),
        "the tabs are counted after the name"
    );
    // The row stays as easy to press: the whole of its width.
    let list = benterm.bounds("workspace-list").unwrap();
    assert!(row.size.width >= list.size.width - gpui::px(12.));
    assert!(row.size.height >= gpui::px(24.));

    assert_eq!(benterm.rows_in_view("workspace-list", "workspace-", 12), 12);
}

fn session_rows_in_view(cx: &mut TestAppContext, config: &str) -> usize {
    let place = Place::new();
    let mut benterm = place.open(cx, config);
    for at in 0..8 {
        benterm.spawn(&format!("w{at}"));
    }
    let shown = benterm.rows_in_view("session-list", "session-", 8);
    benterm.cx.cx.quit();
    shown
}

#[gpui::test]
fn compact_session_rows_fit_more_agents_in_the_same_height(cx: &mut TestAppContext) {
    let full = session_rows_in_view(cx, "");
    let compact = session_rows_in_view(cx, COMPACT);
    assert!(full < 8, "the full rows do not all fit: {full}");
    assert!(compact > full, "compact {compact}, full {full}");
}

#[gpui::test]
fn a_compact_row_says_the_state_the_name_and_the_workspace(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut benterm = place.open(cx, COMPACT);
    let front = benterm.front();
    benterm.hook(front, "claude", "UserPromptSubmit");
    benterm.wait_for_state(front, SessionState::Working);

    assert!(benterm.drawn("session-state-0:Working"));
    let title = benterm
        .bounds("session-title-0")
        .expect("the name is drawn");
    let place = benterm
        .bounds("session-place-0")
        .expect("the workspace is drawn");
    let row = benterm.bounds("session-0").unwrap();
    assert!(place.left() > title.left());
    assert!(
        row.size.height <= title.size.height + gpui::px(16.),
        "{row:?}"
    );
    assert!(row.size.height >= gpui::px(24.));
    // The words of the state are the second line of a full row.
    assert!(!benterm.drawn("session-says-0"));
}

/// A waiting agent is not missed in a compact list: its mark has the
/// color of waiting, and the order by attention puts it first.
#[gpui::test]
fn a_waiting_agent_comes_first_in_a_compact_list_ordered_by_attention(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut benterm = place.open(cx, COMPACT);
    let a = benterm.spawn("a");
    let b = benterm.spawn("b");
    benterm
        .window
        .update(&mut benterm.cx, |root, _, cx| {
            root.set_session_order(SessionOrder::Attention, cx)
        })
        .unwrap();
    benterm.hook(b, "codex", "PermissionRequest");
    benterm.wait_until("the waiting agent first", |benterm| {
        benterm.rows().first().map(|row| row.pane) == Some(b)
    });
    assert!(benterm.rows().iter().any(|row| row.pane == a));
    assert!(benterm.drawn("session-state-0:Waiting"));
}

#[gpui::test]
fn a_press_on_a_heading_folds_its_section_and_another_opens_it(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut benterm = place.open(cx, "");
    benterm.spawn("w");
    assert!(benterm.drawn("workspace-0"));
    assert!(benterm.drawn("session-0"));

    benterm.click("section-heading-workspaces");
    assert!(benterm.folded(SidebarSection::Workspaces));
    assert!(!benterm.drawn("workspace-0"));
    assert!(benterm.drawn("section-count-workspaces:1"));

    benterm.click("section-heading-sessions");
    assert!(benterm.folded(SidebarSection::Sessions));
    assert!(!benterm.drawn("session-0"));
    assert!(benterm.drawn("section-count-sessions:1"));

    benterm.click("section-heading-workspaces");
    assert!(!benterm.folded(SidebarSection::Workspaces));
    assert!(benterm.drawn("workspace-0"));
    assert!(!benterm.drawn("section-count-workspaces:1"));
}

#[gpui::test]
fn a_folded_section_is_still_folded_after_a_restart(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut benterm = place.open(cx, "");
    benterm.click("section-heading-workspaces");
    benterm.click("section-heading-bots");
    assert!(benterm.folded(SidebarSection::Workspaces));
    benterm.cx.cx.quit();
    drop(benterm);

    let mut benterm = place.open(cx, "");
    assert!(benterm.folded(SidebarSection::Workspaces));
    assert!(benterm.folded(SidebarSection::Bots));
    assert!(!benterm.folded(SidebarSection::Sessions));
    assert!(!benterm.drawn("workspace-0"));

    benterm.click("section-heading-workspaces");
    assert!(benterm.drawn("workspace-0"));
    benterm.cx.cx.quit();
    drop(benterm);

    let mut benterm = place.open(cx, "");
    assert!(!benterm.folded(SidebarSection::Workspaces));
    assert!(benterm.folded(SidebarSection::Bots));
}

#[gpui::test]
fn a_folded_heading_counts_the_agents_that_wait_failed_or_stalled(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut benterm = place.open(cx, "");
    let front = benterm.front();
    let waiting = benterm.spawn("waiting");
    let failed = benterm.spawn("failed");
    benterm.hook(front, "codex", "PermissionRequest");
    benterm.hook(waiting, "codex", "PermissionRequest");
    benterm.hook(failed, "claude", "StopFailure");
    benterm.wait_for_state(failed, SessionState::Error);
    benterm.wait_until("two agents that wait", |benterm| {
        benterm
            .rows()
            .iter()
            .filter(|row| matches!(row.state, SessionState::Waiting(_)))
            .count()
            == 2
    });

    // Open, the rows say it.
    assert!(!benterm.drawn("section-waiting-sessions:2"));

    benterm.click("section-heading-sessions");
    assert!(benterm.drawn("section-count-sessions:3"));
    assert!(benterm.drawn("section-waiting-sessions:2"));
    assert!(benterm.drawn("section-error-sessions:1"));
    assert!(!benterm.drawn("section-stalled-sessions:1"));

    // The workspaces count the agents in their panes.
    benterm.click("section-heading-workspaces");
    assert!(benterm.drawn("section-count-workspaces:1"));
    assert!(benterm.drawn("section-waiting-workspaces:1"));
    assert!(!benterm.drawn("section-error-workspaces:1"));

    // An agent that starts to wait while folded is counted at once.
    benterm.hook(failed, "codex", "PermissionRequest");
    benterm.wait_for_state(
        failed,
        SessionState::Waiting(benterm_agent::WaitReason::Permission),
    );
    assert!(benterm.drawn("section-waiting-sessions:3"));
    assert!(!benterm.drawn("section-error-sessions:1"));
}

#[gpui::test]
fn the_keys_fold_a_section_from_its_rows_and_open_it_from_its_heading(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut benterm = place.open(cx, "");
    benterm.dispatch(FocusSidebar);

    // A workspace in no group of a repository has its section to fold.
    benterm.cx.simulate_keystrokes("left");
    benterm.pass_time();
    assert!(benterm.folded(SidebarSection::Workspaces));
    assert!(benterm.drawn("section-heading-workspaces-at"));

    benterm.cx.simulate_keystrokes("right");
    benterm.pass_time();
    assert!(!benterm.folded(SidebarSection::Workspaces));

    benterm.cx.simulate_keystrokes("left");
    benterm.pass_time();
    assert!(benterm.folded(SidebarSection::Workspaces));
    benterm.cx.simulate_keystrokes("enter");
    benterm.pass_time();
    assert!(!benterm.folded(SidebarSection::Workspaces));
    assert!(benterm.drawn("workspace-0"));
}

#[gpui::test]
fn the_cursor_goes_past_a_folded_section_through_its_heading(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut benterm = place.open(cx, "");
    let w = benterm.spawn("w");
    benterm.click("section-heading-sessions");
    benterm.dispatch(FocusSidebar);

    // From the workspace down to the heading of the folded sessions,
    // and no further.
    benterm.cx.simulate_keystrokes("down");
    benterm.pass_time();
    assert!(benterm.drawn("section-heading-sessions-at"));
    benterm.cx.simulate_keystrokes("down");
    benterm.pass_time();
    assert!(benterm.drawn("section-heading-sessions-at"));

    benterm.cx.simulate_keystrokes("right");
    benterm.pass_time();
    assert!(!benterm.folded(SidebarSection::Sessions));
    assert_eq!(
        benterm.root(|root, _| root.session_at_sidebar_cursor()),
        Some(w)
    );
}

/// The keys that go to a row in a folded section open the section, and
/// the sidebar given the keyboard starts at a folded heading.
#[gpui::test]
fn the_keys_that_go_to_a_row_of_a_folded_section_open_it(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut benterm = place.open(cx, "");
    let waiting = benterm.spawn("w");
    benterm.hook(waiting, "codex", "PermissionRequest");
    benterm.wait_for_state(
        waiting,
        SessionState::Waiting(benterm_agent::WaitReason::Permission),
    );
    benterm.click("section-heading-workspaces");
    benterm.click("section-heading-sessions");

    benterm.dispatch(FocusSidebar);
    assert!(benterm.drawn("section-heading-workspaces-at"));
    benterm.cx.simulate_keystrokes("escape");
    benterm.pass_time();

    benterm.dispatch(benterm_ui::FocusReply);
    assert!(!benterm.folded(SidebarSection::Sessions));
    assert!(benterm.drawn("session-0"));
    assert!(benterm.folded(SidebarSection::Workspaces));
}
