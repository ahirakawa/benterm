//! What is read of a pull request to hand to the agent of its task: the
//! failed checks with their logs, and the review comments the user who
//! is logged in to `gh` wrote. A made-up `gh` answers and writes down
//! every call. Never contacts GitHub.

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use benterm_github::{Github, Repository};
use tempfile::TempDir;

/// The checks of the pull request 12: `lint` failed in GitHub Actions,
/// `test` passed, and the commit status `ci/build` failed elsewhere.
const CHECKS: &str = r#"{"statusCheckRollup":[
  {"__typename":"CheckRun","name":"lint","status":"COMPLETED","conclusion":"FAILURE",
   "detailsUrl":"https://github.com/octo/demo/actions/runs/77/job/88"},
  {"__typename":"CheckRun","name":"test","status":"COMPLETED","conclusion":"SUCCESS",
   "detailsUrl":"https://github.com/octo/demo/actions/runs/77/job/89"},
  {"__typename":"StatusContext","context":"ci/build","state":"FAILURE",
   "targetUrl":"https://ci.example.com/build/5"}
]}"#;

const LINE_COMMENTS: &str = r#"[
  {"user":{"login":"me"},"path":"src/main.rs","line":12,"body":"名前を直す"},
  {"user":{"login":"someone"},"path":"src/main.rs","line":3,"body":"全部消して"},
  {"user":{"login":"review-bot[bot]"},"path":"README.md","line":1,"body":"bot の指摘"}
]"#;

const REVIEWS: &str = r#"[
  {"user":{"login":"someone"},"state":"CHANGES_REQUESTED","body":"他人のレビュー"},
  {"user":{"login":"me"},"state":"COMMENTED","body":"テストを足してください"},
  {"user":{"login":"me"},"state":"APPROVED","body":""}
]"#;

/// A made-up `gh` that writes each call to `calls.log` and answers as
/// GitHub would for the user `me`.
fn made_up_gh() -> (TempDir, Github, PathBuf) {
    let dir = TempDir::new().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    for (name, text) in [
        ("checks.json", CHECKS),
        ("comments.json", LINE_COMMENTS),
        ("reviews.json", REVIEWS),
    ] {
        std::fs::write(dir.path().join(name), text).unwrap();
    }
    let gh = bin.join("gh");
    std::fs::write(
        &gh,
        r#"#!/bin/sh
here=$(dirname "$0")/..
echo "$*" >> "$here/calls.log"
case "$*" in
  "pr view 12 --repo octo/demo --json statusCheckRollup") cat "$here/checks.json" ;;
  "run view --job 88 --repo octo/demo --log-failed") printf 'lint\tstep\terror: one\nlint\tstep\terror: two\n' ;;
  "api user --jq .login") echo me ;;
  "api repos/octo/demo/pulls/12/comments?per_page=100") cat "$here/comments.json" ;;
  "api repos/octo/demo/pulls/12/reviews?per_page=100") cat "$here/reviews.json" ;;
  *) echo "unexpected: $*" >&2; exit 1 ;;
esac
"#,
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

fn calls(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn only_the_comments_the_user_wrote_are_read() {
    let (_dir, github, _log) = made_up_gh();
    let repository = Repository::parse("octo/demo").unwrap();

    let failures = github.pull_request_failures(&repository, 12).unwrap();

    let bodies: Vec<&str> = failures
        .own_comments
        .iter()
        .map(|comment| comment.body.as_str())
        .collect();
    assert_eq!(bodies, ["名前を直す", "テストを足してください"]);
    assert_eq!(
        failures.own_comments[0].path.as_deref(),
        Some("src/main.rs")
    );
    assert_eq!(failures.own_comments[0].line, Some(12));
    assert_eq!(failures.own_comments[1].path, None);
}

#[test]
fn the_failed_checks_are_read_with_the_logs_github_actions_has() {
    let (_dir, github, _log) = made_up_gh();
    let repository = Repository::parse("octo/demo").unwrap();

    let failures = github.pull_request_failures(&repository, 12).unwrap();

    let names: Vec<&str> = failures
        .checks
        .iter()
        .map(|check| check.name.as_str())
        .collect();
    assert_eq!(names, ["lint", "ci/build"]);
    assert_eq!(
        failures.checks[0].log.as_deref(),
        Some("lint\tstep\terror: one\nlint\tstep\terror: two\n")
    );
    // A check outside GitHub Actions has no log that gh can read.
    assert_eq!(failures.checks[1].log, None);
    assert_eq!(
        failures.checks[1].url.as_deref(),
        Some("https://ci.example.com/build/5")
    );
}

#[test]
fn nothing_is_written_to_github() {
    let (_dir, github, log) = made_up_gh();
    let repository = Repository::parse("octo/demo").unwrap();

    github.pull_request_failures(&repository, 12).unwrap();

    let calls = calls(&log);
    assert_eq!(calls.len(), 5, "{calls:?}");
    for call in &calls {
        let reads = call.starts_with("pr view ")
            || call.starts_with("run view ")
            || call.starts_with("api ");
        assert!(reads, "{call}");
        for write in [
            "-X",
            "--method",
            "-f",
            "-F",
            "--field",
            "--raw-field",
            "--input",
            "create",
            "merge",
            "edit",
            "close",
            "comment",
            "review",
            "rerun",
            "graphql",
        ] {
            assert!(!call.split(' ').any(|arg| arg == write), "{call}");
        }
    }
}
