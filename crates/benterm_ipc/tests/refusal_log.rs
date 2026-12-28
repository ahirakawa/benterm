//! The log of the requests the server refused for lack of permission:
//! one record per refusal with the method and the reason, and nothing a
//! refused client sent.

mod common;

use std::process::{Child, Command};
use std::sync::{Arc, Mutex};

use benterm_ipc::{
    Client, ListKeys, ListPanes, MAX_REFUSAL_RECORDS, Method, PaneId, PermissionTable, ReportHook,
    SendText, Server, ServerLimits,
};
use common::{FakeApp, private_dir};

struct Logged {
    server: Server,
    path: std::path::PathBuf,
    lines: Arc<Mutex<Vec<String>>>,
    _dir: tempfile::TempDir,
}

fn start(restricted: bool) -> Logged {
    let dir = private_dir();
    let path = dir.path().join("benterm.sock");
    let permissions = PermissionTable::new(restricted);
    let lines = Arc::new(Mutex::new(Vec::new()));
    let sink = lines.clone();
    permissions.set_refusal_sink(Arc::new(move |line: &str| {
        sink.lock().unwrap().push(line.to_owned());
    }));
    let app = Arc::new(FakeApp::default());
    let server =
        Server::bind_with_permissions(&path, app, ServerLimits::default(), permissions).unwrap();
    Logged {
        server,
        path,
        lines,
        _dir: dir,
    }
}

impl Logged {
    fn permissions(&self) -> &PermissionTable {
        self.server.permissions()
    }

    /// Makes `request` with `token` on a connection of its own, and
    /// returns whether it was let through.
    fn call<M: Method>(&self, token: Option<&str>, request: &M) -> bool {
        Client::connect(&self.path)
            .unwrap()
            .with_token(token.map(str::to_owned))
            .call(request)
            .is_ok()
    }

    fn lines(&self) -> Vec<String> {
        self.lines.lock().unwrap().clone()
    }

    /// Makes `request` with `token`, which is refused, and returns the one
    /// record it left.
    fn refused<M: Method>(&self, token: Option<&str>, request: &M) -> String {
        let before = self.lines().len();
        assert!(!self.call(token, request), "the request was let through");
        let lines = self.lines();
        assert_eq!(lines.len(), before + 1, "{lines:?}");
        lines.last().unwrap().clone()
    }
}

fn report_hook(pane: u64) -> ReportHook {
    ReportHook {
        pane: PaneId::new(pane),
        agent: "claude".into(),
        event: "Stop".into(),
        tool_name: None,
        notification_type: None,
        session_id: None,
        agent_id: None,
        tool_input: None,
        tool_response: None,
        ask: None,
    }
}

fn says(record: &str, method: &str, reason: &str, pane: Option<u64>) {
    let told = match pane {
        Some(pane) => format!("refused {method}: {reason} (pane {pane})"),
        None => format!("refused {method}: {reason}"),
    };
    assert!(
        record.starts_with("benterm: ") && record.ends_with(&told),
        "{record:?} does not tell {told:?}"
    );
}

/// A process that is not this one and did not start it.
struct Stranger(Child);

impl Stranger {
    fn start() -> Self {
        Self(Command::new("/bin/sleep").arg("30").spawn().unwrap())
    }
}

impl Drop for Stranger {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn each_kind_of_refusal_leaves_one_record_with_the_method_and_the_reason() {
    let logged = start(true);
    let permissions = logged.permissions();

    let record = logged.refused(None, &ListPanes {});
    says(&record, "pane.list", "no credential", None);

    let record = logged.refused(Some("not-a-credential"), &ListPanes {});
    says(
        &record,
        "pane.list",
        "a credential the app does not know",
        None,
    );

    let closed = permissions.issue_pane_token(PaneId::new(3));
    permissions.revoke_pane(PaneId::new(3));
    let record = logged.refused(Some(&closed), &report_hook(3));
    says(
        &record,
        "pane.report_hook",
        "a credential of a closed pane",
        Some(3),
    );

    let pane = permissions.issue_pane_token(PaneId::new(4));
    let record = logged.refused(Some(&pane), &ListPanes {});
    says(
        &record,
        "pane.list",
        "a pane credential for a method that needs control",
        Some(4),
    );
    let record = logged.refused(Some(&pane), &report_hook(5));
    says(
        &record,
        "pane.report_hook",
        "a pane credential acting for another pane",
        Some(4),
    );

    let stranger = Stranger::start();
    let bound = permissions.issue_pane_token(PaneId::new(6));
    permissions.expect_pane_process(PaneId::new(6));
    permissions.bind_pane_process(PaneId::new(6), stranger.0.id());
    let record = logged.refused(Some(&bound), &report_hook(6));
    says(
        &record,
        "pane.report_hook",
        "a pane credential from a process the pane did not start",
        Some(6),
    );
}

#[test]
fn keys_list_refuses_a_pane_credential_and_records_it() {
    let logged = start(true);
    let pane = logged.permissions().issue_pane_token(PaneId::new(4));
    let record = logged.refused(Some(&pane), &ListKeys {});
    says(
        &record,
        "keys.list",
        "a pane credential for a method that needs control",
        Some(4),
    );
    let control = logged.permissions().issue_control_token(None);
    assert!(logged.call(Some(&control), &ListKeys {}));
}

#[test]
fn a_record_holds_no_credential_and_no_parameter() {
    let logged = start(true);
    let secret = "secret-credential-5f3a";
    logged.refused(Some(secret), &ListPanes {});
    let token = logged.permissions().issue_pane_token(PaneId::new(4));
    logged.refused(
        Some(&token),
        &SendText {
            pane: PaneId::new(97),
            text: "secret words".into(),
        },
    );
    let lines = logged.lines();
    assert_eq!(lines.len(), 2);
    for line in &lines {
        assert!(!line.contains(secret), "{line}");
        assert!(!line.contains(&token), "{line}");
        assert!(!line.contains("secret words"), "{line}");
        assert!(!line.contains("97"), "{line}");
    }
}

#[test]
fn a_flood_of_refused_requests_is_bounded() {
    let logged = start(true);
    let token = logged.permissions().issue_pane_token(PaneId::new(4));
    // A forbidden request leaves the connection open, so a client can
    // send them as fast as it likes.
    let mut client = Client::connect(&logged.path)
        .unwrap()
        .with_token(Some(token));
    for _ in 0..200 {
        assert!(client.call(&ListPanes {}).is_err());
    }
    assert_eq!(logged.lines().len(), MAX_REFUSAL_RECORDS as usize);
}

#[test]
fn an_allowed_request_leaves_no_record() {
    let logged = start(true);
    let permissions = logged.permissions();
    let control = permissions.issue_control_token(None);
    assert!(logged.call(Some(&control), &ListPanes {}));
    let pane = permissions.issue_pane_token(PaneId::new(4));
    assert!(logged.call(Some(&pane), &report_hook(4)));
    assert!(logged.lines().is_empty());

    // Nothing is checked, and nothing refused, out of restricted mode.
    let open = start(false);
    assert!(open.call(None, &ListPanes {}));
    assert!(open.lines().is_empty());
}
