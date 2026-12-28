//! The local issues of several repositories as one list: the
//! repositories it has, and the issues a search, a filter and an order
//! leave in it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use benterm_task::{
    IssueOrder, IssueQuery, IssueRepository, ListedIssue, LocalIssue, LocalIssuePriority,
    LocalIssueState, LocalIssues, LocalIssuesError, RepositoryProblem, issue_repositories,
    listed_issues, local_issues_path, read_issue_repositories,
};

fn issue(number: u64, title: &str) -> LocalIssue {
    LocalIssue {
        number,
        title: title.to_owned(),
        state: LocalIssueState::Open,
        parent: None,
        blocked_by: Vec::new(),
        description: None,
        priority: None,
        created_at_ms: None,
        updated_at_ms: None,
        github: None,
        bot: None,
    }
}

fn shown(issues: &[ListedIssue]) -> Vec<(String, u64)> {
    issues
        .iter()
        .map(|listed| {
            let name = listed.root.file_name().unwrap().to_string_lossy();
            (name.into_owned(), listed.issue.number)
        })
        .collect()
}

fn pair(name: &str, number: u64) -> (String, u64) {
    (name.to_owned(), number)
}

/// Two repositories, `one` and `two`, each with an issue #1.
fn two_repositories() -> Vec<ListedIssue> {
    use LocalIssuePriority::{High, Low};
    let one = LocalIssues {
        issues: vec![
            LocalIssue {
                description: Some("The window freezes".to_owned()),
                priority: Some(Low),
                created_at_ms: Some(100),
                updated_at_ms: Some(900),
                ..issue(1, "Fix the build")
            },
            LocalIssue {
                priority: Some(High),
                created_at_ms: Some(300),
                updated_at_ms: Some(300),
                ..issue(2, "Write the docs")
            },
        ],
    };
    let two = LocalIssues {
        issues: vec![
            LocalIssue {
                created_at_ms: Some(200),
                updated_at_ms: Some(500),
                ..issue(1, "Fix the BUILD script")
            },
            issue(2, "Old issue"),
        ],
    };
    listed_issues(&[
        (PathBuf::from("/home/u/one"), one),
        (PathBuf::from("/home/u/two"), two),
    ])
}

#[test]
fn the_same_number_in_two_repositories_is_two_issues() {
    let issues = two_repositories();
    assert_eq!(
        shown(&issues),
        [
            pair("one", 1),
            pair("one", 2),
            pair("two", 1),
            pair("two", 2)
        ]
    );
}

#[test]
fn the_search_finds_every_word_in_the_title_or_the_description() {
    let query = IssueQuery {
        search: "build".to_owned(),
        ..IssueQuery::default()
    };
    assert_eq!(
        shown(&query.arrange(two_repositories())),
        [pair("one", 1), pair("two", 1)]
    );
    let query = IssueQuery {
        search: "  FREEZES  fix ".to_owned(),
        ..IssueQuery::default()
    };
    assert_eq!(shown(&query.arrange(two_repositories())), [pair("one", 1)]);
    let query = IssueQuery {
        search: "nothing like it".to_owned(),
        ..IssueQuery::default()
    };
    assert!(query.arrange(two_repositories()).is_empty());
    assert!(!query.shows_all());
    assert!(IssueQuery::default().shows_all());
}

#[test]
fn the_filters_keep_the_repositories_and_the_priorities_chosen() {
    let query = IssueQuery {
        repositories: BTreeSet::from([PathBuf::from("/home/u/two")]),
        ..IssueQuery::default()
    };
    assert_eq!(
        shown(&query.arrange(two_repositories())),
        [pair("two", 2), pair("two", 1)]
    );
    let query = IssueQuery {
        priorities: BTreeSet::from([Some(LocalIssuePriority::High), None]),
        ..IssueQuery::default()
    };
    assert_eq!(
        shown(&query.arrange(two_repositories())),
        [pair("one", 2), pair("two", 2), pair("two", 1)]
    );
    let query = IssueQuery {
        repositories: BTreeSet::from([PathBuf::from("/home/u/one")]),
        priorities: BTreeSet::from([None]),
        ..IssueQuery::default()
    };
    assert!(query.arrange(two_repositories()).is_empty());
}

#[test]
fn the_order_is_the_rank_the_newest_made_or_the_newest_changed() {
    let order = |order| {
        let query = IssueQuery {
            order,
            ..IssueQuery::default()
        };
        shown(&query.arrange(two_repositories()))
    };
    // By priority, and without one last; then the oldest first, and
    // one without the time it was made is the oldest.
    assert_eq!(
        order(IssueOrder::Rank),
        [
            pair("one", 2),
            pair("one", 1),
            pair("two", 2),
            pair("two", 1)
        ]
    );
    assert_eq!(
        order(IssueOrder::Created),
        [
            pair("one", 2),
            pair("two", 1),
            pair("one", 1),
            pair("two", 2)
        ]
    );
    assert_eq!(
        order(IssueOrder::Updated),
        [
            pair("one", 1),
            pair("two", 1),
            pair("one", 2),
            pair("two", 2)
        ]
    );
}

#[test]
fn an_issue_others_wait_for_comes_first_of_its_priority() {
    let issues = LocalIssues {
        issues: vec![
            issue(1, "First"),
            issue(2, "Blocker"),
            LocalIssue {
                blocked_by: vec![2],
                ..issue(3, "Waits")
            },
            LocalIssue {
                state: LocalIssueState::Closed,
                blocked_by: vec![1],
                ..issue(4, "Closed, waits no more")
            },
        ],
    };
    let listed = listed_issues(&[(PathBuf::from("/home/u/one"), issues)]);
    let waiting: Vec<usize> = listed.iter().map(|listed| listed.waiting).collect();
    assert_eq!(waiting, [0, 1, 0, 0]);
    let arranged = IssueQuery::default().arrange(listed);
    assert_eq!(arranged[0].issue.number, 2);
}

fn git_init(path: &Path) {
    let status = std::process::Command::new("git")
        .arg("init")
        .arg("-q")
        .arg(path)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap();
    assert!(status.success());
}

/// The top directory of the checkout `directory` is in, as git would
/// give it: the nearest with `.git`.
fn main_checkout(directory: &Path) -> Result<PathBuf, String> {
    directory
        .ancestors()
        .find(|path| path.join(".git").exists())
        .map(Path::to_path_buf)
        .ok_or_else(|| "not a git repository".to_owned())
}

#[test]
fn a_repository_of_the_settings_and_of_a_workspace_is_counted_once() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let (one, two) = (base.join("one"), base.join("two"));
    for repository in [&one, &two] {
        std::fs::create_dir(repository).unwrap();
        git_init(repository);
    }
    std::fs::create_dir(one.join("src")).unwrap();
    let plain = base.join("plain");
    std::fs::create_dir(&plain).unwrap();
    let gone = base.join("gone");
    let found = issue_repositories(
        &[one.clone(), gone.clone(), plain.clone()],
        &[one.join("src"), two.clone(), one.clone(), base.clone()],
        main_checkout,
    );
    assert_eq!(
        found.repositories,
        [
            IssueRepository {
                root: one.clone(),
                listed: true
            },
            IssueRepository {
                root: two.clone(),
                listed: false
            },
        ]
    );
    assert_eq!(
        found.problems,
        [
            (gone, RepositoryProblem::NoFolder),
            (
                plain,
                RepositoryProblem::NotRepository("not a git repository".to_owned())
            ),
        ]
    );
}

#[test]
fn a_repository_of_a_workspace_without_a_file_is_passed_over() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let repository = |name: &str, listed| {
        let root = base.join(name);
        std::fs::create_dir(&root).unwrap();
        IssueRepository { root, listed }
    };
    let listed_without = repository("listed", true);
    let workspace_without = repository("workspace", false);
    let broken = repository("broken", false);
    let file = local_issues_path(&broken.root);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{ not json").unwrap();
    let read =
        read_issue_repositories(&[listed_without.clone(), workspace_without, broken.clone()]);
    assert_eq!(read.len(), 2);
    assert_eq!(read[0].0, listed_without.root);
    assert_eq!(read[0].1, Err(LocalIssuesError::Missing));
    assert_eq!(read[1].0, broken.root);
    assert!(matches!(read[1].1, Err(LocalIssuesError::Invalid(_))));
}
