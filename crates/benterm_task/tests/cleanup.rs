//! Cleaning up the worktree of a task that is done: only when its pull
//! request is merged, nothing in the worktree is uncommitted, its head
//! is pushed and no agent works in it. Against a real git repository
//! with a remote of its own.

mod common;

use std::path::Path;
use std::time::Duration;

use benterm_task::{
    CleanupClock, CleanupFacts, Git, NewTask, NotCleanable, PullRequestSeen, Task, TaskStore,
    Worktree, clean_up, cleanup_check, close, create,
};
use common::{Repo, branches, commit, git, repo, worktrees};

fn store(repo: &Repo) -> TaskStore {
    TaskStore::open(Some(&repo.dir.path().join("state/tasks.json")))
}

/// What the app knows of a task that is done: a merged pull request and
/// no agent at work.
const DONE: CleanupFacts = CleanupFacts {
    pull_request: PullRequestSeen::Merged,
    agent_running: false,
};

/// A repository with a remote, and a task whose branch has a commit that
/// is pushed there.
fn pushed_task(repo: &Repo, store: &TaskStore) -> Task {
    let remote = repo.dir.path().join("remote.git");
    git(
        repo.dir.path(),
        &["init", "-q", "--bare", remote.to_str().unwrap()],
    );
    git(
        &repo.path,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(&repo.path, &["push", "-q", "origin", "main"]);
    let task = create(
        &Git::default(),
        store,
        NewTask {
            directory: repo.path.clone(),
            name: "kanban".to_owned(),
            branch: None,
            role: None,
            issue: None,
            batch: None,
            root: repo.root.clone(),
        },
    )
    .unwrap();
    commit(&task.worktree, "kanban.rs", "fn main() {}\n");
    git(&task.worktree, &["push", "-q", "origin", "kanban"]);
    task
}

fn listed(repo: &Repo, worktree: &Path) -> bool {
    let list = git(&repo.path, &["worktree", "list", "--porcelain"]);
    list.lines()
        .any(|line| line == format!("worktree {}", worktree.display()))
}

#[test]
fn a_done_task_is_cleaned_up_and_its_branch_stays() {
    let repo = repo();
    let store = store(&repo);
    let task = pushed_task(&repo, &store);
    // Build output that git ignores goes with the worktree.
    std::fs::write(task.worktree.join(".gitignore"), "target/\n").unwrap();
    git(&task.worktree, &["add", ".gitignore"]);
    git(&task.worktree, &["commit", "-q", "-m", "ignore"]);
    git(&task.worktree, &["push", "-q", "origin", "kanban"]);
    std::fs::create_dir(task.worktree.join("target")).unwrap();
    std::fs::write(task.worktree.join("target/big.o"), "built").unwrap();
    let git_ = Git::default();

    assert_eq!(
        cleanup_check(&git_, &store.tasks().unwrap(), task.id, DONE),
        Ok(())
    );
    let cleaned = clean_up(&git_, &store, task.id, DONE).unwrap();

    assert!(!task.worktree.exists());
    assert_eq!(worktrees(&repo.path), 1);
    assert_eq!(branches(&repo.path), ["kanban", "main"]);
    assert_eq!(
        cleaned.closed.map(|closed| closed.worktree),
        Some(Worktree::Removed)
    );
    assert_eq!(
        cleanup_check(&git_, &store.tasks().unwrap(), task.id, DONE),
        Err(NotCleanable::Removed)
    );
}

#[test]
fn a_task_closed_with_its_worktree_kept_is_cleaned_up_too() {
    let repo = repo();
    let store = store(&repo);
    let task = pushed_task(&repo, &store);
    let git_ = Git::default();
    close(&git_, &store, task.id, None).unwrap();

    clean_up(&git_, &store, task.id, DONE).unwrap();

    assert!(!task.worktree.exists());
    assert_eq!(branches(&repo.path), ["kanban", "main"]);
}

/// Each condition that does not hold, on its own: the task is no
/// candidate, and cleaning it up leaves the worktree as it was.
#[test]
fn a_task_that_misses_one_condition_is_not_cleaned_up() {
    let facts = |pull_request, agent_running| CleanupFacts {
        pull_request,
        agent_running,
    };
    type Spoil = fn(&Task);
    type Expected = fn(&NotCleanable) -> bool;
    let cases: [(&str, CleanupFacts, Spoil, Expected); 7] = [
        (
            "closed without a merge",
            facts(PullRequestSeen::NotMerged, false),
            |_| {},
            |why| *why == NotCleanable::PullRequestNotMerged,
        ),
        (
            "no pull request",
            facts(PullRequestSeen::Missing, false),
            |_| {},
            |why| *why == NotCleanable::NoPullRequest,
        ),
        (
            "gh could not read it",
            facts(PullRequestSeen::Unread, false),
            |_| {},
            |why| *why == NotCleanable::PullRequestUnread,
        ),
        (
            "an agent at work",
            facts(PullRequestSeen::Merged, true),
            |_| {},
            |why| *why == NotCleanable::AgentRunning,
        ),
        (
            "a changed file",
            DONE,
            |task| std::fs::write(task.worktree.join("kanban.rs"), "changed\n").unwrap(),
            |why| *why == NotCleanable::Uncommitted(1),
        ),
        (
            "an untracked file",
            DONE,
            |task| std::fs::write(task.worktree.join("notes.md"), "draft\n").unwrap(),
            |why| *why == NotCleanable::Uncommitted(1),
        ),
        (
            "a commit that is not pushed",
            DONE,
            |task| {
                commit(&task.worktree, "more.rs", "\n");
            },
            |why| *why == NotCleanable::NotPushed(1),
        ),
    ];
    for (what, facts, spoil, expected) in cases {
        let repo = repo();
        let store = store(&repo);
        let task = pushed_task(&repo, &store);
        spoil(&task);
        let git_ = Git::default();

        let checked = cleanup_check(&git_, &store.tasks().unwrap(), task.id, facts);
        let cleaned = clean_up(&git_, &store, task.id, facts);

        let why = checked.expect_err(what);
        assert!(expected(&why), "{what}: {why:?}");
        assert!(cleaned.is_err(), "{what}");
        assert!(task.worktree.join("kanban.rs").exists(), "{what}");
        assert!(listed(&repo, &task.worktree), "{what}");
        assert_eq!(store.task(task.id).unwrap().unwrap().closed, None, "{what}");
    }
}

/// The conditions are looked at again right before the worktree is
/// removed: a file written after the task became a candidate stops it.
#[test]
fn a_file_written_after_the_task_became_a_candidate_stops_the_cleanup() {
    let repo = repo();
    let store = store(&repo);
    let task = pushed_task(&repo, &store);
    let git_ = Git::default();
    assert_eq!(
        cleanup_check(&git_, &store.tasks().unwrap(), task.id, DONE),
        Ok(())
    );

    std::fs::write(task.worktree.join("notes.md"), "written later\n").unwrap();
    let cleaned = clean_up(&git_, &store, task.id, DONE);

    assert_eq!(cleaned.unwrap_err(), NotCleanable::Uncommitted(1));
    assert_eq!(
        std::fs::read_to_string(task.worktree.join("notes.md")).unwrap(),
        "written later\n"
    );
    assert!(listed(&repo, &task.worktree));
}

/// A `PATH` on which `git` is a script that runs `before` ahead of every
/// `git worktree remove`, with the worktree's path as `$6`.
fn git_with(repo: &Repo, before: &str) -> Git {
    use std::os::unix::fs::PermissionsExt;
    let bin = repo.dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let script = format!(
        "#!/bin/sh\nif [ \"$3\" = worktree ] && [ \"$4\" = remove ]; then\n  {before}\nfi\n\
         exec /usr/bin/git \"$@\"\n"
    );
    std::fs::write(bin.join("git"), script).unwrap();
    std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
    Git {
        path: Some(format!("{}:/usr/bin:/bin", bin.display()).into()),
        restrict_programs: false,
        ..Git::default()
    }
}

/// A file written between the last look and the removal: git refuses,
/// as nothing forces it, and the reason is given.
#[test]
fn a_file_written_right_before_the_removal_makes_git_refuse() {
    let repo = repo();
    let store = store(&repo);
    let task = pushed_task(&repo, &store);
    let git_ = git_with(&repo, "echo late > \"$6/late.md\"");

    let cleaned = clean_up(&git_, &store, task.id, DONE);

    let why = cleaned.unwrap_err();
    assert!(matches!(why, NotCleanable::Failed(_)), "{why:?}");
    assert!(why.to_string().contains("untracked"), "{why}");
    assert!(task.worktree.join("late.md").exists());
    assert!(listed(&repo, &task.worktree));
    assert_eq!(store.task(task.id).unwrap().unwrap().closed, None);
}

/// git stopped part of the way: what is left is said, and the task is
/// not taken for cleaned up.
#[test]
fn a_removal_that_times_out_says_what_is_left() {
    let repo = repo();
    let store = store(&repo);
    let task = pushed_task(&repo, &store);
    let git_ = Git {
        timeout: Duration::from_secs(2),
        ..git_with(&repo, "rm -f \"$6/kanban.rs\"; sleep 10")
    };

    let cleaned = clean_up(&git_, &store, task.id, DONE);

    let why = cleaned.unwrap_err().to_string();
    assert!(why.contains("timed out"), "{why}");
    assert!(why.contains(task.worktree.to_str().unwrap()), "{why}");
    assert!(why.contains("folder"), "{why}");
    assert!(why.contains("git still lists"), "{why}");
    assert!(task.worktree.join("README.md").exists());
    assert_eq!(store.task(task.id).unwrap().unwrap().closed, None);
}

const HOUR_MS: u64 = 60 * 60 * 1000;

#[test]
fn nothing_is_due_while_cleaning_up_by_itself_is_off() {
    let mut clock = CleanupClock::default();
    clock.update(&[1, 2], 0);

    assert_eq!(clock.due(false, HOUR_MS, 0), Vec::<u64>::new());
    assert_eq!(clock.due(false, HOUR_MS, 100 * HOUR_MS), Vec::<u64>::new());
}

#[test]
fn a_candidate_is_due_once_it_has_been_one_for_the_time_set() {
    let mut clock = CleanupClock::default();
    clock.update(&[1], 0);
    clock.update(&[1, 2], HOUR_MS / 2);

    assert_eq!(clock.due(true, HOUR_MS, HOUR_MS - 1), Vec::<u64>::new());
    assert_eq!(clock.due(true, HOUR_MS, HOUR_MS), vec![1]);
    assert_eq!(clock.since(2), Some(HOUR_MS / 2));
    // A task that stops being a candidate starts again from nothing.
    clock.update(&[2], HOUR_MS);
    clock.update(&[1, 2], 2 * HOUR_MS);
    assert_eq!(clock.due(true, HOUR_MS, 2 * HOUR_MS), vec![2]);
}
