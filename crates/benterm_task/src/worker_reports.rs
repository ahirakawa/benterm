//! The reports file: `worker_reports.json` beside the session file.
//!
//! It holds the workers the app started, each with the request it was
//! started for, the reports it made and how it ended. The app takes a
//! worker's report itself, so the report is kept whether or not a pane
//! is there to read it, and is still there after a restart.
//!
//! A worker keeps as many reports, each as long, as an inbox of a pane
//! takes. The file is read and changed as the tasks file is; see
//! [`crate::store`].

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use benterm_report::ReportStatus;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::TaskError;
use crate::store::{VERSION, now_ms, read, update};

/// The most bytes one report has, as for a report to a pane.
pub const WORKER_REPORT_LIMIT: usize = 64 << 10;
/// The most reports one worker keeps, as many as wait for one pane.
pub const WORKER_REPORTS_LIMIT: usize = 64;

/// What a message calls the file.
const WHAT: &str = "reports file";

/// A worker the app started, as the file has it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Worker {
    /// Never given to another worker of the same file.
    pub id: u64,
    /// The name of its agent. Another worker may have it later.
    pub name: String,
    /// What it was started to do.
    pub request: String,
    /// Milliseconds since 1970.
    pub started_at_ms: u64,
    /// Oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reports: Vec<WorkerReport>,
    /// Not there while it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<WorkerEnd>,
    /// What a newer build wrote, kept as it is.
    #[serde(flatten)]
    other: Map<String, Value>,
}

/// One report of a worker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerReport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ReportStatus>,
    pub text: String,
    /// Milliseconds since 1970.
    pub at_ms: u64,
    #[serde(flatten)]
    other: Map<String, Value>,
}

/// When a worker ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerEnd {
    /// Milliseconds since 1970.
    pub at_ms: u64,
    /// It ended with no report made.
    pub without_report: bool,
    #[serde(flatten)]
    other: Map<String, Value>,
}

/// Why a report was not kept. Nothing was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkerReportError {
    /// Over [`WORKER_REPORT_LIMIT`] bytes.
    TooLong,
    /// The worker has [`WORKER_REPORTS_LIMIT`] reports already.
    TooMany,
    NoWorker(u64),
    /// The worker has ended.
    Ended(u64),
    Failed(TaskError),
}

impl fmt::Display for WorkerReportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLong => write!(
                f,
                "a report is at most {WORKER_REPORT_LIMIT} bytes; write the rest to a file and \
                 name it"
            ),
            Self::TooMany => write!(
                f,
                "the worker has made {WORKER_REPORTS_LIMIT} reports already"
            ),
            Self::NoWorker(id) => write!(f, "there is no worker {id}"),
            Self::Ended(id) => write!(f, "the worker {id} has ended"),
            Self::Failed(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for WorkerReportError {}

impl From<TaskError> for WorkerReportError {
    fn from(error: TaskError) -> Self {
        Self::Failed(error)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct ReportsFile {
    version: u64,
    #[serde(default)]
    next_id: u64,
    #[serde(default)]
    workers: Vec<Worker>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

impl Default for ReportsFile {
    fn default() -> Self {
        Self {
            version: VERSION,
            next_id: 1,
            workers: Vec::new(),
            other: Map::new(),
        }
    }
}

/// `worker_reports.json` beside the session file at `session`.
pub fn worker_reports_path_beside(session: &Path) -> PathBuf {
    session.with_file_name("worker_reports.json")
}

/// The reports file, or reports that are kept only as long as the store.
#[derive(Debug, Default)]
pub struct WorkerReports {
    path: Option<PathBuf>,
    /// The workers of a store without a file.
    memory: Mutex<ReportsFile>,
}

impl WorkerReports {
    /// The store of the reports file at `path`. Nothing is read or
    /// written until the store is asked. Without a path the reports are
    /// kept in the store alone.
    pub fn open(path: Option<&Path>) -> Self {
        Self {
            path: path.map(Path::to_owned),
            memory: Mutex::default(),
        }
    }

    /// All workers, ended ones too, oldest first.
    pub fn workers(&self) -> Result<Vec<Worker>, TaskError> {
        match &self.path {
            Some(path) => Ok(read::<ReportsFile>(path, WHAT)?.workers),
            None => Ok(self
                .memory
                .lock()
                .expect("no holder panics")
                .workers
                .clone()),
        }
    }

    fn update<T, E: From<TaskError>>(
        &self,
        change: impl FnOnce(&mut ReportsFile) -> Result<T, E>,
    ) -> Result<T, E> {
        match &self.path {
            Some(path) => update(path, WHAT, change),
            None => change(&mut self.memory.lock().expect("no holder panics")),
        }
    }

    /// Writes down the worker `name`, started for `request`, and gives
    /// its number.
    pub fn start(&self, name: &str, request: &str) -> Result<u64, TaskError> {
        self.update(|file| {
            let used = file
                .workers
                .iter()
                .map(|worker| worker.id)
                .max()
                .unwrap_or(0);
            let id = used.saturating_add(1).max(file.next_id);
            file.next_id = id.saturating_add(1);
            file.workers.push(Worker {
                id,
                name: name.to_owned(),
                request: request.to_owned(),
                started_at_ms: now_ms(),
                reports: Vec::new(),
                ended: None,
                other: Map::new(),
            });
            Ok(id)
        })
    }

    /// Keeps a report of the worker `id`.
    pub fn report(
        &self,
        id: u64,
        status: Option<ReportStatus>,
        text: &str,
    ) -> Result<(), WorkerReportError> {
        if text.len() > WORKER_REPORT_LIMIT {
            return Err(WorkerReportError::TooLong);
        }
        self.update(|file| {
            let worker = file
                .workers
                .iter_mut()
                .find(|worker| worker.id == id)
                .ok_or(WorkerReportError::NoWorker(id))?;
            if worker.ended.is_some() {
                return Err(WorkerReportError::Ended(id));
            }
            if worker.reports.len() >= WORKER_REPORTS_LIMIT {
                return Err(WorkerReportError::TooMany);
            }
            worker.reports.push(WorkerReport {
                status,
                text: text.to_owned(),
                at_ms: now_ms(),
                other: Map::new(),
            });
            Ok(())
        })
    }

    /// Writes down that the worker `id` has ended, and whether it made
    /// no report. A worker that has ended already is left as it is.
    pub fn end(&self, id: u64) -> Result<(), TaskError> {
        self.update(|file| {
            if let Some(worker) = file.workers.iter_mut().find(|worker| worker.id == id)
                && worker.ended.is_none()
            {
                worker.ended = Some(WorkerEnd {
                    at_ms: now_ms(),
                    without_report: worker.reports.is_empty(),
                    other: Map::new(),
                });
            }
            Ok(())
        })
    }
}
