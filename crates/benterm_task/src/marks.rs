//! The marks file: `issue-marks.json` beside the session file. It says
//! which local issues the user has marked for Benterm to take up.
//!
//! The issues themselves are in the repository, where an agent can write
//! them, so a mark is never read from there. A mark is kept here with
//! what the issue said when the user read it and marked it, and holds
//! only as long as the issue still says that.
//!
//! The file is read and changed as the tasks file is; see [`crate::store`].

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::TaskError;
use crate::local_issues::LocalIssue;
use crate::pickup::Mark;
use crate::store::{IssueOrigin, IssueSource, VERSION, now_ms, read, update};

/// What a message calls the file.
const WHAT: &str = "marks file";

/// What the user confirms of an issue when marking it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkedPart {
    Title,
    Description,
    BlockedBy,
}

/// The marks of an issue, and what the issue said when it got them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkedIssue {
    /// The main checkout of the repository.
    pub repository: PathBuf,
    pub issue: IssueOrigin,
    pub marks: Vec<Mark>,
    /// When the user last confirmed them, in milliseconds since 1970.
    pub marked_at_ms: u64,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<u64>,
    /// What a newer build wrote, kept as it is.
    #[serde(flatten)]
    other: Map<String, Value>,
}

impl MarkedIssue {
    /// What `now`, the issue as it is now, says otherwise than when it
    /// was marked. The order of the blockers says nothing.
    pub fn changed(&self, now: &LocalIssue) -> Vec<MarkedPart> {
        let set = |numbers: &[u64]| numbers.iter().copied().collect::<BTreeSet<_>>();
        let mut changed = Vec::new();
        if self.title != now.title {
            changed.push(MarkedPart::Title);
        }
        if self.description != now.description {
            changed.push(MarkedPart::Description);
        }
        if set(&self.blocked_by) != set(&now.blocked_by) {
            changed.push(MarkedPart::BlockedBy);
        }
        changed
    }

    /// The marks that hold for `now`, the issue as it is now: none once
    /// it says something else than when it was marked.
    pub fn marks_for(&self, now: &LocalIssue) -> &[Mark] {
        if self.changed(now).is_empty() {
            &self.marks
        } else {
            &[]
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct MarksFile {
    version: u64,
    #[serde(default)]
    issues: Vec<MarkedIssue>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

impl Default for MarksFile {
    fn default() -> Self {
        Self {
            version: VERSION,
            issues: Vec::new(),
            other: Map::new(),
        }
    }
}

/// The marks file, or marks that are kept only as long as the store.
#[derive(Debug, Default)]
pub struct MarkStore {
    path: Option<PathBuf>,
    /// The marks of a store without a file.
    memory: Mutex<MarksFile>,
}

/// `issue-marks.json` beside the session file at `session`.
pub fn marks_path_beside(session: &Path) -> PathBuf {
    session.with_file_name("issue-marks.json")
}

impl MarkStore {
    /// The store of the marks file at `path`. Nothing is read or written
    /// until the store is asked. Without a path the marks are kept in
    /// the store alone.
    pub fn open(path: Option<&Path>) -> Self {
        Self {
            path: path.map(Path::to_owned),
            memory: Mutex::default(),
        }
    }

    /// The marked local issues of the repository whose main checkout is
    /// `repository`.
    pub fn local_issues(&self, repository: &Path) -> Result<Vec<MarkedIssue>, TaskError> {
        let all = match &self.path {
            Some(path) => read::<MarksFile>(path, WHAT)?.issues,
            None => self.memory.lock().expect("no holder panics").issues.clone(),
        };
        let of_it = |marked: &MarkedIssue| {
            marked.repository == repository && marked.issue.source == IssueSource::Local
        };
        Ok(all.into_iter().filter(of_it).collect())
    }

    /// Gives a local issue of `repository` exactly `marks`, or takes its
    /// marks away when there are none. `shown` is the issue as the user
    /// read it, which the file may no longer say.
    pub fn set(
        &self,
        repository: &Path,
        shown: &LocalIssue,
        marks: &[Mark],
    ) -> Result<(), TaskError> {
        let origin = IssueOrigin {
            source: IssueSource::Local,
            number: shown.number,
        };
        let change = |file: &mut MarksFile| {
            file.issues
                .retain(|marked| marked.repository != repository || marked.issue != origin);
            if !marks.is_empty() {
                file.issues.push(MarkedIssue {
                    repository: repository.to_owned(),
                    issue: origin,
                    marks: marks.to_vec(),
                    marked_at_ms: now_ms(),
                    title: shown.title.clone(),
                    description: shown.description.clone(),
                    blocked_by: shown.blocked_by.clone(),
                    other: Map::new(),
                });
            }
            Ok(())
        };
        match &self.path {
            Some(path) => update(path, WHAT, change),
            None => change(&mut self.memory.lock().expect("no holder panics")),
        }
    }
}
