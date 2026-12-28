//! Cleaning up the worktree of a task that is done.
//!
//! A task's worktree is a candidate when its pull request is merged, no
//! file in it has changes or is untracked, its head and its branch are
//! pushed, and no agent works in it. Cleaning up removes the worktree
//! alone, never forced, and leaves the branch. The conditions are looked
//! at again right before, so that what was written after the task became
//! a candidate is not lost. Files that git ignores, such as build output,
//! go with the worktree: that is what cleaning up is for.

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use crate::store::{self, Worktree};
use crate::{Git, Task, TaskError, TaskStore};

/// How long git may take to remove a worktree when cleaning up: one
/// with a large build output in it has many files to delete.
pub const CLEANUP_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// What the app read of the pull request of a task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullRequestSeen {
    Merged,
    /// Open, a draft, or closed without a merge.
    NotMerged,
    /// The task has none.
    Missing,
    /// gh could not tell, or has not been asked yet.
    Unread,
}

/// What the app knows of a task besides git.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CleanupFacts {
    pub pull_request: PullRequestSeen,
    /// Whether an agent of the task works, or may, in its worktree.
    pub agent_running: bool,
}

/// Why the worktree of a task is not cleaned up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotCleanable {
    /// The worktree is removed already, or gone.
    Removed,
    NoPullRequest,
    PullRequestNotMerged,
    PullRequestUnread,
    AgentRunning,
    /// Another task has the same worktree or branch now.
    Shared(u64),
    /// Files with changes, untracked files among them.
    Uncommitted(usize),
    /// Commits no remote-tracking branch has.
    NotPushed(usize),
    /// git could not tell, or refused or failed to remove the worktree.
    Failed(TaskError),
}

impl fmt::Display for NotCleanable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Removed => f.write_str("the worktree is removed already"),
            Self::NoPullRequest => f.write_str("the task has no pull request"),
            Self::PullRequestNotMerged => f.write_str("the pull request is not merged"),
            Self::PullRequestUnread => f.write_str("the pull request could not be read"),
            Self::AgentRunning => f.write_str("an agent works in the worktree"),
            Self::Shared(other) => write!(f, "the task {other} has the same worktree or branch"),
            Self::Uncommitted(1) => f.write_str("1 file has uncommitted changes"),
            Self::Uncommitted(n) => write!(f, "{n} files have uncommitted changes"),
            Self::NotPushed(1) => f.write_str("1 commit is not pushed"),
            Self::NotPushed(n) => write!(f, "{n} commits are not pushed"),
            Self::Failed(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for NotCleanable {}

impl From<TaskError> for NotCleanable {
    fn from(error: TaskError) -> Self {
        Self::Failed(error)
    }
}

/// Whether the worktree of the task `id` of `tasks` can be cleaned up.
/// Nothing is written, not even git's index.
pub fn cleanup_check(
    git: &Git,
    tasks: &[Task],
    id: u64,
    facts: CleanupFacts,
) -> Result<(), NotCleanable> {
    let task = tasks
        .iter()
        .find(|task| task.id == id)
        .ok_or_else(|| store::no_task(id))?;
    let removed = |task: &Task| {
        task.closed
            .as_ref()
            .is_some_and(|closed| closed.worktree == Worktree::Removed)
    };
    if removed(task) || task.worktree.symlink_metadata().is_err() {
        return Err(NotCleanable::Removed);
    }
    match facts.pull_request {
        PullRequestSeen::Merged => {}
        PullRequestSeen::NotMerged => return Err(NotCleanable::PullRequestNotMerged),
        PullRequestSeen::Missing => return Err(NotCleanable::NoPullRequest),
        PullRequestSeen::Unread => return Err(NotCleanable::PullRequestUnread),
    }
    if facts.agent_running {
        return Err(NotCleanable::AgentRunning);
    }
    let shared = tasks.iter().find(|other| {
        other.id != id
            && !removed(other)
            && other.repository == task.repository
            && (other.worktree == task.worktree || other.branch == task.branch)
    });
    if let Some(other) = shared {
        return Err(NotCleanable::Shared(other.id));
    }
    let risk = git.at_risk(task)?;
    if risk.uncommitted > 0 {
        return Err(NotCleanable::Uncommitted(risk.uncommitted));
    }
    match git.unpushed(task)? {
        0 => Ok(()),
        commits => Err(NotCleanable::NotPushed(commits)),
    }
}

/// Removes the worktree of the task `id` when [`cleanup_check`] says it
/// can, looking once more, and marks the task closed with it removed.
/// The branch stays.
pub fn clean_up(
    git: &Git,
    store: &TaskStore,
    id: u64,
    facts: CleanupFacts,
) -> Result<Task, NotCleanable> {
    let tasks = store.tasks()?;
    cleanup_check(git, &tasks, id, facts)?;
    let task = tasks
        .iter()
        .find(|task| task.id == id)
        .ok_or_else(|| store::no_task(id))?;
    git.remove_worktree_only(task)?;
    Ok(store.set_closed(id, store::closed_now(Worktree::Removed))?)
}

/// When each task became a candidate, for cleaning up by itself. Kept
/// in memory only: after a restart the time starts again.
#[derive(Clone, Debug, Default)]
pub struct CleanupClock {
    /// Milliseconds since 1970, by the task's number.
    since: BTreeMap<u64, u64>,
}

impl CleanupClock {
    /// The tasks that are candidates now, at `now_ms`. One that is not
    /// any more is forgotten.
    pub fn update(&mut self, candidates: &[u64], now_ms: u64) {
        self.since.retain(|id, _| candidates.contains(id));
        for id in candidates {
            self.since.entry(*id).or_insert(now_ms);
        }
    }

    /// Since when the task `id` is a candidate.
    pub fn since(&self, id: u64) -> Option<u64> {
        self.since.get(&id).copied()
    }

    /// The candidates to clean up at `now_ms`: none unless cleaning up
    /// by itself is `on`, and only those that have been candidates for
    /// `after_ms`.
    pub fn due(&self, on: bool, after_ms: u64, now_ms: u64) -> Vec<u64> {
        if !on {
            return Vec::new();
        }
        self.since
            .iter()
            .filter(|(_, since)| now_ms.saturating_sub(**since) >= after_ms)
            .map(|(id, _)| *id)
            .collect()
    }
}
