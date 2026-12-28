//! `issue.add` and `issue.list` of the socket: a local issue written
//! down, and the open local issues in the order of the list of the
//! Issues tab.
//!
//! The list is made as the tab makes it: the repositories are found by
//! `benterm_task`'s `issue_list`, each is read into the model of the
//! tab with what the tasks of the window say of its issues, and the
//! issues are put under their headings by the order of the tab.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use benterm_ipc::{
    AddIssue, ApiError, ErrorCode, IssueAdded, IssueGithub, IssueInfo, IssueList, ListIssues,
};
use benterm_task::{
    IssueQuery, IssueRepository, IssueSource, LocalIssueChange, Task, captured_issue,
    change_local_issues, issue_of_task, issue_repositories,
};
use gpui::{App, AppContext, Context};

use crate::BentermWindow;
use crate::agent_watch::AgentStatus;
use crate::ipc::failed;
use crate::issue_graph::{IssueGroup, IssueReadError};
use crate::issue_graph_view::{EpicReader, LoadedIssues, arrange_together, issue_model};
use crate::local_issues::{LocalEpicReader, local_repository, local_root};
use crate::tasks::issue_agent_states_for_tasks;

/// What the tasks of the window were when a call came.
pub(crate) struct TaskSnapshot {
    tasks: Vec<Task>,
    /// The states of the agents of each task that a workspace shows, by
    /// the number of the task.
    statuses: BTreeMap<u64, Vec<AgentStatus>>,
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::InvalidParams, message)
}

/// The directory of a request, which is to be an absolute path to a
/// directory: the caller's working directory is not the app's.
fn directory_of(repository: &str) -> Result<&Path, ApiError> {
    let directory = Path::new(repository);
    if directory.is_absolute() && directory.is_dir() {
        Ok(directory)
    } else {
        Err(invalid(format!(
            "repository must be an absolute path to a directory: {repository}"
        )))
    }
}

/// The top directory of the main checkout of the repository `directory`
/// is in: where the local issues are, also for a directory of a worktree.
fn main_checkout(reader: &dyn EpicReader, directory: &Path) -> Result<PathBuf, String> {
    let repository = reader
        .repository_from_dir(directory)
        .map_err(|error| error.to_string())?;
    local_root(&repository)
        .map(Path::to_path_buf)
        .ok_or_else(|| format!("{repository} is not a local directory"))
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// `issue.add`, written down by the bot named `bot`, if a bot asks. It
/// runs git and writes a file, so it is not for the main thread.
pub(crate) fn add_issue(
    reader: &dyn EpicReader,
    request: &AddIssue,
    bot: Option<String>,
) -> Result<IssueAdded, ApiError> {
    let directory = directory_of(&request.repository)?;
    let mut issue = captured_issue(&request.title, request.body.as_deref())
        .map_err(|problem| invalid(problem.to_string()))?;
    issue.bot = bot;
    let root = main_checkout(reader, directory).map_err(|why| {
        invalid(format!(
            "{} is in no git repository: {why}",
            directory.display()
        ))
    })?;
    let made = change_local_issues(&root, LocalIssueChange::Create(issue))
        .map_err(|error| failed(format!("cannot write the issue: {error}")))?;
    Ok(IssueAdded {
        repository: path_text(&root),
        number: made.number,
    })
}

/// `issue.list`, of the repository of the request, or else of those of
/// `listed`, the folders of `[auto_issues]`, and of `workspaces`, where
/// the workspaces are. A repository of several whose issues cannot be
/// read is left out, as the tab shows the others. It runs git and reads
/// files, so it is not for the main thread.
pub(crate) fn list_issues(
    reader: &dyn EpicReader,
    request: &ListIssues,
    listed: &[PathBuf],
    workspaces: &[PathBuf],
    tasks: &TaskSnapshot,
) -> Result<IssueList, ApiError> {
    let alone = request.repository.is_some();
    let repositories = match &request.repository {
        Some(repository) => {
            let directory = directory_of(repository)?;
            let root = main_checkout(reader, directory).map_err(|why| {
                invalid(format!(
                    "{} is in no git repository: {why}",
                    directory.display()
                ))
            })?;
            vec![IssueRepository {
                root,
                listed: false,
            }]
        }
        None => {
            issue_repositories(listed, workspaces, |directory| {
                main_checkout(reader, directory)
            })
            .repositories
        }
    };
    // The main checkout of the repository of each task.
    let mut task_roots: BTreeMap<PathBuf, Option<PathBuf>> = BTreeMap::new();
    for task in &tasks.tasks {
        task_roots
            .entry(task.repository.clone())
            .or_insert_with(|| main_checkout(reader, &task.repository).ok());
    }
    let task_roots = &task_roots;
    let mut read = Vec::new();
    for found in &repositories {
        let Some(repository) = local_repository(&found.root) else {
            continue;
        };
        let issues = match reader.fetch_repository_issues(&repository) {
            Ok(issues) => issues,
            Err(IssueReadError::Local(error)) if found.passes_over(&error) => continue,
            Err(error) if alone => {
                return Err(failed(format!(
                    "cannot read the issues of {}: {error}",
                    found.root.display()
                )));
            }
            Err(_) => continue,
        };
        let Some(local) = reader.local_issues(&repository) else {
            continue;
        };
        let root = found.root.as_path();
        let same = |path: &Path| {
            task_roots
                .get(path)
                .is_some_and(|known| known.as_deref() == Some(root))
        };
        let agents =
            issue_agent_states_for_tasks(&tasks.tasks, IssueSource::Local, &same, |task| {
                tasks.statuses.get(&task.id).cloned().unwrap_or_default()
            });
        let has_task = |number: u64| {
            tasks.tasks.iter().any(|task| {
                task.closed.is_none()
                    && tasks.statuses.contains_key(&task.id)
                    && same(&task.repository)
                    && issue_of_task(task, IssueSource::Local) == Some(number)
            })
        };
        let loaded = LoadedIssues::Repository(issues);
        let model = issue_model(reader, &loaded, &agents, has_task);
        read.push((found.root.clone(), local, model));
    }
    let arranged = arrange_together(
        read.iter()
            .map(|(root, local, model)| (root.as_path(), local, model)),
        &IssueQuery::default(),
    );
    let issues = arranged
        .into_iter()
        .filter(|(group, _)| *group != IssueGroup::Done)
        .filter(|(group, _)| !request.ready || *group == IssueGroup::Ready)
        .flat_map(|(group, rows)| {
            rows.into_iter().map(move |row| IssueInfo {
                repository: path_text(&row.root),
                number: row.issue.number,
                title: row.issue.title,
                body: row.issue.description,
                heading: group.label().to_owned(),
                priority: row
                    .issue
                    .priority
                    .map(|priority| priority.label().to_lowercase()),
                parent: row.issue.parent,
                blocked_by: row.issue.blocked_by,
                created_at_ms: row.issue.created_at_ms,
                updated_at_ms: row.issue.updated_at_ms,
                github: row.issue.github.map(|link| IssueGithub {
                    repository: link.repository(),
                    number: link.number,
                }),
            })
        })
        .collect();
    Ok(IssueList { issues })
}

impl BentermWindow {
    fn task_snapshot(&self, cx: &App) -> TaskSnapshot {
        let mut statuses = BTreeMap::new();
        let tasks = self
            .tasks()
            .into_iter()
            .map(|row| {
                if let Some(workspace) = row.workspace {
                    statuses.insert(row.task.id, self.workspace_agent_statuses(workspace, cx));
                }
                row.task
            })
            .collect();
        TaskSnapshot { tasks, statuses }
    }

    /// The pane a call comes from: that of the credential the socket
    /// checked, or else the one the call names.
    fn asking_pane(
        credential: Option<benterm_ipc::PaneId>,
        caller: Option<benterm_ipc::PaneId>,
    ) -> Option<u64> {
        credential.or(caller).map(|pane| pane.get())
    }

    /// `issue.add`. A worker works in its sandbox, and writes no issue of
    /// a repository through the app. A bot writes one only once its form
    /// lifted that, of a repository it looks after, and the issue says
    /// which bot wrote it.
    pub(crate) fn add_issue_for(
        &mut self,
        request: AddIssue,
        reply: benterm_ipc::Reply<IssueAdded>,
        cx: &mut Context<Self>,
    ) {
        let mut bot = None;
        if let Some(pane) = Self::asking_pane(reply.credential_pane(), request.caller) {
            if let Some(looking) = self.looking_bot_in(pane) {
                return reply.err(ApiError::new(
                    ErrorCode::Forbidden,
                    format!(
                        "pane {pane} is the look around of the bot {looking}, which only reads"
                    ),
                ));
            }
            if let Some(asking) = self.bot_at(pane) {
                match self.bot_may_add_issue(asking, &request.repository) {
                    Ok(name) => bot = Some(name),
                    Err(reason) => {
                        return reply.err(ApiError::new(
                            ErrorCode::Forbidden,
                            format!("pane {pane} is the pane of a bot: {reason}"),
                        ));
                    }
                }
            } else if self.is_worker_pane(pane) {
                return reply.err(ApiError::new(
                    ErrorCode::Forbidden,
                    format!("pane {pane} is the pane of a worker, which may not add an issue"),
                ));
            }
        }
        let made = cx
            .background_spawn(async move { add_issue(&LocalEpicReader::default(), &request, bot) });
        cx.spawn(async move |this, cx| {
            let made = made.await;
            if made.is_ok() {
                let _ = this.update(cx, |this, cx| this.local_issues_changed(cx));
            }
            reply.send(made);
        })
        .detach();
    }

    /// `issue.list`.
    pub(crate) fn list_issues_for(
        &mut self,
        request: ListIssues,
        reply: benterm_ipc::Reply<IssueList>,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = Self::asking_pane(reply.credential_pane(), request.caller)
            && self.is_worker_pane(pane)
        {
            return reply.err(ApiError::new(
                ErrorCode::Forbidden,
                format!("pane {pane} is the pane of a worker, which may not list the issues"),
            ));
        }
        // A look around lists only what its bot's form lifted, of the
        // bot's own repositories.
        if let Some(pane) = Self::asking_pane(reply.credential_pane(), request.caller)
            && let Some(Err(reason)) =
                self.look_around_may_list_issues(pane, request.repository.as_deref())
        {
            return reply.err(ApiError::new(ErrorCode::Forbidden, reason));
        }
        // A bot lists only what its form lifted, of its own repositories.
        if let Some(pane) = Self::asking_pane(reply.credential_pane(), request.caller)
            && let Err(reason) = self.bot_may_list_issues(pane, request.repository.as_deref())
        {
            return reply.err(ApiError::new(ErrorCode::Forbidden, reason));
        }
        let tasks = self.task_snapshot(cx);
        let (listed, workspaces) = self.local_issue_folders(cx);
        let listed = cx.background_spawn(async move {
            let reader = LocalEpicReader::default();
            list_issues(&reader, &request, &listed, &workspaces, &tasks)
        });
        cx.spawn(async move |_, _| reply.send(listed.await))
            .detach();
    }

    /// Has the Issues tab read the local issues again, as a file of them
    /// was changed from outside the tab.
    pub(crate) fn local_issues_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = &self.issues {
            open.view.update(cx, |view, cx| view.issues_changed(cx));
        }
    }
}
