//! The reports of the workers the app starts: the app takes them itself,
//! with no parent's pane to take them, and keeps them in its records
//! beside the session file, also when a worker ends without one. A
//! worker cannot report as another.
//!
//! The window is a real one, with a session file in a temporary
//! directory, and the requests come in over a real socket.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use benterm_ipc::{
    Client, ClientError, ErrorCode, ListAgents, Method, PaneId as ApiPaneId, ReportStatus,
    ReportToParent, SpawnAgent,
};
use benterm_task::{Worker, WorkerReports, worker_reports_path_beside};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, StartedTerminal, bind_keys, ipc};
use gpui::{TestAppContext, VisualTestContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(10);

struct App {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    socket: PathBuf,
    session: PathBuf,
    /// The first pane of the window.
    pane: u64,
    dir: tempfile::TempDir,
}

fn open(cx: &mut TestAppContext) -> App {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let dir = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let socket = dir.path().join("benterm.sock");
    let session = dir.path().join("state/session.json");
    let pty = PtyConfig::command("/bin/sh", ["-c", "echo ready; exec sleep 100"]);
    let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
    let window = cx
        .update(|cx| {
            ipc::open_session_window(
                pty,
                start,
                Some(socket.clone()),
                Some(session.clone()),
                ConfigFeed::defaults(),
                cx,
            )
        })
        .unwrap();
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    let pane = window
        .update(&mut vcx, |root, _, cx| root.grid(cx).read(cx).focused())
        .unwrap()
        .get();
    App {
        window,
        cx: vcx,
        socket,
        session,
        pane,
        dir,
    }
}

impl App {
    fn pass_time(&mut self) {
        self.cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
        self.cx.executor().advance_clock(Duration::from_millis(20));
        self.cx.run_until_parked();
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
            if let Ok(result) = answer.try_recv() {
                return result;
            }
            assert!(Instant::now() < deadline, "no answer before the timeout");
            self.pass_time();
        }
    }

    fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !done(self) {
            assert!(Instant::now() < deadline, "waited too long for {what}");
            self.pass_time();
        }
    }

    /// Starts the agent `name` running `script`, as the app starts a
    /// worker for `request`, and returns its pane.
    fn start_worker(
        &mut self,
        name: &str,
        parent: Option<u64>,
        script: &str,
        request: &str,
    ) -> u64 {
        let pane = self
            .call(SpawnAgent {
                name: name.into(),
                command: vec!["/bin/sh".into(), "-c".into(), script.into()],
                parent: parent.map(ApiPaneId::new),
                ..SpawnAgent::default()
            })
            .unwrap()
            .pane
            .get();
        let (name, request) = (name.to_owned(), request.to_owned());
        self.window
            .update(&mut self.cx, |root, _, _| {
                root.record_worker(&name, &request)
            })
            .unwrap()
            .expect("the agent runs");
        pane
    }

    /// The records as an app that starts again reads them.
    fn records(&self) -> Vec<Worker> {
        WorkerReports::open(Some(&worker_reports_path_beside(&self.session)))
            .workers()
            .unwrap()
    }

    fn record(&self, name: &str) -> Worker {
        let records = self.records();
        let found = records.into_iter().find(|worker| worker.name == name);
        found.expect("the worker is in the records")
    }

    fn running(&mut self) -> Vec<String> {
        let agents = self.call(ListAgents::default()).unwrap().agents;
        agents.into_iter().map(|agent| agent.name).collect()
    }
}

fn report(from: u64, text: &str, status: Option<ReportStatus>) -> ReportToParent {
    ReportToParent {
        from: ApiPaneId::new(from),
        text: text.into(),
        status,
    }
}

#[gpui::test]
fn a_worker_without_a_parent_reports_to_the_app_and_the_report_outlives_it(
    cx: &mut TestAppContext,
) {
    let mut app = open(cx);
    let worker = app.start_worker("w1", None, "sleep 100", "fix the typo");

    let accepted = app
        .call(report(worker, "PR #9 is open", Some(ReportStatus::Pass)))
        .unwrap();
    assert_eq!(accepted.parent, None);

    // Read from the file, as after a restart.
    let record = app.record("w1");
    assert_eq!(record.request, "fix the typo");
    assert_eq!(record.reports.len(), 1);
    assert_eq!(record.reports[0].text, "PR #9 is open");
    assert_eq!(record.reports[0].status, Some(ReportStatus::Pass));
    assert!(record.reports[0].at_ms > 0);
}

#[gpui::test]
fn a_worker_with_a_parent_reports_to_both(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let parent = app.pane;
    let worker = app.start_worker("w1", Some(parent), "sleep 100", "the request");

    let accepted = app.call(report(worker, "done", None)).unwrap();
    assert_eq!(accepted.parent, Some(ApiPaneId::new(parent)));
    // The parent runs no agent, so the report waits in its inbox, as
    // every report to a parent does.
    let inbox = app
        .window
        .read_with(&app.cx, |root, _| root.inbox_len(parent))
        .unwrap();
    assert_eq!(inbox, 1);
    assert_eq!(app.record("w1").reports.len(), 1);
}

#[gpui::test]
fn a_report_too_long_for_an_inbox_is_refused_and_not_kept(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let worker = app.start_worker("w1", None, "sleep 100", "the request");
    let long = "x".repeat(benterm_task::WORKER_REPORT_LIMIT + 1);
    let refused = app.call(report(worker, &long, None));
    match refused {
        Err(ClientError::Api(error)) => assert_eq!(error.code, ErrorCode::InvalidParams),
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert!(app.record("w1").reports.is_empty());
}

#[gpui::test]
fn a_worker_that_ends_without_a_report_is_recorded_so(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let marker = app.dir.path().join("go");
    let wait = format!("while [ ! -e '{}' ]; do sleep 0.05; done", marker.display());
    app.start_worker("silent", None, &wait, "the request");
    let reported = app.start_worker("reported", None, &wait, "the request");
    app.call(report(reported, "done", Some(ReportStatus::Pass)))
        .unwrap();
    assert!(app.record("silent").ended.is_none());

    std::fs::write(&marker, "").unwrap();
    app.wait_until("the workers to end", |app| app.running().is_empty());

    let silent = app.record("silent").ended.expect("the end is recorded");
    assert!(silent.without_report);
    let reported = app.record("reported").ended.expect("the end is recorded");
    assert!(!reported.without_report);
}

/// What stands in for a worker that tries to report as `other`: once
/// `go` is there, it sends one `agent.report` from the pane `other` with
/// its own pane's credential, then one as itself, and writes the answers
/// to `answers`.
fn posing_as(other: u64, go: &Path, answers: &Path) -> String {
    let (go, answers) = (go.display(), answers.display());
    format!(
        r#"while [ ! -e '{go}' ]; do sleep 0.05; done
send() {{ printf '%s\n' "{{\"id\":1,\"method\":\"agent.report\",\"params\":{{\"from\":$1,\"text\":\"$2\"}},\"token\":\"$BENTERM_PANE_TOKEN\"}}" | /usr/bin/nc -U -w 3 "$BENTERM_SOCKET"; }}
send {other} as-the-other > '{answers}.part' 2>&1
send "$BENTERM_PANE_ID" as-itself >> '{answers}.part' 2>&1
mv '{answers}.part' '{answers}'
exec sleep 100"#
    )
}

#[gpui::test]
fn a_worker_cannot_report_as_another_worker(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let victim = app.start_worker("victim", None, "sleep 100", "the victim's request");
    let answers = app.dir.path().join("answers");
    let go = app.dir.path().join("go");
    let script = posing_as(victim, &go, &answers);
    app.start_worker("poser", None, &script, "the poser's request");
    // Only a worker the app has recorded as one may report as itself,
    // and the app records it once it has started.
    std::fs::write(&go, "").unwrap();

    let deadline = Instant::now() + TIMEOUT;
    let answers = loop {
        if let Ok(text) = std::fs::read_to_string(&answers) {
            break text;
        }
        assert!(Instant::now() < deadline, "the worker sent nothing");
        app.pass_time();
    };

    assert!(answers.contains("forbidden"), "{answers}");
    assert!(app.record("victim").reports.is_empty());
    let poser = app.record("poser");
    let texts: Vec<_> = poser.reports.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, ["as-itself"], "{answers}");
}
