//! Cleaning up the worktrees of tasks that are done.
//!
//! Every [`CLEANUP_INTERVAL`] the window looks for the tasks whose
//! worktree can be cleaned up, as [`benterm_task::cleanup_check`] says:
//! the pull request is merged, as `gh` reads it, nothing in the worktree
//! is uncommitted or unpushed, and no agent works there. An agent works
//! in the worktree of a task as long as a workspace shows the task, or a
//! terminal works in it: one of a pane of any workspace, or one behind
//! the window, as `benterm agent run --cwd` starts. So such a task is
//! never a candidate, and it is looked at again right before cleaning
//! up. The workers of bots are left as they are.
//!
//! The kanban marks the candidates and has a button that cleans them all
//! up. With `clean_up` in `[worktrees]`, the window cleans up by itself
//! each one that has been a candidate for `clean_up_after_minutes`.
//! What was cleaned up, and what was not and why, goes to the
//! notifications and their list.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use benterm_github::PullRequestState;
use benterm_task::{
    CLEANUP_TIMEOUT, CleanupClock, CleanupFacts, Git, NotCleanable, PullRequestLink,
    PullRequestSeen, Task, Worktree, clean_up, cleanup_check,
};
use gpui::{App, AppContext, Context, Task as GpuiTask, Window};

use crate::BentermWindow;
use crate::toast::ToastKind;

/// How often the window looks for worktrees to clean up.
pub const CLEANUP_INTERVAL: Duration = Duration::from_secs(120);

/// What the window keeps for cleaning up worktrees.
#[derive(Default)]
pub(crate) struct WorktreeCleanup {
    clock: CleanupClock,
    /// The tasks whose worktree can be cleaned up, as last looked at.
    candidates: BTreeSet<u64>,
    /// The tasks whose pull request was read as merged: it stays so.
    merged: BTreeSet<u64>,
    /// Whether a look is under way.
    looking: bool,
    /// Whether a cleanup is under way.
    cleaning: bool,
    ticker: Option<GpuiTask<()>>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// Why the worktree of a task was not cleaned up, as the notification
/// says it.
fn not_cleaned(why: &NotCleanable) -> String {
    match why {
        NotCleanable::Removed => "worktree はもうありません。".to_owned(),
        NotCleanable::NoPullRequest => "タスクに PR がありません。".to_owned(),
        NotCleanable::PullRequestNotMerged => "PR がマージされていません。".to_owned(),
        NotCleanable::PullRequestUnread => "PR の状態を gh で読めませんでした。".to_owned(),
        NotCleanable::AgentRunning => {
            "ワークスペースが開いているか、worktree の中で動いている端末があります。".to_owned()
        }
        NotCleanable::Shared(other) => {
            format!("タスク {other} が同じ worktree かブランチを使っています。")
        }
        NotCleanable::Uncommitted(files) => {
            format!("commit していないファイルが {files} 件あります。")
        }
        NotCleanable::NotPushed(commits) => {
            format!("push していない commit が {commits} 件あります。")
        }
        NotCleanable::Failed(error) => format!("git が止めました（{error}）。"),
    }
}

impl BentermWindow {
    /// Looks for worktrees to clean up every [`CLEANUP_INTERVAL`] while
    /// the window is open.
    pub(crate) fn watch_worktree_cleanup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.worktree_cleanup.ticker = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(CLEANUP_INTERVAL).await;
                if this
                    .update(cx, |this, cx| this.look_for_worktree_cleanup(cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    /// The tasks whose worktree can be cleaned up, as last looked at.
    pub fn worktree_cleanup_candidates(&self) -> Vec<u64> {
        self.worktree_cleanup.candidates.iter().copied().collect()
    }

    /// Whether an agent may work in the worktree of `task`: a workspace
    /// shows the task, a terminal works in the worktree, or it is the
    /// task of a bot's worker, which is left as it is.
    fn task_in_use(&self, task: &Task, terminals: &[PathBuf]) -> bool {
        let inside = |directory: &PathBuf| {
            directory.starts_with(&task.worktree)
                || task
                    .worktree
                    .canonicalize()
                    .is_ok_and(|real| directory.starts_with(real))
        };
        self.workspace_of_task(task.id).is_some()
            || self.bot_work.has_task(task.id)
            || terminals.iter().any(inside)
    }

    /// The working directories of every terminal: those of the panes of
    /// every workspace and those behind the window, both that of the
    /// program each started and that of the program in front.
    fn terminal_directories(&self, cx: &App) -> Vec<PathBuf> {
        let mut views = Vec::new();
        for workspace in self.workspaces.iter() {
            let tabs = workspace.content().tabs.read(cx);
            for tab in tabs.tabs() {
                let Some(grid) = tabs.grid(tab) else {
                    continue;
                };
                let grid = grid.read(cx);
                views.extend(
                    grid.panes()
                        .into_iter()
                        .filter_map(|id| grid.terminal(id).cloned()),
                );
            }
        }
        views.extend(
            self.agents
                .terminals_behind()
                .into_iter()
                .map(|(_, view)| view),
        );
        views
            .iter()
            .flat_map(|view| {
                let view = view.read(cx);
                [
                    view.working_directory(),
                    view.foreground_working_directory(),
                ]
            })
            .flatten()
            .collect()
    }

    /// The tasks whose worktree is there and is no one's now.
    fn cleanup_subjects(&self, cx: &App) -> Vec<Task> {
        let terminals = self.terminal_directories(cx);
        let kept = |task: &Task| {
            task.closed
                .as_ref()
                .is_none_or(|closed| closed.worktree == Worktree::Kept)
        };
        self.tasks()
            .into_iter()
            .map(|row| row.task)
            .filter(|task| kept(task) && !self.task_in_use(task, &terminals))
            .collect()
    }

    /// Looks for the worktrees that can be cleaned up, and cleans up
    /// those that are due when that is turned on.
    pub fn look_for_worktree_cleanup(&mut self, cx: &mut Context<Self>) {
        if self.worktree_cleanup.looking || self.worktree_cleanup.cleaning {
            return;
        }
        self.worktree_cleanup.looking = true;
        let subjects = self.cleanup_subjects(cx);
        let merged = self.worktree_cleanup.merged.clone();
        let git = self.git(self.shells.as_ref());
        let github = self.github(self.shells.as_ref());
        let store = self.board_task_store();
        let looked = cx.background_spawn(async move {
            let Ok(tasks) = store.tasks() else {
                return (Vec::new(), Vec::new());
            };
            let mut newly_merged = Vec::new();
            let mut candidates = Vec::new();
            for task in subjects {
                let seen = if merged.contains(&task.id) {
                    PullRequestSeen::Merged
                } else {
                    let seen = pull_request_seen(&github, &store, &task);
                    if seen == PullRequestSeen::Merged {
                        newly_merged.push(task.id);
                    }
                    seen
                };
                let facts = CleanupFacts {
                    pull_request: seen,
                    agent_running: false,
                };
                if cleanup_check(&git, &tasks, task.id, facts).is_ok() {
                    candidates.push(task.id);
                }
            }
            (newly_merged, candidates)
        });
        cx.spawn(async move |this, cx| {
            let (newly_merged, candidates) = looked.await;
            let _ = this.update(cx, |this, cx| {
                let cleanup = &mut this.worktree_cleanup;
                cleanup.looking = false;
                cleanup.merged.extend(newly_merged);
                // A task that was given a workspace or a terminal
                // meanwhile is not one.
                let terminals = this.terminal_directories(cx);
                let tasks: Vec<Task> = this.tasks().into_iter().map(|row| row.task).collect();
                let candidates: Vec<u64> = candidates
                    .into_iter()
                    .filter(|id| {
                        tasks
                            .iter()
                            .find(|task| task.id == *id)
                            .is_some_and(|task| !this.task_in_use(task, &terminals))
                    })
                    .collect();
                let now = now_ms();
                let cleanup = &mut this.worktree_cleanup;
                cleanup.clock.update(&candidates, now);
                cleanup.candidates = candidates.into_iter().collect();
                let (on, after) = this.settings.worktree_cleanup();
                let after_ms = u64::try_from(after.as_millis()).unwrap_or(u64::MAX);
                let due = this.worktree_cleanup.clock.due(on, after_ms, now);
                this.show_cleanup_candidates(cx);
                if !due.is_empty() {
                    this.clean_up_worktrees(due, cx);
                }
            });
        })
        .detach();
    }

    /// Hands the candidates to the kanban.
    fn show_cleanup_candidates(&mut self, cx: &mut Context<Self>) {
        let candidates = self.worktree_cleanup.candidates.clone();
        if let Some(board) = self.board.as_ref().map(|open| open.view.clone()) {
            board.update(cx, |board, cx| board.set_cleanable(candidates, cx));
        }
    }

    /// Cleans up the worktrees of the candidates, as the user asked from
    /// the kanban.
    pub(crate) fn clean_up_all_worktrees(&mut self, cx: &mut Context<Self>) {
        let ids = self.worktree_cleanup_candidates();
        if !ids.is_empty() {
            self.clean_up_worktrees(ids, cx);
        }
    }

    /// Cleans up the worktrees of the tasks `ids`, each after looking at
    /// it once more, and says how each went.
    fn clean_up_worktrees(&mut self, ids: Vec<u64>, cx: &mut Context<Self>) {
        if self.worktree_cleanup.cleaning {
            return;
        }
        self.worktree_cleanup.cleaning = true;
        // Looked at right before, as git is.
        let terminals = self.terminal_directories(cx);
        let tasks: Vec<Task> = self.tasks().into_iter().map(|row| row.task).collect();
        let each: Vec<(u64, CleanupFacts)> = ids
            .into_iter()
            .map(|id| {
                let merged = self.worktree_cleanup.merged.contains(&id);
                let facts = CleanupFacts {
                    pull_request: if merged {
                        PullRequestSeen::Merged
                    } else {
                        PullRequestSeen::Unread
                    },
                    // A task that is not there any more is left to
                    // `clean_up`, which says so.
                    agent_running: tasks
                        .iter()
                        .find(|task| task.id == id)
                        .is_some_and(|task| self.task_in_use(task, &terminals)),
                };
                (id, facts)
            })
            .collect();
        let git = Git {
            timeout: CLEANUP_TIMEOUT,
            ..self.git(self.shells.as_ref())
        };
        let store = self.board_task_store();
        let names: Vec<(u64, String, String)> = self
            .tasks()
            .into_iter()
            .map(|row| (row.task.id, row.task.name, row.task.branch))
            .collect();
        let cleaned = cx.background_spawn(async move {
            each.into_iter()
                .map(|(id, facts)| (id, clean_up(&git, &store, id, facts)))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let cleaned = cleaned.await;
            let _ = this.update(cx, |this, cx| {
                this.worktree_cleanup.looking = false;
                this.tasks.read();
                for (id, result) in cleaned {
                    this.worktree_cleanup.candidates.remove(&id);
                    let (name, branch) = names
                        .iter()
                        .find(|(task, ..)| *task == id)
                        .map(|(_, name, branch)| (name.clone(), branch.clone()))
                        .unwrap_or_default();
                    let (kind, title, body) = match result {
                        Ok(task) => (
                            ToastKind::Done,
                            format!("タスク {name} の worktree を片付けました"),
                            format!(
                                "{} を消しました。ブランチ {branch} は残っています。",
                                task.worktree.display()
                            ),
                        ),
                        Err(why) => (
                            ToastKind::Error,
                            format!("タスク {name} の worktree は片付けていません"),
                            not_cleaned(&why),
                        ),
                    };
                    this.show_app_toast(kind, title, Some(body), cx);
                }
                this.show_cleanup_candidates(cx);
                this.sync_board(cx);
            });
        })
        .detach();
    }
}

/// What `gh` says of the pull request of `task`. A pull request it finds
/// for the first time is linked to the task, as the kanban does.
fn pull_request_seen(
    github: &benterm_github::Github,
    store: &benterm_task::TaskStore,
    task: &Task,
) -> PullRequestSeen {
    let Ok(repository) = github.repository_from_dir(&task.repository) else {
        return PullRequestSeen::Unread;
    };
    let slug = repository.to_string();
    let number = task
        .pull_request
        .as_ref()
        .filter(|link| link.repository == slug)
        .map(|link| link.number);
    match github.task_pull_request(&repository, &task.branch, &task.base_branch, number) {
        Ok(Some(pr)) => {
            if number.is_none() {
                let link = PullRequestLink {
                    repository: slug,
                    number: pr.number,
                };
                if !store
                    .link_pull_request(task.id, link)
                    .is_ok_and(|saved| saved.number == pr.number)
                {
                    return PullRequestSeen::Unread;
                }
            }
            match pr.state {
                PullRequestState::Merged => PullRequestSeen::Merged,
                _ => PullRequestSeen::NotMerged,
            }
        }
        Ok(None) => PullRequestSeen::Missing,
        Err(_) => PullRequestSeen::Unread,
    }
}
