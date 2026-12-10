//! `benterm events`: the changes of the agents' states and the panes that
//! close, as they happen, one line of JSON each.

mod common;

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use benterm_ipc::cli::{self, CliEnv};
use benterm_ipc::{
    AgentActivity, AgentStateChanged, ListPanes, PaneAgentState, PaneClosed, PaneId,
    PermissionTable, Request, Server, ServerLimits, SubscribeAgentState, WaitingFor,
};
use common::{AGENT_PANE, FakeApp, TestServer, private_dir, start_server};
use serde_json::Value;

const WAIT: Duration = Duration::from_secs(10);

/// Standard output that the test reads while the command still runs.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Vec<u8>>>);

impl Write for Shared {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Shared {
    fn lines(&self) -> Vec<Value> {
        String::from_utf8(self.0.lock().unwrap().clone())
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

struct Running {
    stdout: Shared,
    done: thread::JoinHandle<(u8, String)>,
}

fn env(server: &TestServer) -> CliEnv {
    CliEnv {
        socket: Some(server.path.clone().into_os_string()),
        pane: Some("3".into()),
        ..CliEnv::default()
    }
}

/// Starts `benterm ARGS` and waits until it has subscribed.
fn start(server: &TestServer, args: &[&str]) -> Running {
    start_in(env(server), &server.app, args)
}

/// Starts `benterm ARGS` in `env`, and waits until `app` has a subscriber.
fn start_in(env: CliEnv, app: &FakeApp, args: &[&str]) -> Running {
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    let stdout = Shared::default();
    let mut out = stdout.clone();
    let done = thread::spawn(move || {
        let mut stderr = Vec::new();
        let code = cli::run(&args, &env, std::io::empty(), &mut out, &mut stderr);
        (code, String::from_utf8(stderr).unwrap())
    });
    let deadline = Instant::now() + WAIT;
    while app.sinks.lock().unwrap().is_empty() {
        assert!(
            Instant::now() < deadline,
            "benterm events did not subscribe"
        );
        thread::sleep(Duration::from_millis(10));
    }
    Running { stdout, done }
}

/// Waits until the command has printed `count` lines.
fn wait_for_lines(running: &Running, count: usize) -> Vec<Value> {
    let deadline = Instant::now() + WAIT;
    loop {
        let lines = running.stdout.lines();
        if lines.len() >= count {
            return lines;
        }
        assert!(Instant::now() < deadline, "only {lines:?}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn send_change(app: &FakeApp, pane: u64, state: AgentActivity, reason: Option<WaitingFor>) {
    assert!(
        app.sinks.lock().unwrap()[0].send(&AgentStateChanged(PaneAgentState {
            pane: PaneId::new(pane),
            agent: Some("claude".into()),
            state,
            reason,
        }))
    );
}

fn send_closed(app: &FakeApp, pane: u64) {
    assert!(app.sinks.lock().unwrap()[0].send(&PaneClosed {
        pane: PaneId::new(pane),
    }));
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn keys(line: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = line
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

#[test]
fn events_prints_each_change_and_close_as_it_comes_with_the_fields_of_history() {
    let server = start_server();
    let before = now_ms();
    let running = start(&server, &["events"]);

    send_change(
        &server.app,
        3,
        AgentActivity::Waiting,
        Some(WaitingFor::Permission),
    );
    // The first line is out before the next event is sent.
    let lines = wait_for_lines(&running, 1);
    assert_eq!(
        keys(&lines[0]),
        ["agent", "at_ms", "pane", "reason", "state"]
    );
    assert_eq!(lines[0]["pane"], 3);
    assert_eq!(lines[0]["agent"], "claude");
    assert_eq!(lines[0]["state"], "waiting");
    assert_eq!(lines[0]["reason"], "permission");
    let at_ms = lines[0]["at_ms"].as_u64().unwrap();
    assert!(before <= at_ms && at_ms <= now_ms(), "{at_ms}");

    send_closed(&server.app, 4);
    let lines = wait_for_lines(&running, 2);
    assert_eq!(
        keys(&lines[1]),
        ["agent", "at_ms", "closed", "pane", "reason", "state"]
    );
    assert_eq!(lines[1]["pane"], 4);
    assert_eq!(lines[1]["agent"], Value::Null);
    assert_eq!(lines[1]["state"], "unknown");
    assert_eq!(lines[1]["reason"], Value::Null);
    assert_eq!(lines[1]["closed"], true);

    assert_eq!(
        server.app.requests(),
        [Request::SubscribeAgentState(SubscribeAgentState {})]
    );

    // The stream ends only when the app goes away.
    server.server.shutdown();
    let (code, stderr) = running.done.join().unwrap();
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("closed the connection"), "{stderr}");
}

#[test]
fn events_with_pane_prints_only_that_pane() {
    let server = start_server();
    let running = start(&server, &["events", "--pane", "4"]);

    send_change(&server.app, 3, AgentActivity::Working, None);
    send_change(&server.app, 4, AgentActivity::Done, None);
    send_closed(&server.app, 3);
    send_closed(&server.app, 4);

    let lines = wait_for_lines(&running, 2);
    server.server.shutdown();
    running.done.join().unwrap();
    let lines_after = running.stdout.lines();
    assert_eq!(lines_after.len(), 2, "{lines_after:?}");
    assert_eq!(
        (lines[0]["pane"].clone(), lines[0]["state"].clone()),
        (4.into(), "done".into())
    );
    assert_eq!(
        (lines[1]["pane"].clone(), lines[1]["closed"].clone()),
        (4.into(), true.into())
    );
}

#[test]
fn events_with_name_prints_only_the_agent_started_under_that_name() {
    let server = start_server();
    let running = start(&server, &["events", "--name", "w1"]);

    send_change(&server.app, 3, AgentActivity::Working, None);
    send_change(&server.app, AGENT_PANE, AgentActivity::Done, None);
    send_closed(&server.app, 3);
    send_closed(&server.app, AGENT_PANE);

    let lines = wait_for_lines(&running, 2);
    server.server.shutdown();
    running.done.join().unwrap();
    let lines_after = running.stdout.lines();
    assert_eq!(lines_after.len(), 2, "{lines_after:?}");
    assert_eq!(lines[0]["pane"], AGENT_PANE);
    assert_eq!(lines[0]["state"], "done");
    assert_eq!(lines[1]["pane"], AGENT_PANE);
    assert_eq!(lines[1]["closed"], true);
    // Subscribed first, so no change falls between the list and the
    // subscription.
    assert_eq!(
        server.app.requests()[..2],
        [
            Request::SubscribeAgentState(SubscribeAgentState {}),
            Request::ListPanes(ListPanes {}),
        ]
    );
}

#[test]
fn events_refuses_options_and_words_it_does_not_take() {
    let server = start_server();
    for (args, needle) in [
        (&["events", "--since", "1"][..], "--since"),
        (&["events", "--pane", "x"], "pane id"),
        (&["events", "extra"], "extra"),
    ] {
        let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let code = cli::run(
            &args,
            &env(&server),
            std::io::empty(),
            &mut stdout,
            &mut stderr,
        );
        assert_eq!(code, 2, "{args:?}: {}", String::from_utf8_lossy(&stderr));
        assert!(stdout.is_empty());
        let stderr = String::from_utf8(stderr).unwrap();
        assert!(stderr.contains(needle), "{args:?}: {stderr}");
    }
    assert_eq!(server.app.requests(), []);
}

#[test]
fn events_keeps_waiting_past_the_timeout_while_nothing_happens() {
    let server = start_server();
    let running = start(&server, &["--timeout", "0.3", "events"]);

    // Three times the time the subscription was given, without a word.
    thread::sleep(Duration::from_millis(900));
    assert!(
        !running.done.is_finished(),
        "benterm events ended while the app was there"
    );

    send_change(&server.app, 3, AgentActivity::Done, None);
    let lines = wait_for_lines(&running, 1);
    assert_eq!(lines[0]["state"], "done");
    server.server.shutdown();
    running.done.join().unwrap();
}

#[test]
fn events_with_pane_and_name_prints_the_lines_of_either() {
    let server = start_server();
    let running = start(&server, &["events", "--pane", "4", "--name", "w1"]);

    send_change(&server.app, 3, AgentActivity::Working, None);
    send_change(&server.app, 4, AgentActivity::Working, None);
    send_change(&server.app, AGENT_PANE, AgentActivity::Done, None);

    let lines = wait_for_lines(&running, 2);
    server.server.shutdown();
    running.done.join().unwrap();
    let lines_after = running.stdout.lines();
    assert_eq!(lines_after.len(), 2, "{lines_after:?}");
    assert_eq!(lines[0]["pane"], 4);
    assert_eq!(lines[1]["pane"], AGENT_PANE);
}

/// A server that checks the credentials of every request, as the app
/// does by default.
struct Restricted {
    app: Arc<FakeApp>,
    server: Server,
    path: PathBuf,
    _dir: tempfile::TempDir,
}

fn start_restricted() -> Restricted {
    let dir = private_dir();
    let path = dir.path().join("benterm.sock");
    let app = Arc::new(FakeApp::default());
    let server = Server::bind_with_permissions(
        &path,
        app.clone(),
        ServerLimits::default(),
        PermissionTable::new(true),
    )
    .unwrap();
    Restricted {
        app,
        server,
        path,
        _dir: dir,
    }
}

fn restricted_env(server: &Restricted) -> CliEnv {
    CliEnv {
        socket: Some(server.path.clone().into_os_string()),
        pane: Some("3".into()),
        ..CliEnv::default()
    }
}

#[test]
fn events_subscribes_with_a_control_credential() {
    let server = start_restricted();
    let token = server
        .server
        .permissions()
        .issue_control_token(Some(PaneId::new(3)));
    let env = CliEnv {
        control_token: Some(token),
        ..restricted_env(&server)
    };
    let running = start_in(env, &server.app, &["events", "--name", "w1"]);

    send_change(&server.app, AGENT_PANE, AgentActivity::Done, None);

    let lines = wait_for_lines(&running, 1);
    assert_eq!(lines[0]["pane"], AGENT_PANE);
    assert_eq!(
        server.app.requests()[..2],
        [
            Request::SubscribeAgentState(SubscribeAgentState {}),
            Request::ListPanes(ListPanes {}),
        ]
    );
    server.server.shutdown();
    running.done.join().unwrap();
}

#[test]
fn events_is_refused_with_only_a_pane_credential_or_none() {
    let server = start_restricted();
    let token = server.server.permissions().issue_pane_token(PaneId::new(3));
    for (pane_token, needle) in [(Some(token), "control"), (None, "token")] {
        let env = CliEnv {
            pane_token,
            ..restricted_env(&server)
        };
        let args = vec!["events".to_owned()];
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let code = cli::run(&args, &env, std::io::empty(), &mut stdout, &mut stderr);
        let stderr = String::from_utf8(stderr).unwrap();
        assert_eq!(code, 1, "{stderr}");
        assert!(stdout.is_empty());
        assert!(stderr.contains(needle), "{stderr}");
    }
    assert_eq!(server.app.requests(), []);
    assert!(server.app.sinks.lock().unwrap().is_empty());
}
