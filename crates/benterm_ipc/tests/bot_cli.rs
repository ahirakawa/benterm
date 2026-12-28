//! `benterm bot ask`: a bot puts questions, each with its choices, in the
//! Needs You list. `benterm bot work`: a bot asks the app for a worker in
//! a repository. `benterm bot consult`: a bot asks another bot to look
//! into something, which answers with `benterm bot answer`. Each request
//! names the caller's own pane, and a pane's credential is taken for that
//! pane alone.

mod common;

use benterm_ipc::cli::{self, CliEnv};
use benterm_ipc::{
    AnswerBot, AskUser, AskedQuestion, Client, ClientError, ConsultBot, ErrorCode, PaneId,
    PermissionTable, Request, Server, ServerLimits, WorkForBot,
};
use common::{FakeApp, TestServer, private_dir, start_server};
use std::sync::Arc;

struct Run {
    code: u8,
    stdout: String,
    stderr: String,
}

fn run(server: &TestServer, args: &[&str]) -> Run {
    let env = CliEnv {
        socket: Some(server.path.clone().into_os_string()),
        pane: Some("3".into()),
        ..CliEnv::default()
    };
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let code = cli::run_with_roles(
        &args,
        &env,
        None,
        std::io::empty(),
        &mut stdout,
        &mut stderr,
    );
    Run {
        code,
        stdout: String::from_utf8(stdout).unwrap(),
        stderr: String::from_utf8(stderr).unwrap(),
    }
}

fn asked(question: &str, options: &[&str]) -> AskedQuestion {
    AskedQuestion {
        question: question.into(),
        options: options.iter().map(|option| (*option).to_owned()).collect(),
    }
}

#[test]
fn ask_sends_the_questions_with_their_choices_from_the_callers_pane() {
    let server = start_server();
    let run = run(
        &server,
        &[
            "bot",
            "ask",
            "--question",
            "どちらで直しますか",
            "--option",
            "A",
            "--option",
            "-B",
            "--question",
            "期限はありますか",
        ],
    );
    assert_eq!((run.code, run.stderr.as_str()), (0, ""));
    assert_eq!(run.stdout, "1\n");
    assert_eq!(
        server.app.requests(),
        [Request::AskUser(AskUser {
            pane: PaneId::new(3),
            questions: vec![
                asked("どちらで直しますか", &["A", "-B"]),
                asked("期限はありますか", &[]),
            ],
        })]
    );
}

#[test]
fn ask_needs_a_question_before_each_choice_and_takes_no_other_words() {
    let server = start_server();
    for args in [
        &["bot", "ask"][..],
        &["bot", "ask", "--option", "A", "--question", "q"],
        &["bot", "ask", "--question"],
        &["bot", "ask", "--question", "q", "--option"],
        &["bot", "ask", "--question", "q", "extra"],
        &["bot", "ask", "--question", "q", "--name", "x"],
        &["bot", "list"],
        &["bot"],
    ] {
        let run = run(&server, args);
        assert_eq!(run.code, 2, "{args:?}: {}", run.stderr);
        assert_eq!(run.stdout, "", "{args:?}");
    }
    assert!(server.app.requests().is_empty());
}

#[test]
fn a_pane_credential_asks_for_its_own_pane_only() {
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
    let token = server.permissions().issue_pane_token(PaneId::new(5));
    let mut client = Client::connect(&path).unwrap().with_token(Some(token));

    let own = AskUser {
        pane: PaneId::new(5),
        questions: vec![asked("q", &["A"])],
    };
    client.call(&own).unwrap();
    let other = AskUser {
        pane: PaneId::new(6),
        ..own.clone()
    };
    let error = client.call(&other).unwrap_err();
    assert!(matches!(
        error,
        ClientError::Api(ref api) if api.code == ErrorCode::Forbidden
    ));
    assert_eq!(app.requests(), [Request::AskUser(own)]);
}

#[test]
fn work_sends_the_repository_the_request_and_the_issue_from_the_callers_pane() {
    let server = start_server();
    let run = run(
        &server,
        &[
            "bot",
            "work",
            "--repository",
            "/home/u/work/app",
            "--issue",
            "12",
            "--",
            "README の誤字を直す",
            "--and-this",
        ],
    );
    assert_eq!((run.code, run.stderr.as_str()), (0, ""));
    assert_eq!(run.stdout, "1 approval\n");
    assert_eq!(
        server.app.requests(),
        [Request::WorkForBot(WorkForBot {
            pane: PaneId::new(3),
            repository: "/home/u/work/app".into(),
            request: "README の誤字を直す --and-this".into(),
            issue: Some(12),
        })]
    );
}

#[test]
fn work_takes_a_relative_repository_from_where_it_runs() {
    let server = start_server();
    let env = CliEnv {
        socket: Some(server.path.clone().into_os_string()),
        pane: Some("3".into()),
        cwd: Some("/home/u/work".into()),
        ..CliEnv::default()
    };
    let args: Vec<String> = ["bot", "work", "--repository", "app", "直す"]
        .iter()
        .map(|arg| arg.to_string())
        .collect();
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let code = cli::run_with_roles(
        &args,
        &env,
        None,
        std::io::empty(),
        &mut stdout,
        &mut stderr,
    );
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&stderr));
    let [Request::WorkForBot(request)] = &server.app.requests()[..] else {
        panic!("{:?}", server.app.requests());
    };
    assert_eq!(request.repository, "/home/u/work/app");
    assert_eq!(request.issue, None);
}

#[test]
fn work_needs_a_repository_and_a_request_and_a_number_for_the_issue() {
    let server = start_server();
    for args in [
        &["bot", "work"][..],
        &["bot", "work", "--repository", "/home/u/app"],
        &["bot", "work", "直す"],
        &[
            "bot",
            "work",
            "--repository",
            "/home/u/app",
            "--issue",
            "x",
            "直す",
        ],
        &[
            "bot",
            "work",
            "--repository",
            "/home/u/app",
            "--name",
            "x",
            "直す",
        ],
        &[
            "bot",
            "ask",
            "--repository",
            "/home/u/app",
            "--question",
            "q",
        ],
    ] {
        let run = run(&server, args);
        assert_eq!(run.code, 2, "{args:?}: {}", run.stderr);
        assert_eq!(run.stdout, "", "{args:?}");
    }
    assert!(server.app.requests().is_empty());
}

#[test]
fn a_pane_credential_asks_for_work_for_its_own_pane_only() {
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
    let token = server.permissions().issue_pane_token(PaneId::new(5));
    let mut client = Client::connect(&path).unwrap().with_token(Some(token));

    let own = WorkForBot {
        pane: PaneId::new(5),
        repository: "/home/u/app".into(),
        request: "直す".into(),
        issue: None,
    };
    client.call(&own).unwrap();
    let other = WorkForBot {
        pane: PaneId::new(6),
        ..own.clone()
    };
    let error = client.call(&other).unwrap_err();
    assert!(matches!(
        error,
        ClientError::Api(ref api) if api.code == ErrorCode::Forbidden
    ));
    assert_eq!(app.requests(), [Request::WorkForBot(own)]);
}

#[test]
fn consult_sends_the_request_to_the_bot_named_from_the_callers_pane() {
    let server = start_server();
    let run = run(
        &server,
        &[
            "bot",
            "consult",
            "--to",
            "reader",
            "--",
            "この",
            "PR の経緯を調べて",
            "--and-this",
        ],
    );
    assert_eq!((run.code, run.stderr.as_str()), (0, ""));
    assert_eq!(run.stdout, "1\n");
    assert_eq!(
        server.app.requests(),
        [Request::ConsultBot(ConsultBot {
            pane: PaneId::new(3),
            bot: "reader".into(),
            request: "この PR の経緯を調べて --and-this".into(),
        })]
    );
}

#[test]
fn answer_sends_the_answer_to_the_consult_numbered() {
    let server = start_server();
    let run = run(
        &server,
        &["bot", "answer", "7", "--", "経緯は", "#12 にあります"],
    );
    assert_eq!((run.code, run.stderr.as_str()), (0, ""));
    assert_eq!(run.stdout, "");
    assert_eq!(
        server.app.requests(),
        [Request::AnswerBot(AnswerBot {
            pane: PaneId::new(3),
            id: 7,
            answer: "経緯は #12 にあります".into(),
        })]
    );
}

#[test]
fn consult_needs_a_bot_and_a_request_and_answer_a_number_and_an_answer() {
    let server = start_server();
    for args in [
        &["bot", "consult"][..],
        &["bot", "consult", "--to", "reader"],
        &["bot", "consult", "調べて"],
        &[
            "bot",
            "consult",
            "--to",
            "reader",
            "--repository",
            "/home/u/app",
            "調べて",
        ],
        &["bot", "answer"],
        &["bot", "answer", "7"],
        &["bot", "answer", "x", "答え"],
        &["bot", "answer", "--to", "reader", "7", "答え"],
        &[
            "bot",
            "work",
            "--to",
            "reader",
            "--repository",
            "/home/u/app",
            "直す",
        ],
    ] {
        let run = run(&server, args);
        assert_eq!(run.code, 2, "{args:?}: {}", run.stderr);
        assert_eq!(run.stdout, "", "{args:?}");
    }
    assert!(server.app.requests().is_empty());
}

#[test]
fn a_pane_credential_consults_and_answers_for_its_own_pane_only() {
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
    let token = server.permissions().issue_pane_token(PaneId::new(5));
    let mut client = Client::connect(&path).unwrap().with_token(Some(token));

    let consult = ConsultBot {
        pane: PaneId::new(5),
        bot: "reader".into(),
        request: "調べて".into(),
    };
    client.call(&consult).unwrap();
    let error = client
        .call(&ConsultBot {
            pane: PaneId::new(6),
            ..consult.clone()
        })
        .unwrap_err();
    assert!(matches!(
        error,
        ClientError::Api(ref api) if api.code == ErrorCode::Forbidden
    ));
    let answer = AnswerBot {
        pane: PaneId::new(5),
        id: 1,
        answer: "答え".into(),
    };
    client.call(&answer).unwrap();
    let error = client
        .call(&AnswerBot {
            pane: PaneId::new(6),
            ..answer.clone()
        })
        .unwrap_err();
    assert!(matches!(
        error,
        ClientError::Api(ref api) if api.code == ErrorCode::Forbidden
    ));
    assert_eq!(
        app.requests(),
        [Request::ConsultBot(consult), Request::AnswerBot(answer)]
    );
}
