//! The edge of the window, with `[ui] window_edge = true`: a thin line
//! around the whole window in the color of `Waiting` while a session or
//! a bot of any workspace waits for the user, and in the color of `Error`
//! while one stopped on an error, which comes first. With nothing of the
//! two, the edge has no color. It never moves.
//!
//! The window is a real one, the programs are real, and the agents'
//! states come from made-up hook events over the real socket.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use benterm_ipc::{Client, ClientError, Method, PaneId as ApiPaneId, ReportHook};
use benterm_layout::PaneId;
use benterm_layout::window_edge::WIDTH;
use benterm_terminal::PtyConfig;
use benterm_ui::session_rows::SessionState;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, StartedTerminal, bind_keys, ipc};
use gpui::{
    Bounds, Pixels, Size, TestAppContext, VisualTestContext, WindowHandle, point, px, size,
};

const TIMEOUT: Duration = Duration::from_secs(10);

const EDGE: &str = "[ui]\nwindow_edge = true\n";

/// What the panes run: a shell that reads lines.
const ANSWERS: &str = r#"stty -echo; echo ready; while read line; do echo "> $line"; done"#;

struct Benterm {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    socket: PathBuf,
    _dir: tempfile::TempDir,
}

/// Opens a window 1200 by 900 with the settings `config`.
fn open(cx: &mut TestAppContext, config: &str) -> Benterm {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let socket = dir.path().join("benterm.sock");
    let session = dir.path().join("session.json");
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

    fn bounds(&mut self, selector: &'static str) -> Option<Bounds<Pixels>> {
        self.draw();
        self.cx.debug_bounds(selector)
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.bounds(selector).is_some()
    }

    fn front(&mut self) -> PaneId {
        self.root(|root, cx| root.grid(cx).read(cx).focused())
    }

    fn new_workspace(&mut self) -> PaneId {
        self.window
            .update(&mut self.cx, |root, window, cx| {
                root.new_workspace(window, cx)
            })
            .unwrap();
        self.draw();
        self.front()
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

    fn work(&mut self, pane: PaneId) {
        self.hook(pane, "UserPromptSubmit");
        self.wait_until("the agent at work", |benterm| {
            benterm.state(pane) == Some(SessionState::Working)
        });
    }

    fn ask(&mut self, pane: PaneId) {
        self.hook(pane, "UserPromptSubmit");
        self.hook(pane, "PermissionRequest");
        self.wait_until("the permission", |benterm| {
            matches!(benterm.state(pane), Some(SessionState::Waiting(_)))
        });
    }

    fn fail(&mut self, pane: PaneId) {
        self.hook(pane, "UserPromptSubmit");
        self.hook(pane, "StopFailure");
        self.wait_until("the error", |benterm| {
            benterm.state(pane) == Some(SessionState::Error)
        });
    }

    /// The bounds of the edge, which must be drawn in the color of
    /// `state`, and with no other.
    fn edge(&mut self, state: &str) -> Bounds<Pixels> {
        let (drawn, other) = match state {
            "waiting" => ("window-edge:waiting", "window-edge:error"),
            _ => ("window-edge:error", "window-edge:waiting"),
        };
        assert!(!self.drawn(other), "{other} is drawn");
        self.bounds(drawn)
            .unwrap_or_else(|| panic!("{drawn} is drawn"))
    }
}

/// Whether `bounds` are those of the whole window of `size`.
fn whole(bounds: Bounds<Pixels>, size: Size<Pixels>) -> bool {
    bounds.origin == point(px(0.), px(0.)) && bounds.size == size
}

#[gpui::test]
fn without_the_setting_the_window_has_no_edge(cx: &mut TestAppContext) {
    let mut benterm = open(cx, "[ui]\nwindow_edge = false\n");
    let front = benterm.front();
    benterm.fail(front);
    assert!(!benterm.drawn("window-edge"));
    assert!(!benterm.drawn("window-edge:error"));
}

#[gpui::test]
fn the_edge_has_no_color_while_nothing_waits_or_failed(cx: &mut TestAppContext) {
    let mut benterm = open(cx, EDGE);
    assert!(!benterm.drawn("window-edge"));
    let front = benterm.front();
    benterm.work(front);
    assert!(!benterm.drawn("window-edge"));
}

#[gpui::test]
fn the_edge_tells_of_a_wait_in_another_workspace(cx: &mut TestAppContext) {
    let mut benterm = open(cx, EDGE);
    let first = benterm.front();
    benterm.new_workspace();
    benterm.ask(first);
    let bounds = benterm.edge("waiting");
    assert!(whole(bounds, size(px(1200.), px(900.))), "{bounds:?}");
}

#[gpui::test]
fn an_error_comes_before_a_wait(cx: &mut TestAppContext) {
    let mut benterm = open(cx, EDGE);
    let first = benterm.front();
    let second = benterm.new_workspace();
    benterm.ask(first);
    benterm.edge("waiting");
    benterm.fail(second);
    benterm.edge("error");
    // When the error is over, the wait is told again.
    benterm.work(second);
    benterm.edge("waiting");
}

#[gpui::test]
fn the_edge_goes_round_the_whole_window_at_every_size(cx: &mut TestAppContext) {
    let mut benterm = open(cx, EDGE);
    let front = benterm.front();
    benterm.fail(front);
    // A whole screen, half of one beside another window, and a small one.
    for (width, height) in [(1512., 945.), (756., 945.), (1512., 472.), (420., 300.)] {
        let size = size(px(width), px(height));
        benterm.cx.simulate_resize(size);
        let bounds = benterm.edge("error");
        assert!(whole(bounds, size), "{width}x{height}: {bounds:?}");
    }
}

#[gpui::test]
fn the_edge_leaves_the_text_of_the_terminal_and_its_size_as_they_are(cx: &mut TestAppContext) {
    // The edge is thinner than the room around the text of a terminal.
    assert!(WIDTH < benterm_config::Config::default().terminal.padding);
    let mut benterm = open(cx, EDGE);
    let front = benterm.front();
    let grid = |benterm: &mut Benterm| {
        let rows = benterm.root(|root, cx| root.terminal(cx).read(cx).rows_on_view());
        let columns = rows.first().map_or(0, |row| row.chars().count());
        (rows.len(), columns)
    };
    let before = grid(&mut benterm);
    benterm.fail(front);
    benterm.edge("error");
    assert_eq!(grid(&mut benterm), before);
}
