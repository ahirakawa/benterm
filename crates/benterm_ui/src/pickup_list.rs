//! The marked local issues of the repositories of `[auto_issues]`: those
//! Benterm may take up by itself, and those it may not, with the reason.
//!
//! The files are read every few seconds on a background thread, whatever
//! the window shows, and no agent is started. Only the file in the main
//! checkout counts; those in the worktrees, where agents work, are not
//! read.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use benterm_config::AutoRepository;
use benterm_task::{
    IssueSource, LocalIssuesError, MarkStore, MarkedIssue, NotPicked, PickupIssue, PickupMode,
    Task, TaskError, TaskStore, mode_of, pickup, read_local_issues, tasks_for_issue,
};
use gpui::{AppContext, Context};

use crate::BentermWindow;
use crate::auto_issues::AutoRepositories;
use crate::issue_graph::{IssueGroup, local_error_guidance};
use crate::issue_graph_view::one_line;
use crate::local_issue_marks::part_name;
use crate::local_issues::LOCAL_POLL_INTERVAL;

/// A marked issue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickupRow {
    /// The main checkout of the repository.
    pub repository: PathBuf,
    pub number: u64,
    pub title: String,
    /// Milliseconds since 1970.
    pub marked_at_ms: u64,
    /// How far Benterm goes with it, if the marks that hold say so.
    pub mode: Option<PickupMode>,
    /// Why it is not taken up, for the user; nothing for one that is.
    pub reasons: Vec<String>,
    /// The bot it goes to.
    pub bot: PickupBot,
}

/// The bot a marked issue goes to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PickupBot {
    /// No bot looks after its repository, so it is only listed.
    #[default]
    NoBot,
    /// The bot that looks after its repository, which it has not been
    /// handed to.
    Keeper(String),
    /// The bot it was handed to.
    Handed(String),
    /// The bot that looks after its repository, which the user has
    /// stopped, so it is only listed.
    Stopped(String),
}

/// The marked issues of all the repositories.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PickupList {
    /// Those marked first come first.
    pub rows: Vec<PickupRow>,
    /// The repositories whose issues could not be read, and why.
    pub unreadable: Vec<(PathBuf, String)>,
}

impl PickupRow {
    /// That it is not taken up and why, in the words of the Issues tab;
    /// nothing for one that is.
    pub fn not_ready(&self) -> Option<String> {
        (!self.reasons.is_empty()).then(|| {
            format!(
                "{} · {}",
                IssueGroup::NotReady.label(),
                self.reasons.join("。")
            )
        })
    }
}

impl PickupList {
    /// How many are taken up and how many not, in the words of the
    /// Issues tab.
    pub fn counts(&self) -> String {
        let ready = self.rows.iter().filter(|row| row.reasons.is_empty());
        let ready = ready.count();
        format!(
            "{} {ready} · {} {}",
            IssueGroup::Ready.label(),
            IssueGroup::NotReady.label(),
            self.rows.len() - ready
        )
    }
}

/// Reads the marked issues of `repositories`. It reads files, so it is
/// not for the main thread.
pub fn read(repositories: &[AutoRepository], marks: &MarkStore, tasks: &TaskStore) -> PickupList {
    let tasks = tasks.tasks();
    let mut list = PickupList::default();
    for repository in repositories {
        match read_repository(repository, marks, &tasks) {
            Ok(rows) => list.rows.extend(rows),
            Err(why) => list.unreadable.push((repository.path.clone(), why)),
        }
    }
    // Those marked at the same time stay in the order of the settings.
    list.rows.sort_by_key(|row| row.marked_at_ms);
    list
}

fn read_repository(
    repository: &AutoRepository,
    marks: &MarkStore,
    tasks: &Result<Vec<Task>, TaskError>,
) -> Result<Vec<PickupRow>, String> {
    let root = &repository.path;
    let marked = marks
        .local_issues(root)
        .map_err(|e| format!("ラベルの記録を読めませんでした（{e}）。"))?;
    let issues = match read_local_issues(root) {
        // A repository without issues, and none that should be there.
        Err(LocalIssuesError::Missing) if marked.is_empty() => return Ok(Vec::new()),
        // Only what went wrong, as the Issues tab says it: the row has no
        // room for what to do about it.
        read => read.map_err(|e| local_error_guidance(&e).0)?,
    };
    let tasks = tasks
        .as_ref()
        .map_err(|e| format!("タスクの記録を読めませんでした（{e}）。"))?;
    let row = |marked: &MarkedIssue| {
        let number = marked.issue.number;
        let row = |title: &str, mode, reasons| PickupRow {
            repository: root.clone(),
            number,
            title: one_line(title),
            marked_at_ms: marked.marked_at_ms,
            mode,
            reasons,
            bot: PickupBot::NoBot,
        };
        let Some(issue) = issues.issue(number) else {
            let gone = vec!["ファイルにこの Issue がありません".to_owned()];
            return row(&marked.title, None, gone);
        };
        let holding = marked.marks_for(issue).to_vec();
        let mode = mode_of(&holding, repository.without_approval);
        let at = Some(marked.marked_at_ms);
        let shape = PickupIssue::from_local(root, &issues, issue, holding, at);
        let of_it = tasks_for_issue(tasks, IssueSource::Local, number, |path| path == root);
        let refused = pickup(&shape, &of_it, repository.without_approval)
            .err()
            .unwrap_or_default();
        let changed = marked.changed(issue);
        let mut reasons = Vec::new();
        if !changed.is_empty() {
            let parts: Vec<&str> = changed.iter().copied().map(part_name).collect();
            let parts = parts.join("」「");
            reasons.push(format!("ラベルを付けたあとで「{parts}」が変わりました"));
        }
        // An issue that changed has no marks that hold, which is said.
        let refused = refused
            .iter()
            .filter(|why| changed.is_empty() || **why != NotPicked::NotMarked);
        reasons.extend(refused.map(reason));
        row(&issue.title, mode, reasons)
    };
    Ok(marked.iter().map(row).collect())
}

fn reason(why: &NotPicked) -> String {
    let list = |numbers: &[u64], before: &str| {
        let numbers: Vec<String> = numbers.iter().map(|n| format!("{before}{n}")).collect();
        numbers.join("、")
    };
    match why {
        NotPicked::NotMarked => "plan、implement、auto のどれも付いていません".to_owned(),
        NotPicked::Proposal => "提案のラベルが付いています".to_owned(),
        NotPicked::Closed => "閉じています".to_owned(),
        NotPicked::Blocked(numbers) => {
            format!("先に終える {} が残っています", list(numbers, "#"))
        }
        NotPicked::HasTasks(ids) => format!("タスク {} を作ったことがあります", list(ids, "")),
        NotPicked::HasPullRequests(numbers) => format!("PR {} があります", list(numbers, "#")),
    }
}

/// What the window keeps of the marked issues.
#[derive(Default)]
pub(crate) struct Pickups {
    /// The repositories of the last check that the settings still list,
    /// each with its folder as the settings write it. They stay while the
    /// next check runs, so that the list does not flicker.
    repositories: Vec<(PathBuf, AutoRepository)>,
    /// Nothing before the first read, and without repositories.
    list: Option<PickupList>,
    /// Reads the files every few seconds.
    reading: Option<gpui::Task<()>>,
}

impl Pickups {
    pub(crate) fn list(&self) -> Option<&PickupList> {
        self.list.as_ref()
    }

    /// Takes what was read of the repositories no longer used out.
    fn keep_used(&mut self) {
        if self.repositories.is_empty() {
            self.list = None;
        }
        if let Some(list) = &mut self.list {
            let used = |path: &Path| self.repositories.iter().any(|(_, used)| used.path == path);
            list.rows.retain(|row| used(&row.repository));
            list.unreadable.retain(|(path, _)| used(path));
        }
    }
}

impl BentermWindow {
    /// Tells the Issues tab whose issues can be marked: the repositories
    /// of the last check that the settings still list.
    pub(crate) fn show_auto_repositories(&self, cx: &mut Context<Self>) {
        if let Some(issues) = &self.issues {
            let roots = self.pickups_roots();
            issues
                .view
                .update(cx, |view, cx| view.set_auto_repositories(roots, cx));
        }
    }

    /// The main checkouts of the repositories of the last check that the
    /// settings still list.
    pub(crate) fn pickups_roots(&self) -> Vec<PathBuf> {
        let used = self.pickups.repositories.iter();
        used.map(|(_, used)| used.path.clone()).collect()
    }

    /// The marked issues of the repositories of `[auto_issues]`, as last
    /// read; nothing when there is no such repository.
    pub fn pickup_list(&self) -> Option<&PickupList> {
        self.pickups.list()
    }

    /// Takes the repositories the settings no longer list out at once.
    /// The issues of the others stay, and are read again once the check
    /// that starts now is done.
    pub(crate) fn keep_listed_pickups(&mut self, cx: &mut Context<Self>) {
        self.pickups.reading = None;
        let listed = &self.settings.auto_issues().repositories;
        self.pickups
            .repositories
            .retain(|(folder, _)| listed.iter().any(|listed| listed.path == *folder));
        self.pickups.keep_used();
        self.show_pickups(cx);
    }

    /// Follows the marked issues of the repositories `checked` found.
    pub(crate) fn follow_pickups(&mut self, checked: &AutoRepositories, cx: &mut Context<Self>) {
        let folders = checked.listed.iter().cloned();
        self.pickups.repositories = folders.zip(checked.repositories.iter().cloned()).collect();
        self.pickups.keep_used();
        self.show_pickups(cx);
        self.pickups.reading = None;
        if checked.repositories.is_empty() {
            return;
        }
        let repositories = Arc::new(checked.repositories.clone());
        self.pickups.reading = Some(cx.spawn(async move |this, cx| {
            loop {
                let repositories = repositories.clone();
                let Ok(read) = this.update(cx, |this, cx| {
                    let (marks, tasks) = (this.issue_marks.clone(), this.board_task_store());
                    cx.background_spawn(async move { read(&repositories, &marks, &tasks) })
                }) else {
                    break;
                };
                let mut list = Some(read.await);
                let shown = this.update(cx, |this, cx| {
                    if let Some(list) = &mut list {
                        this.mark_pickup_bots(list);
                    }
                    if this.pickups.list != list {
                        this.pickups.list = list;
                        this.show_pickups(cx);
                    }
                });
                if shown.is_err() {
                    break;
                }
                cx.background_executor().timer(LOCAL_POLL_INTERVAL).await;
            }
        }));
    }

    /// Says of each row which bot it goes to.
    fn mark_pickup_bots(&self, list: &mut PickupList) {
        for row in &mut list.rows {
            row.bot = match self.handed_issue_of(&row.repository, Some(row.number)) {
                Some(handed) => PickupBot::Handed(handed.bot),
                None => match self.keeper_of(&row.repository) {
                    Some(bot) if bot.stopped => PickupBot::Stopped(bot.name.clone()),
                    Some(bot) => PickupBot::Keeper(bot.name.clone()),
                    None => PickupBot::NoBot,
                },
            };
        }
    }

    /// Shows the rows again if the bots they go to have changed.
    pub(crate) fn show_pickup_rows(&mut self, cx: &mut Context<Self>) {
        let Some(mut list) = self.pickups.list.clone() else {
            return;
        };
        self.mark_pickup_bots(&mut list);
        if self.pickups.list.as_ref() != Some(&list) {
            self.pickups.list = Some(list);
            self.show_pickups(cx);
        }
    }

    fn show_pickups(&self, cx: &mut Context<Self>) {
        self.show_auto_repositories(cx);
        if let Some(board) = &self.board {
            let list = self.pickups.list().cloned();
            board
                .view
                .update(cx, |board, cx| board.set_pickups(list, cx));
        }
    }
}
