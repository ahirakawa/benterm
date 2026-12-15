//! Which issues are taken up, and how far, whatever they are kept in.

use std::path::Path;

use benterm_task::{
    Blocker, Closed, IssueOrigin, IssueSource, IssueTasks, Mark, NotPicked, Pickup, PickupIssue,
    PickupMode, PullRequestLink, Task, Worktree, parse_local_issues, pickup,
};

/// An issue that is taken up, with a blocker that is done.
fn issue(marks: &[Mark]) -> PickupIssue {
    PickupIssue {
        origin: IssueOrigin {
            source: IssueSource::Github,
            number: 7,
        },
        repository: "/r/benterm".into(),
        title: "Login".into(),
        body: None,
        open: true,
        marks: marks.to_vec(),
        marked_at_ms: Some(1_000),
        blocked_by: vec![Blocker {
            number: 6,
            open: false,
        }],
        pull_requests: Vec::new(),
    }
}

fn task(id: u64) -> Task {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "name": "login",
        "repository": "/r/benterm",
        "base_branch": "main",
        "base_commit": "0123456789abcdef0123456789abcdef01234567",
        "branch": "issue-7",
        "worktree": "/w/repo/login",
        "created_at_ms": 1,
    }))
    .unwrap()
}

#[test]
fn an_issue_that_misses_one_condition_is_not_taken_up_and_the_reason_is_given() {
    let none = IssueTasks::default();
    let good = issue(&[Mark::Implement]);
    assert!(pickup(&good, &none, false).is_ok());

    let closed = PickupIssue {
        open: false,
        ..good.clone()
    };
    let blocker = |number, open| Blocker { number, open };
    let blocked = PickupIssue {
        blocked_by: vec![blocker(4, true), blocker(5, false), blocker(6, true)],
        ..good.clone()
    };
    let with_pull_request = PickupIssue {
        pull_requests: vec![12],
        ..good.clone()
    };
    for (issue, reason, text) in [
        (
            issue(&[]),
            NotPicked::NotMarked,
            "it has none of benterm:plan, benterm:implement and benterm:auto",
        ),
        (
            issue(&[Mark::Implement, Mark::Proposal]),
            NotPicked::Proposal,
            "it has benterm:proposal",
        ),
        (closed, NotPicked::Closed, "it is closed"),
        (
            blocked,
            NotPicked::Blocked(vec![4, 6]),
            "it waits for #4, #6",
        ),
        (
            with_pull_request,
            NotPicked::HasPullRequests(vec![12]),
            "it already has the pull request #12",
        ),
    ] {
        assert_eq!(reason.to_string(), text);
        assert_eq!(pickup(&issue, &none, true), Err(vec![reason]));
    }

    let mut done = task(3);
    done.closed = Some(Closed::new(2, Worktree::Removed));
    let open = IssueTasks {
        open: vec![task(4)],
        closed: Vec::new(),
    };
    let closed = IssueTasks {
        open: Vec::new(),
        closed: vec![done],
    };
    for (tasks, id) in [(open, 4), (closed, 3)] {
        let reason = NotPicked::HasTasks(vec![id]);
        assert_eq!(reason.to_string(), format!("it already has the task {id}"));
        assert_eq!(pickup(&good, &tasks, true), Err(vec![reason]));
    }
}

#[test]
fn every_reason_is_given_with_the_pull_request_of_a_task() {
    let mut task = task(4);
    task.pull_request = Some(PullRequestLink {
        repository: "owner/benterm".into(),
        number: 12,
    });
    let tasks = IssueTasks {
        open: vec![task],
        closed: Vec::new(),
    };
    let mut issue = issue(&[Mark::Proposal]);
    issue.open = false;
    issue.pull_requests = vec![12];
    assert_eq!(
        pickup(&issue, &tasks, true),
        Err(vec![
            NotPicked::NotMarked,
            NotPicked::Proposal,
            NotPicked::Closed,
            NotPicked::HasTasks(vec![4]),
            NotPicked::HasPullRequests(vec![12]),
        ])
    );
}

#[test]
fn each_set_of_marks_goes_as_far_as_its_most_careful_one() {
    use Mark::{Auto, Heavy, Implement, Plan, Proposal};
    use PickupMode::{PlanOnly, WithApproval, WithoutApproval};

    // The way with and without the leave of the repository.
    for (marks, allowed, not_allowed) in [
        (vec![], None, None),
        (vec![Plan], Some(PlanOnly), Some(PlanOnly)),
        (vec![Implement], Some(WithApproval), Some(WithApproval)),
        (vec![Auto], Some(WithoutApproval), Some(WithApproval)),
        (vec![Implement, Plan], Some(PlanOnly), Some(PlanOnly)),
        (vec![Auto, Plan], Some(PlanOnly), Some(PlanOnly)),
        (
            vec![Auto, Implement],
            Some(WithApproval),
            Some(WithApproval),
        ),
        (vec![Auto, Implement, Plan], Some(PlanOnly), Some(PlanOnly)),
    ] {
        for (without_approval, mode) in [(true, allowed), (false, not_allowed)] {
            for heavy in [false, true] {
                let mut marks = marks.clone();
                if heavy {
                    marks.push(Heavy);
                }
                let decided = |marks: &[Mark]| {
                    pickup(&issue(marks), &IssueTasks::default(), without_approval)
                };
                assert_eq!(
                    decided(&marks),
                    mode.map(|mode| Pickup { mode, heavy })
                        .ok_or(vec![NotPicked::NotMarked]),
                    "{marks:?}, without approval: {without_approval}"
                );
                marks.push(Proposal);
                let reasons = decided(&marks).unwrap_err();
                assert!(reasons.contains(&NotPicked::Proposal), "{marks:?}");
            }
        }
    }
}

#[test]
fn a_local_issue_is_brought_into_the_shape() {
    let issues = parse_local_issues(
        br#"{"version": 1, "issues": [
            {"number": 1, "title": "Done", "state": "closed"},
            {"number": 2, "title": "To do"},
            {"number": 3, "title": "Login", "description": "With a name", "blocked_by": [1, 2]}
        ]}"#,
    )
    .unwrap();
    let shaped = |number, marks, at| {
        let issue = issues.issue(number).unwrap();
        PickupIssue::from_local(Path::new("/r/benterm"), &issues, issue, marks, at)
    };
    assert_eq!(
        shaped(3, vec![Mark::Plan], Some(1_000)),
        PickupIssue {
            origin: IssueOrigin {
                source: IssueSource::Local,
                number: 3,
            },
            repository: "/r/benterm".into(),
            title: "Login".into(),
            body: Some("With a name".into()),
            open: true,
            marks: vec![Mark::Plan],
            marked_at_ms: Some(1_000),
            blocked_by: vec![
                Blocker {
                    number: 1,
                    open: false,
                },
                Blocker {
                    number: 2,
                    open: true,
                },
            ],
            pull_requests: Vec::new(),
        }
    );
    assert!(!shaped(1, Vec::new(), None).open);
}
