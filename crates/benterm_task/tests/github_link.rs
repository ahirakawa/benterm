//! A local issue that points at one issue of GitHub: what is taken as
//! the issue to link, how the file keeps the link, what the prompts of
//! its work say, and that the marks hold when the link changes.

use std::path::Path;

use benterm_task::{
    GithubLink, IMPORTED_BODY_LIMIT, LinkProblem, LocalIssueChange, Mark, MarkStore, NewLocalIssue,
    change_local_issues, closes_line, imported_issue, local_issues_path, parse_github_link,
    parse_local_issues, read_local_issues, worker_first_prompt,
};

fn link(owner: &str, name: &str, number: u64) -> GithubLink {
    GithubLink::new(owner, name, number).unwrap()
}

#[test]
fn a_number_a_reference_and_a_url_are_taken_as_the_issue_to_link() {
    let own = Some("octo/app");
    for (text, expected) in [
        ("12", link("octo", "app", 12)),
        ("#12", link("octo", "app", 12)),
        ("  #12  ", link("octo", "app", 12)),
        ("other/lib#7", link("other", "lib", 7)),
        (
            "https://github.com/other/lib/issues/7",
            link("other", "lib", 7),
        ),
        (
            "https://github.com/other/lib/issues/7/",
            link("other", "lib", 7),
        ),
        (
            "https://github.com/other/lib/issues/7#issuecomment-1",
            link("other", "lib", 7),
        ),
        (
            "https://github.com/other/lib/issues/7?x=1",
            link("other", "lib", 7),
        ),
        (
            "github.com/other/my.lib/issues/7",
            link("other", "my.lib", 7),
        ),
        (
            "https://www.github.com/other/lib/issues/7",
            link("other", "lib", 7),
        ),
    ] {
        assert_eq!(parse_github_link(text, own), Ok(expected), "{text}");
    }
}

#[test]
fn what_is_no_issue_of_github_is_refused_with_why() {
    let own = Some("octo/app");
    for (text, own, expected) in [
        ("", own, LinkProblem::Empty),
        ("   ", own, LinkProblem::Empty),
        ("12", None, LinkProblem::NoRepository),
        ("#12", None, LinkProblem::NoRepository),
        (
            "https://github.com/octo/app/pull/12",
            own,
            LinkProblem::PullRequest,
        ),
        ("0", own, LinkProblem::Unreadable),
        ("-3", own, LinkProblem::Unreadable),
        ("#", own, LinkProblem::Unreadable),
        ("twelve", own, LinkProblem::Unreadable),
        ("octo/app", own, LinkProblem::Unreadable),
        ("octo/app#", own, LinkProblem::Unreadable),
        ("o/a/b#1", own, LinkProblem::Unreadable),
        ("bad owner/app#1", own, LinkProblem::Unreadable),
        ("octo/..#1", own, LinkProblem::Unreadable),
        (
            "https://gitlab.com/octo/app/issues/1",
            own,
            LinkProblem::Unreadable,
        ),
        ("https://github.com/octo/app", own, LinkProblem::Unreadable),
        (
            "https://github.com/octo/app/issues/x",
            own,
            LinkProblem::Unreadable,
        ),
        ("99999999999999999999999", own, LinkProblem::Unreadable),
    ] {
        assert_eq!(parse_github_link(text, own), Err(expected), "{text:?}");
    }
    // Each says in Japanese what to put in instead.
    for problem in [
        LinkProblem::Empty,
        LinkProblem::NoRepository,
        LinkProblem::PullRequest,
        LinkProblem::Unreadable,
    ] {
        let said = problem.japanese();
        assert!(said.ends_with('。'), "{said}");
        assert!(said.contains("Issue"), "{said}");
    }
    assert!(LinkProblem::NoRepository.japanese().contains("owner/name#"));
    assert!(
        LinkProblem::Unreadable
            .japanese()
            .contains("https://github.com/")
    );
}

#[test]
fn a_link_names_its_issue_and_says_closes_by_its_repository() {
    let linked = link("octo", "app", 12);
    assert_eq!(linked.to_string(), "octo/app#12");
    assert_eq!(linked.repository(), "octo/app");
    assert_eq!(linked.url(), "https://github.com/octo/app/issues/12");
    assert_eq!(closes_line(&linked, Some("octo/app")), "Closes #12");
    assert_eq!(closes_line(&linked, Some("Octo/App")), "Closes #12");
    assert_eq!(
        closes_line(&linked, Some("other/lib")),
        "Closes octo/app#12"
    );
    assert_eq!(closes_line(&linked, None), "Closes octo/app#12");
}

#[test]
fn the_file_keeps_the_link_and_a_file_of_before_reads_as_it_was() {
    let issues = parse_local_issues(
        br#"{"version": 1, "issues": [
            {"number": 1, "title": "Linked", "github": {"repository": "octo/app", "number": 12}},
            {"number": 2, "title": "Not linked"}
        ]}"#,
    )
    .unwrap();
    assert_eq!(
        issues.issue(1).unwrap().github,
        Some(link("octo", "app", 12))
    );
    assert_eq!(issues.issue(2).unwrap().github, None);

    for bad in [
        r#"{"repository": "octo", "number": 12}"#,
        r#"{"repository": "octo/app", "number": 0}"#,
        r#"{"repository": "bad owner/app", "number": 1}"#,
        r#"{"number": 1}"#,
    ] {
        let text = format!(
            r#"{{"version": 1, "issues": [{{"number": 1, "title": "T", "github": {bad}}}]}}"#
        );
        assert!(parse_local_issues(text.as_bytes()).is_err(), "{bad}");
    }
    // A slip of the hand is no silent missing link.
    let slip = br#"{"version": 1, "issues": [{"number": 1, "title": "T", "GitHub": {}}]}"#;
    assert!(parse_local_issues(slip).is_err());
}

fn write(root: &Path, text: &str) {
    let path = local_issues_path(root);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn a_link_is_set_and_taken_away_and_an_edit_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        r#"{"version": 1, "issues": [{"number": 1, "title": "One", "keep": true}]}"#,
    );
    let linked = link("octo", "app", 12);
    let changed = change_local_issues(
        root,
        LocalIssueChange::SetGithub {
            number: 1,
            github: Some(linked.clone()),
        },
    )
    .unwrap();
    assert_eq!(changed.number, 1);
    let issue = changed.issues.issue(1).unwrap().clone();
    assert_eq!(issue.github, Some(linked.clone()));
    assert!(issue.updated_at_ms.is_some());
    let text = std::fs::read_to_string(local_issues_path(root)).unwrap();
    assert!(text.contains("\"keep\": true"), "{text}");
    assert!(text.contains("\"repository\": \"octo/app\""), "{text}");

    // The form says nothing of the link, and leaves it as it is.
    change_local_issues(
        root,
        LocalIssueChange::Edit {
            number: 1,
            issue: NewLocalIssue {
                title: "One again".to_owned(),
                ..NewLocalIssue::default()
            },
        },
    )
    .unwrap();
    assert_eq!(
        read_local_issues(root).unwrap().issue(1).unwrap().github,
        Some(linked)
    );

    let changed = change_local_issues(
        root,
        LocalIssueChange::SetGithub {
            number: 1,
            github: None,
        },
    )
    .unwrap();
    assert_eq!(changed.issues.issue(1).unwrap().github, None);
    let text = std::fs::read_to_string(local_issues_path(root)).unwrap();
    assert!(!text.contains("github"), "{text}");

    let missing = change_local_issues(
        root,
        LocalIssueChange::SetGithub {
            number: 9,
            github: None,
        },
    );
    assert!(missing.is_err());
}

#[test]
fn the_marks_hold_when_the_link_is_set_changed_and_taken_away() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        r#"{"version": 1, "issues": [{"number": 1, "title": "One", "description": "Body"}]}"#,
    );
    let store = MarkStore::open(None);
    let shown = read_local_issues(root).unwrap().issue(1).unwrap().clone();
    store.set(root, &shown, &[Mark::Auto]).unwrap();
    let marked = store.local_issues(root).unwrap().remove(0);

    for github in [
        Some(link("octo", "app", 12)),
        Some(link("other", "lib", 3)),
        None,
    ] {
        let changed =
            change_local_issues(root, LocalIssueChange::SetGithub { number: 1, github }).unwrap();
        let now = changed.issues.issue(1).unwrap();
        assert_eq!(marked.changed(now), []);
        assert_eq!(marked.marks_for(now), [Mark::Auto]);
    }
}

#[test]
fn an_issue_of_github_is_made_local_once_with_its_title_its_body_and_the_link() {
    let linked = link("octo", "app", 12);
    let made = imported_issue(
        &linked,
        "  Fix\nthe\u{202e} login  ",
        "  The body\n\nmore  ",
    );
    assert_eq!(made.title, "Fix the login");
    assert_eq!(made.description.as_deref(), Some("The body\n\nmore"));
    assert_eq!(made.github, Some(linked.clone()));
    assert_eq!(made.priority, None);
    assert_eq!(made.parent, None);
    assert!(made.blocked_by.is_empty());

    let empty = imported_issue(&linked, "", "  ");
    assert_eq!(empty.title, "octo/app#12");
    assert_eq!(empty.description, None);

    // A long body is cut, on a character, below the limit.
    let long = "あ".repeat(IMPORTED_BODY_LIMIT);
    let cut = imported_issue(&linked, "T", &long).description.unwrap();
    assert!(cut.len() <= IMPORTED_BODY_LIMIT, "{}", cut.len());
    assert!(cut.starts_with("あああ"));
    assert!(cut.ends_with('…'));
    let title = imported_issue(&linked, &"t".repeat(2000), "").title;
    assert_eq!(title.chars().count(), benterm_task::CAPTURED_TITLE_LIMIT);

    let dir = tempfile::tempdir().unwrap();
    let made = change_local_issues(dir.path(), LocalIssueChange::Create(made)).unwrap();
    let issue = made.issues.issue(made.number).unwrap();
    assert_eq!(issue.github, Some(linked));
    assert_eq!(issue.title, "Fix the login");
}

#[test]
fn the_worker_of_a_linked_issue_is_told_to_close_it_and_no_other_is() {
    let linked = worker_first_prompt(
        "",
        "直す",
        Some(3),
        "bot-work-3",
        Some("octo/app"),
        &[],
        Some("Closes other/lib#12"),
    );
    assert!(linked.contains("Closes other/lib#12"), "{linked}");
    let rules = &linked[..linked.find("## 依頼").unwrap()];
    assert!(rules.contains("Closes other/lib#12"), "{linked}");

    let alone = worker_first_prompt(
        "",
        "直す",
        Some(3),
        "bot-work-3",
        Some("octo/app"),
        &[],
        None,
    );
    assert!(!alone.contains("Closes"), "{alone}");
    // Without a pull request there is nothing to write it in.
    let no_pull = worker_first_prompt(
        "",
        "直す",
        Some(3),
        "bot-work-3",
        None,
        &[],
        Some("Closes #1"),
    );
    assert!(!no_pull.contains("Closes"), "{no_pull}");
}
