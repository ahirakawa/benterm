//! The command line for local issues: `benterm issue add` writes one
//! down and `benterm issue list` lists the open ones. Nothing else of an
//! issue is changed from here.

mod common;

use std::io::Cursor;

use benterm_ipc::cli::{self, CliEnv};
use benterm_ipc::{AddIssue, ListIssues, PaneId, Request};
use common::{TestServer, start_server};

struct Run {
    code: u8,
    stdout: String,
    stderr: String,
}

fn run_with(env: &CliEnv, args: &[&str], stdin: &str) -> Run {
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let stdin = Cursor::new(stdin.as_bytes().to_vec());
    let code = cli::run(&args, env, stdin, &mut stdout, &mut stderr);
    Run {
        code,
        stdout: String::from_utf8(stdout).unwrap(),
        stderr: String::from_utf8(stderr).unwrap(),
    }
}

fn run(env: &CliEnv, args: &[&str]) -> Run {
    run_with(env, args, "")
}

/// The environment of a shell in pane 3 of the server's app.
fn pane_env(server: &TestServer) -> CliEnv {
    CliEnv {
        socket: Some(server.path.clone().into_os_string()),
        pane: Some("3".into()),
        cwd: Some("/home/u/benterm/src".into()),
        path: Some("/opt/bin:/bin".into()),
        ..CliEnv::default()
    }
}

fn ok(run: &Run) -> &str {
    assert_eq!((run.code, run.stderr.as_str()), (0, ""));
    &run.stdout
}

fn usage_error(run: &Run) -> &str {
    assert_eq!(run.code, 2, "{}", run.stderr);
    assert_eq!(run.stdout, "");
    &run.stderr
}

#[test]
fn issue_is_a_command() {
    assert!(cli::is_command("issue"));
}

#[test]
fn add_writes_down_the_title_and_prints_the_number() {
    let server = start_server();

    let run = run(
        &pane_env(&server),
        &[
            "issue",
            "add",
            "--repository",
            "/home/u/benterm",
            "スクロールが",
            "跳ぶ",
        ],
    );

    assert_eq!(ok(&run), "12\n");
    assert_eq!(
        server.app.requests(),
        [Request::AddIssue(AddIssue {
            repository: "/home/u/benterm".into(),
            title: "スクロールが 跳ぶ".into(),
            body: None,
            caller: Some(PaneId::new(3)),
        })]
    );
}

#[test]
fn add_takes_the_repository_from_where_the_command_runs_when_it_is_relative() {
    let server = start_server();

    let run = run(
        &pane_env(&server),
        &["issue", "add", "--repository", "..", "--", "--odd title"],
    );

    assert_eq!(ok(&run), "12\n");
    assert_eq!(
        server.app.requests(),
        [Request::AddIssue(AddIssue {
            repository: "/home/u/benterm/src/..".into(),
            title: "--odd title".into(),
            body: None,
            caller: Some(PaneId::new(3)),
        })]
    );
}

#[test]
fn add_takes_the_body_from_the_option_or_from_standard_input() {
    let server = start_server();
    let env = pane_env(&server);

    let given = run(
        &env,
        &[
            "issue",
            "add",
            "--repository",
            "/home/u/benterm",
            "--body",
            "It jumps.",
            "Fix",
        ],
    );
    assert_eq!(ok(&given), "12\n");
    let read = run_with(
        &env,
        &[
            "issue",
            "add",
            "--repository",
            "/home/u/benterm",
            "--body",
            "-",
            "Fix",
        ],
        "From the input.\nTwo lines.\n",
    );
    assert_eq!(ok(&read), "12\n");

    let bodies: Vec<Option<String>> = server
        .app
        .requests()
        .into_iter()
        .map(|request| match request {
            Request::AddIssue(add) => add.body,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        bodies,
        [
            Some("It jumps.".to_owned()),
            Some("From the input.\nTwo lines.\n".to_owned())
        ]
    );
}

#[test]
fn add_needs_a_repository_and_a_title() {
    let server = start_server();
    let env = pane_env(&server);

    let no_repository = run(&env, &["issue", "add", "Fix"]);
    assert!(usage_error(&no_repository).contains("--repository"));
    let no_title = run(&env, &["issue", "add", "--repository", "/home/u/benterm"]);
    assert!(usage_error(&no_title).contains("TITLE"));
    assert!(server.app.requests().is_empty());
}

#[test]
fn list_prints_a_line_for_each_issue_in_the_order_the_app_gives() {
    let server = start_server();

    let run = run(&pane_env(&server), &["issue", "list"]);

    assert_eq!(
        ok(&run),
        "/home/u/benterm\t3\tInbox\t-\tScroll jumps\n\
         /home/u/notes\t1\tReady\thigh\tWrite the README\n"
    );
    assert_eq!(
        server.app.requests(),
        [Request::ListIssues(ListIssues {
            repository: None,
            ready: false,
            caller: Some(PaneId::new(3)),
        })]
    );
}

#[test]
fn list_takes_a_repository_and_the_ready_issues_alone() {
    let server = start_server();

    let run = run(
        &pane_env(&server),
        &["issue", "list", "--repository", ".", "--ready"],
    );

    ok(&run);
    assert_eq!(
        server.app.requests(),
        [Request::ListIssues(ListIssues {
            repository: Some("/home/u/benterm/src".into()),
            ready: true,
            caller: Some(PaneId::new(3)),
        })]
    );
}

#[test]
fn list_prints_a_line_of_json_for_each_issue() {
    let server = start_server();

    let run = run(&pane_env(&server), &["issue", "list", "--json"]);

    let lines: Vec<serde_json::Value> = ok(&run)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["repository"], "/home/u/benterm");
    assert_eq!(lines[0]["number"], 3);
    assert_eq!(lines[0]["heading"], "Inbox");
    assert!(lines[0].get("priority").is_none());
    assert!(lines[0].get("body").is_none());
    assert_eq!(lines[1]["priority"], "high");
    assert_eq!(lines[1]["body"], "Say how to start");
    assert_eq!(lines[1]["parent"], 2);
    assert_eq!(lines[1]["blocked_by"], serde_json::json!([4]));
    assert_eq!(
        lines[1]["github"],
        serde_json::json!({"repository": "octo/notes", "number": 9})
    );
    assert!(lines[0].get("github").is_none(), "{}", lines[0]);
}

#[test]
fn nothing_but_add_and_list_is_done_to_an_issue() {
    let server = start_server();
    let env = pane_env(&server);

    for subcommand in ["close", "edit", "mark", "priority", "delete", "reopen"] {
        let run = run(&env, &["issue", subcommand, "3"]);
        assert!(usage_error(&run).contains("add or list"), "{subcommand}");
    }
    assert!(usage_error(&run(&env, &["issue"])).contains("add or list"));
    assert!(server.app.requests().is_empty());
}

#[test]
fn options_of_another_subcommand_are_refused() {
    let server = start_server();
    let env = pane_env(&server);

    let run_list = run(&env, &["issue", "list", "--body", "x"]);
    assert!(usage_error(&run_list).contains("--body"));
    let run_add = run(
        &env,
        &[
            "issue",
            "add",
            "--repository",
            "/home/u/r",
            "--ready",
            "Fix",
        ],
    );
    assert!(usage_error(&run_add).contains("--ready"));
    assert!(server.app.requests().is_empty());
}

#[test]
fn the_help_the_readme_and_the_skill_tell_of_add_and_list() {
    let server = start_server();
    let help = run(&pane_env(&server), &["--help"]);
    let help = ok(&help);
    assert!(help.contains("  issue add --repository DIR"), "{help}");
    assert!(help.contains("  issue list [--repository DIR] [--ready] [--json]"));

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for file in ["README.md", "skills/benterm/SKILL.md"] {
        let text = std::fs::read_to_string(root.join(file)).unwrap();
        assert!(text.contains("benterm issue add"), "{file}");
        assert!(text.contains("benterm issue list"), "{file}");
    }
}
