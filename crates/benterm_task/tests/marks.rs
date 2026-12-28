//! The marks of the local issues: kept outside of the repository with
//! what the user confirmed, and no longer good once the issue says
//! something else.

mod common;

use std::path::Path;

use benterm_task::{
    Git, InGit, IssueSource, IssueTasks, LocalIssue, LocalIssues, Mark, MarkStore, MarkedPart,
    NotPicked, PickupIssue, PickupMode, local_issues_path, marks_path_beside, parse_local_issues,
    pickup, read_local_issues,
};
use common::{git, repo};

const REPOSITORY: &str = "/r/benterm";

fn issues(text: &str) -> LocalIssues {
    parse_local_issues(text.as_bytes()).unwrap()
}

fn sample() -> LocalIssues {
    issues(
        r#"{"version": 1, "issues": [
            {"number": 1, "title": "First", "state": "closed"},
            {"number": 2, "title": "Second", "state": "closed"},
            {"number": 3, "title": "Login", "description": "One\nTwo", "blocked_by": [1, 2]}
        ]}"#,
    )
}

/// The issue as [`pickup`] gets it, with the marks of the store that
/// hold for it.
fn to_pick_up(store: &MarkStore, issues: &LocalIssues, issue: &LocalIssue) -> PickupIssue {
    let repository = Path::new(REPOSITORY);
    let marked = store.local_issues(repository).unwrap();
    let marked = marked
        .iter()
        .find(|marked| marked.issue.number == issue.number);
    let marks = marked.map_or(Vec::new(), |marked| marked.marks_for(issue).to_vec());
    let at = marked.map(|marked| marked.marked_at_ms);
    PickupIssue::from_local(repository, issues, issue, marks, at)
}

#[test]
fn marks_are_still_there_after_a_restart_with_what_was_confirmed() {
    let dir = tempfile::tempdir().unwrap();
    let path = marks_path_beside(&dir.path().join("state/session.json"));
    assert_eq!(path, dir.path().join("state/issue-marks.json"));
    let repository = Path::new(REPOSITORY);
    let issues = sample();
    let login = issues.issue(3).unwrap();

    let store = MarkStore::open(Some(&path));
    assert_eq!(store.local_issues(repository).unwrap(), []);
    let marks = [Mark::Auto, Mark::Heavy];
    store.set(repository, login, &marks).unwrap();
    // The same number of another repository is another issue.
    let other = Path::new("/r/other");
    store.set(other, login, &[Mark::Plan]).unwrap();
    drop(store);

    let store = MarkStore::open(Some(&path));
    let marked = store.local_issues(repository).unwrap();
    assert_eq!(marked.len(), 1);
    let marked = &marked[0];
    assert_eq!(marked.issue.source, IssueSource::Local);
    assert_eq!(marked.issue.number, 3);
    assert_eq!(marked.marks, marks);
    assert!(marked.marked_at_ms > 0);
    assert_eq!(marked.title, "Login");
    assert_eq!(marked.description.as_deref(), Some("One\nTwo"));
    assert_eq!(marked.blocked_by, [1, 2]);
    assert_eq!(marked.marks_for(login), marks);
    let taken = pickup(
        &to_pick_up(&store, &issues, login),
        &IssueTasks::default(),
        true,
    );
    assert_eq!(taken.unwrap().mode, PickupMode::WithoutApproval);

    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    // Marked anew, the issue has the new marks alone, and without any it
    // is out of the file.
    store.set(repository, login, &[Mark::Plan]).unwrap();
    assert_eq!(
        store.local_issues(repository).unwrap()[0].marks,
        [Mark::Plan]
    );
    store.set(repository, login, &[]).unwrap();
    assert_eq!(store.local_issues(repository).unwrap(), []);
    assert_eq!(store.local_issues(other).unwrap().len(), 1);
}

#[test]
fn a_mark_no_longer_holds_once_the_title_the_description_or_the_blockers_change() {
    let store = MarkStore::open(None);
    let repository = Path::new(REPOSITORY);
    let issues = sample();
    let login = issues.issue(3).unwrap();
    store.set(repository, login, &[Mark::Implement]).unwrap();
    let marked = store.local_issues(repository).unwrap().remove(0);

    let with = |change: &dyn Fn(&mut LocalIssue)| {
        let mut issue = login.clone();
        change(&mut issue);
        issue
    };
    for (now, changed) in [
        (
            with(&|issue| issue.title = "Logout".into()),
            vec![MarkedPart::Title],
        ),
        (
            with(&|issue| issue.description = Some("One\nThree".into())),
            vec![MarkedPart::Description],
        ),
        (
            with(&|issue| issue.description = None),
            vec![MarkedPart::Description],
        ),
        (
            with(&|issue| issue.blocked_by = vec![1]),
            vec![MarkedPart::BlockedBy],
        ),
        (
            with(&|issue| {
                issue.title = "Logout".into();
                issue.blocked_by = Vec::new();
            }),
            vec![MarkedPart::Title, MarkedPart::BlockedBy],
        ),
    ] {
        assert_eq!(marked.changed(&now), changed);
        assert_eq!(marked.marks_for(&now), []);
        let seen = to_pick_up(&store, &issues, &now);
        assert_eq!(
            pickup(&seen, &IssueTasks::default(), true),
            Err(vec![NotPicked::NotMarked])
        );
    }

    // The order of the blockers and the parent are not what was confirmed.
    let same = with(&|issue| {
        issue.blocked_by = vec![2, 1];
        issue.parent = Some(1);
    });
    assert_eq!(marked.changed(&same), []);
    assert_eq!(marked.marks_for(&same), [Mark::Implement]);
}

#[test]
fn an_issue_or_a_mark_written_into_the_file_of_the_repository_is_not_marked() {
    let repo = repo();
    let file = local_issues_path(&repo.path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        r#"{"version": 1, "marks": [{"number": 1, "marks": ["auto"]}], "issues": [
            {"number": 1, "title": "Written by an agent"},
            {"number": 2, "title": "Marked by an agent", "marks": ["auto"], "mark": "auto",
             "labels": ["benterm:auto"], "marked_at_ms": 1}
        ]}"#,
    )
    .unwrap();
    // A marks file of the repository is not the one that is read.
    std::fs::write(
        repo.path.join(".benterm/issue-marks.json"),
        format!(
            r#"{{"version": 1, "issues": [{{"repository": {REPOSITORY:?},
                "issue": {{"source": "local", "number": 1}}, "marks": ["auto"],
                "marked_at_ms": 1, "title": "Written by an agent"}}]}}"#
        ),
    )
    .unwrap();
    let store = MarkStore::open(Some(&repo.dir.path().join("state/issue-marks.json")));
    let issues = read_local_issues(&repo.path).unwrap();
    assert_eq!(issues.issues.len(), 2);
    for issue in &issues.issues {
        let seen = to_pick_up(&store, &issues, issue);
        assert_eq!(seen.marks, []);
        assert_eq!(
            pickup(&seen, &IssueTasks::default(), true),
            Err(vec![NotPicked::NotMarked])
        );
    }
}

#[test]
fn a_marks_file_that_cannot_be_read_is_left_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("issue-marks.json");
    let store = MarkStore::open(Some(&path));
    let issues = sample();
    for (text, why) in [
        ("{ not json", "the marks file issue-marks.json is damaged"),
        (r#"{"version": 2, "issues": []}"#, "from a newer Benterm"),
    ] {
        std::fs::write(&path, text).unwrap();
        let repository = Path::new(REPOSITORY);
        let error = store.local_issues(repository).unwrap_err().to_string();
        assert!(error.contains(why), "{error}");
        store
            .set(repository, issues.issue(3).unwrap(), &[Mark::Plan])
            .unwrap_err();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }
}

#[test]
fn git_says_whether_the_issues_file_can_get_into_a_commit() {
    let repo = repo();
    let file = Path::new(".benterm/issues.json");
    let in_git = || Git::default().in_git(&repo.path, file).unwrap();
    std::fs::create_dir(repo.path.join(".benterm")).unwrap();
    std::fs::write(repo.path.join(file), r#"{"version": 1, "issues": []}"#).unwrap();
    assert_eq!(in_git(), InGit::NotIgnored);

    std::fs::write(
        repo.path.join(".git/info/exclude"),
        "/.benterm/issues.json\n",
    )
    .unwrap();
    assert_eq!(in_git(), InGit::Ignored);

    // Ignoring a file does not take it out of the index.
    git(&repo.path, &["add", "-f", ".benterm/issues.json"]);
    assert_eq!(in_git(), InGit::Tracked);

    let outside = tempfile::tempdir().unwrap();
    assert!(Git::default().in_git(outside.path(), file).is_err());
}

#[test]
fn marks_hold_after_the_priority_and_the_times_of_the_issue_change() {
    use benterm_task::{LocalIssueChange, LocalIssuePriority, NewLocalIssue, change_local_issues};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let new = NewLocalIssue {
        title: "Login".to_owned(),
        description: Some("Body".to_owned()),
        ..NewLocalIssue::default()
    };
    change_local_issues(root, LocalIssueChange::Create(new.clone())).unwrap();
    let store = MarkStore::open(None);
    let shown = read_local_issues(root).unwrap().issue(1).unwrap().clone();
    store.set(root, &shown, &[Mark::Implement]).unwrap();

    std::thread::sleep(std::time::Duration::from_millis(5));
    change_local_issues(
        root,
        LocalIssueChange::SetPriority {
            number: 1,
            priority: Some(LocalIssuePriority::High),
        },
    )
    .unwrap();
    // The form saves the issue as it was, with another priority.
    let edited = NewLocalIssue {
        priority: Some(LocalIssuePriority::Low),
        ..new
    };
    let changed = change_local_issues(
        root,
        LocalIssueChange::Edit {
            number: 1,
            issue: edited,
        },
    )
    .unwrap();
    let now = changed.issues.issue(1).unwrap();
    assert_eq!(now.priority, Some(LocalIssuePriority::Low));
    assert_ne!(now.updated_at_ms, shown.updated_at_ms);

    let marked = store.local_issues(root).unwrap();
    assert_eq!(marked[0].changed(now), []);
    assert_eq!(marked[0].marks_for(now), [Mark::Implement]);
}
