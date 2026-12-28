//! An issue written down from outside the Issues tab: from the line of
//! the window or from `benterm issue add`. Its title and description are
//! checked as the form checks them, with a limit on their length.

use benterm_task::{
    CAPTURED_DESCRIPTION_LIMIT, CAPTURED_TITLE_LIMIT, CaptureProblem, LocalIssueChange,
    NewLocalIssue, captured_issue, change_local_issues,
};

#[test]
fn a_title_alone_is_an_issue_without_a_priority_and_a_place() {
    assert_eq!(
        captured_issue("  Fix the scroll  ", None),
        Ok(NewLocalIssue {
            title: "Fix the scroll".into(),
            ..NewLocalIssue::default()
        })
    );
}

#[test]
fn a_description_is_trimmed_and_an_empty_one_is_none() {
    let issue = captured_issue("Fix", Some("\n  It jumps.\n\n")).unwrap();
    assert_eq!(issue.description.as_deref(), Some("It jumps."));
    let issue = captured_issue("Fix", Some(" \n ")).unwrap();
    assert_eq!(issue.description, None);
}

#[test]
fn an_empty_title_is_refused() {
    assert_eq!(captured_issue("   ", None), Err(CaptureProblem::NoTitle));
    assert_eq!(
        captured_issue("", Some("text")),
        Err(CaptureProblem::NoTitle)
    );
}

#[test]
fn a_title_of_more_than_one_line_is_refused() {
    assert_eq!(
        captured_issue("one\ntwo", None),
        Err(CaptureProblem::TitleLines)
    );
}

#[test]
fn a_title_or_a_description_over_the_limit_is_refused() {
    let longest = "あ".repeat(CAPTURED_TITLE_LIMIT);
    assert!(captured_issue(&longest, None).is_ok());
    let longer = "あ".repeat(CAPTURED_TITLE_LIMIT + 1);
    assert_eq!(
        captured_issue(&longer, None),
        Err(CaptureProblem::TitleTooLong)
    );

    let longest = "a".repeat(CAPTURED_DESCRIPTION_LIMIT);
    assert!(captured_issue("Fix", Some(&longest)).is_ok());
    let longer = "a".repeat(CAPTURED_DESCRIPTION_LIMIT + 1);
    assert_eq!(
        captured_issue("Fix", Some(&longer)),
        Err(CaptureProblem::DescriptionTooLong)
    );
}

#[test]
fn each_problem_is_said_in_english_and_in_japanese() {
    for problem in [
        CaptureProblem::NoTitle,
        CaptureProblem::TitleLines,
        CaptureProblem::TitleTooLong,
        CaptureProblem::DescriptionTooLong,
    ] {
        assert!(problem.to_string().is_ascii(), "{problem:?}");
        assert!(!problem.japanese().is_ascii(), "{problem:?}");
    }
}

#[test]
fn a_captured_issue_is_made_with_the_next_number() {
    let dir = tempfile::tempdir().unwrap();
    let issue = captured_issue("First", None).unwrap();
    let made = change_local_issues(dir.path(), LocalIssueChange::Create(issue)).unwrap();
    assert_eq!(made.number, 1);
    let made = made.issues.issue(1).unwrap();
    assert_eq!(made.priority, None);
    assert_eq!(made.parent, None);
    assert!(made.blocked_by.is_empty());
}
