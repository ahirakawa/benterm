//! What the kanban and the details of the Issues tab say of the checks of
//! a pull request, read from a made-up `gh`. Never contacts GitHub.

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use benterm_github::{ChecksSummary, Github, PullRequest, Repository};
use benterm_ui::kanban::{
    Card, Column, checks_label, failed_checks_line, hands_failures, with_pull_request,
};
use benterm_ui::work_state::WorkState;
use tempfile::TempDir;

/// A made-up `gh` that writes each of its calls to `calls.log`, one line
/// a call, and answers with `answer`.
fn logging_gh(answer: &str) -> (TempDir, Github, PathBuf) {
    let dir = TempDir::new().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(dir.path().join("answer.json"), answer).unwrap();
    let gh = bin.join("gh");
    std::fs::write(
        &gh,
        "#!/bin/sh\nhere=$(dirname \"$0\")/..\necho \"$*\" >> \"$here/calls.log\"\ncat \"$here/answer.json\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut path = OsString::from(&bin);
    path.push(":/usr/bin:/bin");
    let github = Github {
        path: Some(path),
        ..Github::default()
    };
    let log = dir.path().join("calls.log");
    (dir, github, log)
}

fn read_pull_request(answer: &str) -> (PullRequest, Vec<String>) {
    let (_dir, github, log) = logging_gh(answer);
    let repository = Repository::parse("octo/demo").unwrap();
    let pr = github
        .task_pull_request(&repository, "task", "main", Some(12))
        .unwrap()
        .unwrap();
    let calls = std::fs::read_to_string(log)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    (pr, calls)
}

fn card() -> Card {
    Card {
        task: 1,
        name: "Fix login".into(),
        column: Column::AgentWorking,
        state: WorkState::Working,
        meta: "claude".into(),
        in_workspace: true,
        worktree_kept: false,
        cleanable: false,
        pane: None,
        checks: ChecksSummary::None,
    }
}

/// Whether every call only read a pull request.
fn assert_only_reads(calls: &[String]) {
    for call in calls {
        assert!(
            call.starts_with("pr view ") || call.starts_with("pr list "),
            "{call}"
        );
        for write in [
            "create", "merge", "edit", "close", "comment", "review", "-X", "--method", "rerun",
        ] {
            assert!(!call.split(' ').any(|arg| arg == write), "{call}");
        }
    }
}

const MIXED: &str = r#"{"number":12,"state":"OPEN","isDraft":false,"headRefName":"task",
    "url":"https://github.com/octo/demo/pull/12","isCrossRepository":false,
    "statusCheckRollup":[
      {"__typename":"CheckRun","name":"lint\u001b[2J\u0007","status":"COMPLETED","conclusion":"FAILURE"},
      {"__typename":"CheckRun","name":"test","status":"COMPLETED","conclusion":"SUCCESS"},
      {"__typename":"StatusContext","context":"ci/\u0000build\n","state":"FAILURE"}
    ]}"#;

#[test]
fn a_card_says_how_many_checks_failed() {
    let (pr, calls) = read_pull_request(MIXED);
    let mut card = card();
    with_pull_request(&mut card, &pr);
    assert_eq!(card.meta, "PR #12 open · 検査 2件失敗 · claude");
    assert_eq!(card.checks, ChecksSummary::Failing(2));
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_only_reads(&calls);
}

#[test]
fn a_card_says_nothing_of_checks_a_pull_request_has_not() {
    let (pr, calls) = read_pull_request(
        r#"{"number":12,"state":"OPEN","isDraft":false,"headRefName":"task",
            "url":"https://github.com/octo/demo/pull/12","isCrossRepository":false,
            "statusCheckRollup":[]}"#,
    );
    let mut card = card();
    with_pull_request(&mut card, &pr);
    assert_eq!(card.meta, "PR #12 open · claude");
    assert!(!card.meta.contains("検査"), "{}", card.meta);
    assert_eq!(card.checks, ChecksSummary::None);
    assert_eq!(checks_label(&pr.checks), None);
    assert_eq!(failed_checks_line(&pr.checks), None);
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_only_reads(&calls);
}

#[test]
fn the_names_of_failed_checks_are_said_without_control_characters() {
    let (pr, _) = read_pull_request(MIXED);
    let line = failed_checks_line(&pr.checks).unwrap();
    assert_eq!(line, "失敗した検査: lint[2J, ci/build");
    assert!(!line.chars().any(char::is_control), "{line:?}");
    assert_eq!(checks_label(&pr.checks).as_deref(), Some("検査 2件失敗"));
}

#[test]
fn passing_and_running_checks_are_said_so() {
    let (pr, _) = read_pull_request(
        r#"{"number":12,"state":"OPEN","isDraft":false,"headRefName":"task",
            "url":"https://github.com/octo/demo/pull/12","isCrossRepository":false,
            "statusCheckRollup":[
              {"__typename":"CheckRun","name":"test","status":"COMPLETED","conclusion":"SUCCESS"}
            ]}"#,
    );
    assert_eq!(checks_label(&pr.checks).as_deref(), Some("検査 成功"));
    assert_eq!(failed_checks_line(&pr.checks), None);
    let (pr, _) = read_pull_request(
        r#"{"number":12,"state":"OPEN","isDraft":false,"headRefName":"task",
            "url":"https://github.com/octo/demo/pull/12","isCrossRepository":false,
            "statusCheckRollup":[
              {"__typename":"CheckRun","name":"test","status":"COMPLETED","conclusion":"SUCCESS"},
              {"__typename":"StatusContext","context":"deploy","state":"PENDING"}
            ]}"#,
    );
    assert_eq!(checks_label(&pr.checks).as_deref(), Some("検査 実行中"));
}

/// The card offers to hand the failed checks to the agent only when
/// some failed and an agent is at work in the task's pane.
#[test]
fn a_card_offers_to_hand_failed_checks_only_with_failures_and_an_agent() {
    let (failing, _) = read_pull_request(MIXED);
    let mut with_agent = card();
    with_agent.pane = Some("pane-1".into());
    with_pull_request(&mut with_agent, &failing);
    assert!(hands_failures(&with_agent));

    let mut without_agent = card();
    with_pull_request(&mut without_agent, &failing);
    assert!(!hands_failures(&without_agent));

    let (passing, _) = read_pull_request(
        r#"{"number":12,"state":"OPEN","isDraft":false,"headRefName":"task",
            "url":"https://github.com/octo/demo/pull/12","isCrossRepository":false,
            "statusCheckRollup":[
              {"__typename":"CheckRun","name":"test","status":"COMPLETED","conclusion":"SUCCESS"}
            ]}"#,
    );
    let mut passed = card();
    passed.pane = Some("pane-1".into());
    with_pull_request(&mut passed, &passing);
    assert!(!hands_failures(&passed));
}
