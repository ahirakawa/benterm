//! The icons of the sidebar's rows when the settings ask for them: a
//! session has a flat mark whose shape is the kind of its agent, in a
//! square with round corners, and a bot has its picture on a round disc.
//! The mark of a session is the same after a restart. Without the
//! setting the rows are as they were.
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
use benterm_layout::PaneId;
use benterm_task::{BotStore, BotValues, bots_path_beside};
use benterm_terminal::PtyConfig;
use benterm_ui::session_rows::{SessionRow, SessionState};
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, StartedTerminal, bind_keys, ipc};
use gpui::{Bounds, Pixels, TestAppContext, VisualTestContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(10);

/// What every pane and agent runs: a shell that reads lines.
const ANSWERS: &str = r#"stty -echo; echo ready; while read line; do echo "> $line"; done"#;

/// The settings that ask for the icons.
const ICONS: &str = "[ui]\nsession_icons = true\n";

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

    fn session(&self) -> PathBuf {
        self.dir.path().join("session.json")
    }

    fn make_bot(&self, name: &str) {
        BotStore::open(Some(&bots_path_beside(&self.session())))
            .create(BotValues {
                name: name.into(),
                ..BotValues::default()
            })
            .unwrap();
    }

    /// Opens the window with the settings `config`, from the session
    /// file if there is one.
    fn open(&self, cx: &mut TestAppContext, config: &str) -> Benterm {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let socket = self.dir.path().join("benterm.sock");
        let _ = fs::remove_file(&socket);
        let session = self.session();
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

    fn rows(&mut self) -> Vec<SessionRow> {
        self.root(|root, cx| root.session_rows(cx))
    }

    fn front(&mut self) -> PaneId {
        self.root(|root, cx| root.grid(cx).read(cx).focused())
    }

    /// Starts an agent behind the window, and waits for its row.
    fn spawn(&mut self, name: &str) {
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

    /// Makes the agent in the front pane `agent` at work.
    fn work_in_front(&mut self, agent: &str) {
        let front = self.front();
        self.hook(front, agent, "UserPromptSubmit");
        self.wait_until("the state of the row", |benterm| {
            benterm
                .rows()
                .iter()
                .any(|row| row.pane == front && row.state == SessionState::Working)
        });
    }
}

#[gpui::test]
fn a_session_row_shows_the_mark_of_its_session_in_place_of_the_kind(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut benterm = place.open(cx, ICONS);
    benterm.work_in_front("claude");

    let mark = benterm
        .bounds("session-mark-0:circle-1-dot")
        .expect("the first session has the first mark, a circle for Claude Code");
    assert!(!benterm.drawn("session-icon-0"));
    // A square with round corners around it, which tells it from a bot.
    assert!(benterm.drawn("session-mark-frame-0"));
    let title = benterm.bounds("session-title-0").unwrap();
    assert!(mark.right() <= title.left());
    assert!(mark.size.width >= gpui::px(16.));
}

#[gpui::test]
fn the_kind_of_the_agent_picks_the_shape_of_the_mark(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut benterm = place.open(cx, ICONS);
    benterm.work_in_front("codex");
    assert!(benterm.drawn("session-mark-0:rounded-square-1-dot"));
}

#[gpui::test]
fn without_the_setting_a_row_shows_the_kind_as_before(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut benterm = place.open(cx, "");
    benterm.work_in_front("claude");
    assert!(benterm.drawn("session-icon-0"));
    assert!(!benterm.drawn("session-mark-0:circle-1-dot"));
    assert!(!benterm.drawn("session-mark-frame-0"));
}

#[gpui::test]
fn a_session_has_the_same_mark_after_a_restart(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut benterm = place.open(cx, ICONS);
    // An agent behind the window takes the first mark, so that the agent
    // in the pane has the second.
    benterm.spawn("first");
    benterm.draw();
    benterm.work_in_front("claude");
    assert!(benterm.drawn("session-mark-0:circle-2-ring"));
    benterm.cx.cx.quit();
    drop(benterm);

    let mut benterm = place.open(cx, ICONS);
    benterm.work_in_front("claude");
    assert!(
        benterm.drawn("session-mark-0:circle-2-ring"),
        "the mark the session file kept, not the first one"
    );
}

#[gpui::test]
fn a_bot_row_has_its_picture_on_a_round_disc(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make_bot("keeper");
    let mut benterm = place.open(cx, ICONS);
    let frame = benterm
        .bounds("bot-frame-0")
        .expect("the disc is drawn behind the picture");
    let picture = benterm
        .bounds("bot-character-0-inari-kitsune")
        .expect("the picture is drawn");
    assert!(frame.left() <= picture.left() && frame.right() >= picture.right());
    assert!(frame.top() <= picture.top() && frame.bottom() >= picture.bottom());
    assert_eq!(frame.size.width, frame.size.height);
}

#[gpui::test]
fn without_the_setting_a_bot_row_has_no_disc(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make_bot("keeper");
    let mut benterm = place.open(cx, "");
    assert!(benterm.drawn("bot-character-0-inari-kitsune"));
    assert!(!benterm.drawn("bot-frame-0"));
}
