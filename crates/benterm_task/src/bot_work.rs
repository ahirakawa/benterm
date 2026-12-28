//! The work file: `bot_work.json` beside the session file.
//!
//! It holds what bots asked for with `benterm bot work`: the repository,
//! the request and the issue, and how far it went. A work waits for the
//! user's approval unless its repository does without one, then waits
//! for its turn under the limits, then has a worker, which the app
//! starts in a worktree of its own. It ends with the worker's report,
//! or failed, cancelled or interrupted; nothing starts it again. What
//! its bot is to be told of the end waits here until it has been.
//!
//! The file also says whether the user has stopped all work. The file
//! is read and changed as the tasks file is; see [`crate::store`].

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use benterm_report::ReportStatus;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::TaskError;
use crate::store::{VERSION, now_ms, read, update};

/// The most bytes of a request, as many as a report to a pane.
pub const BOT_WORK_REQUEST_LIMIT: usize = 64 << 10;
/// A day, in milliseconds: the time [`BotWorkLimits::max_per_day`]
/// counts over.
pub const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// The most characters of a report its bot is told on one line.
const NEWS_REPORT_LIMIT: usize = 4000;

/// What a message calls the file.
const WHAT: &str = "work file";

/// How far a work has gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotWorkState {
    /// It waits for the user to approve it.
    Approval,
    /// It may start, and waits for its turn under the limits.
    Queued,
    /// Its worktree is being made.
    Starting,
    /// Its worker works.
    Running,
    /// Its worker has reported.
    Reported,
    /// It could not start, its worker reported that it failed or could
    /// not go on, ended without a report, or worked too long.
    Failed,
    /// The user declined it or stopped all work.
    Cancelled,
    /// The app closed, or the user stopped its bot, while it was
    /// starting or running.
    Interrupted,
}

impl BotWorkState {
    /// The name the window shows.
    pub fn name(self) -> &'static str {
        match self {
            Self::Approval => "Approval",
            Self::Queued => "Queued",
            Self::Starting => "Starting",
            Self::Running => "Running",
            Self::Reported => "Reported",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
            Self::Interrupted => "Interrupted",
        }
    }

    /// Whether it holds a place among the workers that run.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Starting | Self::Running)
    }

    /// Whether it has not ended.
    pub fn is_open(self) -> bool {
        matches!(
            self,
            Self::Approval | Self::Queued | Self::Starting | Self::Running
        )
    }
}

/// A work as the file has it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotWork {
    /// Never given to another work of the same file.
    pub id: u64,
    /// The name of the bot that asked.
    pub bot: String,
    /// The main checkout of the repository.
    pub repository: PathBuf,
    /// What the bot asked the worker to do, as it wrote it.
    pub request: String,
    /// The issue it is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<u64>,
    /// Milliseconds since 1970.
    pub asked_at_ms: u64,
    pub state: BotWorkState,
    /// When its worktree began to be made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<u64>,
    /// The number of its task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The number of its worker in the reports file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<u64>,
    /// Why it waits, or why it ended as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// What its bot is to be told, until it has been.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub untold: Option<String>,
    /// The user has seen that it was interrupted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub acknowledged: bool,
    /// What a newer build wrote, kept as it is.
    #[serde(flatten)]
    other: Map<String, Value>,
}

impl BotWork {
    /// How the work is named to its bot.
    fn title(&self) -> String {
        format!(
            "benterm bot work の依頼 {}（{}）",
            self.id,
            self.repository.display()
        )
    }

    fn end(&mut self, state: BotWorkState, reason: Option<String>, news: String) {
        self.state = state;
        self.ended_at_ms = Some(now_ms());
        self.reason = reason;
        self.untold = Some(news);
    }
}

/// Why a work was not kept or changed. Nothing was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BotWorkError {
    NoRequest,
    /// Over [`BOT_WORK_REQUEST_LIMIT`] bytes.
    TooLong,
    /// The user has stopped all work.
    Stopped,
    NoWork(u64),
    /// The work is not in the state the change is for.
    NotWaiting(u64),
    Failed(TaskError),
}

impl fmt::Display for BotWorkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRequest => f.write_str("a work needs a request"),
            Self::TooLong => write!(f, "a request is at most {BOT_WORK_REQUEST_LIMIT} bytes"),
            Self::Stopped => f.write_str(
                "the user has stopped all work of the bots; no work starts until they resume it",
            ),
            Self::NoWork(id) => write!(f, "there is no work {id}"),
            Self::NotWaiting(id) => write!(f, "the work {id} does not wait for that"),
            Self::Failed(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for BotWorkError {}

impl From<TaskError> for BotWorkError {
    fn from(error: TaskError) -> Self {
        Self::Failed(error)
    }
}

/// The limits on the workers, as the settings give them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BotWorkLimits {
    pub max_running: usize,
    pub max_per_day: usize,
    pub max_minutes: u64,
    pub max_open_pull_requests: usize,
}

/// The limit a work would go over, with its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitReached {
    Running(usize),
    PerDay(usize),
    OpenPullRequests(usize),
    Minutes(u64),
}

impl fmt::Display for LimitReached {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Running(limit) => write!(
                f,
                "同時に動かせる作業者は {limit} 件までです。動いている作業が終わると始まります。"
            ),
            Self::PerDay(limit) => write!(
                f,
                "このリポジトリの作業者は、24時間に {limit} 件までです。前の作業から24時間たつと始まります。"
            ),
            Self::OpenPullRequests(limit) => write!(
                f,
                "このリポジトリには、作業者のマージされていない PR が {limit} 件あります。マージか close されると始まります。"
            ),
            Self::Minutes(limit) => {
                write!(f, "作業者は {limit} 分で止める決まりなので、止めました。")
            }
        }
    }
}

/// The limit the next work of `repository` would go over, if any, with
/// `works` as the file has them and `open_pull_requests` pull requests of
/// the repository's workers open.
pub fn limit_reached(
    works: &[BotWork],
    repository: &Path,
    open_pull_requests: usize,
    limits: &BotWorkLimits,
    now_ms: u64,
) -> Option<LimitReached> {
    let running = works.iter().filter(|work| work.state.is_active()).count();
    if running >= limits.max_running {
        return Some(LimitReached::Running(limits.max_running));
    }
    let since = now_ms.saturating_sub(DAY_MS);
    let today = works
        .iter()
        .filter(|work| work.repository == repository)
        .filter(|work| work.started_at_ms.is_some_and(|at| at > since))
        .count();
    if today >= limits.max_per_day {
        return Some(LimitReached::PerDay(limits.max_per_day));
    }
    if open_pull_requests >= limits.max_open_pull_requests {
        return Some(LimitReached::OpenPullRequests(
            limits.max_open_pull_requests,
        ));
    }
    None
}

/// The works whose workers have worked longer than the limit, at
/// `now_ms`.
pub fn overdue(works: &[BotWork], limits: &BotWorkLimits, now_ms: u64) -> Vec<u64> {
    let limit = limits.max_minutes.saturating_mul(60_000);
    works
        .iter()
        .filter(|work| work.state.is_active())
        .filter(|work| {
            work.started_at_ms
                .is_some_and(|at| now_ms.saturating_sub(at) > limit)
        })
        .map(|work| work.id)
        .collect()
}

#[derive(Debug, Serialize, Deserialize)]
struct WorkFile {
    version: u64,
    #[serde(default)]
    next_id: u64,
    /// The user has stopped all work.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    stopped: bool,
    #[serde(default)]
    works: Vec<BotWork>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

impl Default for WorkFile {
    fn default() -> Self {
        Self {
            version: VERSION,
            next_id: 1,
            stopped: false,
            works: Vec::new(),
            other: Map::new(),
        }
    }
}

impl WorkFile {
    fn work(&mut self, id: u64) -> Result<&mut BotWork, BotWorkError> {
        self.works
            .iter_mut()
            .find(|work| work.id == id)
            .ok_or(BotWorkError::NoWork(id))
    }
}

/// `bot_work.json` beside the session file at `session`.
pub fn bot_work_path_beside(session: &Path) -> PathBuf {
    session.with_file_name("bot_work.json")
}

/// `text` on one line: each run of blanks and control characters is one
/// space.
fn one_line(text: &str) -> String {
    text.split(|ch: char| ch.is_whitespace() || ch.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The report `text` as its bot is told it: on one line, and cut short.
fn told_report(text: &str) -> String {
    let line = one_line(text);
    match line.char_indices().nth(NEWS_REPORT_LIMIT) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line,
    }
}

/// The work file, or works that are kept only as long as the store.
#[derive(Debug, Default)]
pub struct BotWorks {
    path: Option<PathBuf>,
    /// The works of a store without a file.
    memory: Mutex<WorkFile>,
}

impl BotWorks {
    /// The store of the work file at `path`. Nothing is read or written
    /// until the store is asked. Without a path the works are kept in the
    /// store alone.
    pub fn open(path: Option<&Path>) -> Self {
        Self {
            path: path.map(Path::to_owned),
            memory: Mutex::default(),
        }
    }

    /// The work file, if the store has one.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn file(&self) -> Result<WorkFile, TaskError> {
        match &self.path {
            Some(path) => read::<WorkFile>(path, WHAT),
            None => {
                let memory = self.memory.lock().expect("no holder panics");
                Ok(WorkFile {
                    version: memory.version,
                    next_id: memory.next_id,
                    stopped: memory.stopped,
                    works: memory.works.clone(),
                    other: memory.other.clone(),
                })
            }
        }
    }

    /// All works, ended ones too, oldest first.
    pub fn works(&self) -> Result<Vec<BotWork>, TaskError> {
        Ok(self.file()?.works)
    }

    /// Whether the user has stopped all work.
    pub fn is_stopped(&self) -> Result<bool, TaskError> {
        Ok(self.file()?.stopped)
    }

    fn update<T, E: From<TaskError>>(
        &self,
        change: impl FnOnce(&mut WorkFile) -> Result<T, E>,
    ) -> Result<T, E> {
        match &self.path {
            Some(path) => update(path, WHAT, change),
            None => change(&mut self.memory.lock().expect("no holder panics")),
        }
    }

    /// Keeps what the bot `bot` asks for in `repository`, waiting for the
    /// user's approval when `approval`, or else for its turn.
    pub fn ask(
        &self,
        bot: &str,
        repository: &Path,
        request: &str,
        issue: Option<u64>,
        approval: bool,
    ) -> Result<BotWork, BotWorkError> {
        if request.trim().is_empty() {
            return Err(BotWorkError::NoRequest);
        }
        if request.len() > BOT_WORK_REQUEST_LIMIT {
            return Err(BotWorkError::TooLong);
        }
        self.update(|file| {
            if file.stopped {
                return Err(BotWorkError::Stopped);
            }
            let used = file.works.iter().map(|work| work.id).max().unwrap_or(0);
            let id = used.saturating_add(1).max(file.next_id);
            file.next_id = id.saturating_add(1);
            let work = BotWork {
                id,
                bot: bot.to_owned(),
                repository: repository.to_owned(),
                request: request.to_owned(),
                issue,
                asked_at_ms: now_ms(),
                state: if approval {
                    BotWorkState::Approval
                } else {
                    BotWorkState::Queued
                },
                started_at_ms: None,
                ended_at_ms: None,
                task: None,
                branch: None,
                worker: None,
                reason: None,
                untold: None,
                acknowledged: false,
                other: Map::new(),
            };
            file.works.push(work.clone());
            Ok(work)
        })
    }

    /// The user approves the work `id`, which then waits for its turn.
    pub fn approve(&self, id: u64) -> Result<BotWork, BotWorkError> {
        self.update(|file| {
            let work = file.work(id)?;
            if work.state != BotWorkState::Approval {
                return Err(BotWorkError::NotWaiting(id));
            }
            work.state = BotWorkState::Queued;
            Ok(work.clone())
        })
    }

    /// The user declines the work `id`.
    pub fn decline(&self, id: u64) -> Result<BotWork, BotWorkError> {
        self.update(|file| {
            let work = file.work(id)?;
            if work.state != BotWorkState::Approval {
                return Err(BotWorkError::NotWaiting(id));
            }
            let news = format!("{}を、利用者が断りました。", work.title());
            work.end(BotWorkState::Cancelled, None, news);
            Ok(work.clone())
        })
    }

    /// Writes down why the work `id`, which waits for its turn, does not
    /// start yet.
    pub fn hold(&self, id: u64, reason: &str) -> Result<(), BotWorkError> {
        self.update(|file| {
            let work = file.work(id)?;
            if work.state != BotWorkState::Queued {
                return Err(BotWorkError::NotWaiting(id));
            }
            work.reason = Some(reason.to_owned());
            Ok(())
        })
    }

    /// The worktree of the work `id`, which waits for its turn, begins to
    /// be made.
    pub fn start(&self, id: u64) -> Result<BotWork, BotWorkError> {
        self.update(|file| {
            if file.stopped {
                return Err(BotWorkError::Stopped);
            }
            let work = file.work(id)?;
            if work.state != BotWorkState::Queued {
                return Err(BotWorkError::NotWaiting(id));
            }
            work.state = BotWorkState::Starting;
            work.started_at_ms = Some(now_ms());
            work.reason = None;
            Ok(work.clone())
        })
    }

    /// The work `id` has its task, branch and worker.
    pub fn running(
        &self,
        id: u64,
        task: u64,
        branch: &str,
        worker: u64,
    ) -> Result<BotWork, BotWorkError> {
        self.update(|file| {
            let work = file.work(id)?;
            if work.state != BotWorkState::Starting {
                return Err(BotWorkError::NotWaiting(id));
            }
            work.state = BotWorkState::Running;
            work.task = Some(task);
            work.branch = Some(branch.to_owned());
            work.worker = Some(worker);
            Ok(work.clone())
        })
    }

    /// The worker `worker` has reported. A pass, or a report without a
    /// status, ends its work as reported; any other status fails it.
    /// Gives the work, if the worker has one that runs.
    pub fn reported(
        &self,
        worker: u64,
        status: Option<ReportStatus>,
        text: &str,
    ) -> Result<Option<BotWork>, TaskError> {
        self.update(|file| {
            let Some(work) = file
                .works
                .iter_mut()
                .find(|work| work.worker == Some(worker) && work.state == BotWorkState::Running)
            else {
                return Ok(None);
            };
            let status_word = status.map_or("status なし", ReportStatus::as_str);
            let report = told_report(text);
            match status {
                None | Some(ReportStatus::Pass) => {
                    let news = format!(
                        "{}の作業者が報告しました（{status_word}）。報告: {report}",
                        work.title()
                    );
                    work.end(BotWorkState::Reported, None, news);
                }
                Some(ReportStatus::Issues | ReportStatus::Blocked) => {
                    let news = format!(
                        "{}の作業者が、失敗か行き詰まりを報告しました（{status_word}）。\
                         自動ではやり直しません。報告: {report}",
                        work.title()
                    );
                    let reason = format!("作業者が {status_word} を報告しました。");
                    work.end(BotWorkState::Failed, Some(reason), news);
                }
            }
            Ok(Some(work.clone()))
        })
    }

    /// The worker `worker` has ended. Its work fails if it was still
    /// running; gives it then.
    pub fn worker_ended(&self, worker: u64) -> Result<Option<BotWork>, TaskError> {
        self.update(|file| {
            let Some(work) = file
                .works
                .iter_mut()
                .find(|work| work.worker == Some(worker) && work.state == BotWorkState::Running)
            else {
                return Ok(None);
            };
            let news = format!(
                "{}の作業者は、報告せずに終わりました。自動ではやり直しません。",
                work.title()
            );
            let reason = "作業者が報告せずに終わりました。".to_owned();
            work.end(BotWorkState::Failed, Some(reason), news);
            Ok(Some(work.clone()))
        })
    }

    /// The work `id`, which has not ended, fails for `reason`.
    pub fn fail(&self, id: u64, reason: &str) -> Result<BotWork, BotWorkError> {
        self.update(|file| {
            let work = file.work(id)?;
            if !work.state.is_open() {
                return Err(BotWorkError::NotWaiting(id));
            }
            let news = format!(
                "{}は失敗しました。理由: {reason} 自動ではやり直しません。",
                work.title()
            );
            work.end(BotWorkState::Failed, Some(reason.to_owned()), news);
            Ok(work.clone())
        })
    }

    /// The user stops all work: every work that has not ended is
    /// cancelled, and none is taken until [`resume`](Self::resume). Gives
    /// the works that were cancelled.
    pub fn stop_all(&self) -> Result<Vec<BotWork>, TaskError> {
        self.update(|file| {
            file.stopped = true;
            let mut stopped = Vec::new();
            for work in file.works.iter_mut().filter(|work| work.state.is_open()) {
                let news = format!(
                    "{}は、利用者が全部の作業を止めたので取り消しました。",
                    work.title()
                );
                let reason = "利用者が全部の作業を止めました。".to_owned();
                work.end(BotWorkState::Cancelled, Some(reason), news);
                stopped.push(work.clone());
            }
            Ok(stopped)
        })
    }

    /// The user lets work be taken again.
    pub fn resume(&self) -> Result<(), TaskError> {
        self.update(|file| {
            file.stopped = false;
            Ok(())
        })
    }

    /// The app has started again: the works that were starting or running
    /// are interrupted, and nothing starts them again. Gives them.
    pub fn interrupt(&self) -> Result<Vec<BotWork>, TaskError> {
        self.update(|file| {
            let mut interrupted = Vec::new();
            for work in file.works.iter_mut().filter(|work| work.state.is_active()) {
                let news = format!(
                    "{}は、Benterm が閉じたので中断しました。自動では再開しません。",
                    work.title()
                );
                let reason = "Benterm が閉じたので中断しました。".to_owned();
                work.end(BotWorkState::Interrupted, Some(reason), news);
                interrupted.push(work.clone());
            }
            Ok(interrupted)
        })
    }

    /// The user has stopped the bot `bot`: its works that were starting
    /// or running are interrupted, and nothing starts them again. Those
    /// that wait stay. Gives the works interrupted.
    pub fn interrupt_bot(&self, bot: &str) -> Result<Vec<BotWork>, TaskError> {
        self.update(|file| {
            let mut interrupted = Vec::new();
            for work in file
                .works
                .iter_mut()
                .filter(|work| work.bot == bot && work.state.is_active())
            {
                let news = format!(
                    "{}は、利用者が Bot を止めたので中断しました。自動では再開しません。",
                    work.title()
                );
                let reason = format!("利用者が Bot「{bot}」を止めたので中断しました。");
                work.end(BotWorkState::Interrupted, Some(reason), news);
                interrupted.push(work.clone());
            }
            Ok(interrupted)
        })
    }

    /// The user has seen that the work `id` was interrupted.
    pub fn acknowledge(&self, id: u64) -> Result<(), BotWorkError> {
        self.update(|file| {
            file.work(id)?.acknowledged = true;
            Ok(())
        })
    }

    /// The works whose bot `bot` has not been told how they ended,
    /// oldest first.
    pub fn untold(&self, bot: &str) -> Result<Vec<BotWork>, TaskError> {
        Ok(self
            .works()?
            .into_iter()
            .filter(|work| work.bot == bot && work.untold.is_some())
            .collect())
    }

    /// The bots of the works `ids` have been told.
    pub fn told(&self, ids: &[u64]) -> Result<(), TaskError> {
        self.update(|file| {
            for work in file.works.iter_mut().filter(|work| ids.contains(&work.id)) {
                work.untold = None;
            }
            Ok(())
        })
    }
}

/// The part of a bot's first message with the news of `works`, which it
/// was not told while it ran. Empty without any.
pub fn bot_work_section(works: &[BotWork]) -> String {
    let lines: Vec<String> = works
        .iter()
        .filter_map(|work| work.untold.as_deref())
        .map(|news| format!("- {news}"))
        .collect();
    if lines.is_empty() {
        return String::new();
    }
    format!(
        "## 作業者からの知らせ\nBot が動いていない間に、頼んだ作業が次のようになりました。\n{}\n",
        lines.join("\n")
    )
}
