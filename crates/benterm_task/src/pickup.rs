//! Whether Benterm may take up an issue by itself, and how far it goes
//! with it. GitHub and local issues are brought into one shape,
//! [`PickupIssue`], and [`pickup`] alone decides. Nothing is read here:
//! the caller brings the issue, its tasks and the settings.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::issue::IssueTasks;
use crate::local_issues::{LocalIssue, LocalIssueState, LocalIssues};
use crate::store::{IssueOrigin, IssueSource};

/// What the user put on an issue to say what Benterm may do with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    /// Look into it only.
    Plan,
    /// Implement it once the user has approved the plan.
    Implement,
    /// Implement it without waiting for an approval.
    Auto,
    /// Use the role for heavy work.
    Heavy,
    /// Benterm proposed it. It is not taken up while this is there.
    Proposal,
}

impl Mark {
    pub const ALL: [Self; 5] = [
        Self::Plan,
        Self::Implement,
        Self::Auto,
        Self::Heavy,
        Self::Proposal,
    ];

    /// The name of the mark, which is that of the label on GitHub.
    pub fn name(self) -> &'static str {
        match self {
            Self::Plan => "benterm:plan",
            Self::Implement => "benterm:implement",
            Self::Auto => "benterm:auto",
            Self::Heavy => "benterm:heavy",
            Self::Proposal => "benterm:proposal",
        }
    }
}

/// An issue to be done before another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blocker {
    pub number: u64,
    pub open: bool,
}

/// An issue, in the same shape wherever it is kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickupIssue {
    /// Where the issue is kept, and its number there.
    pub origin: IssueOrigin,
    /// The main checkout of the repository.
    pub repository: PathBuf,
    pub title: String,
    pub body: Option<String>,
    pub open: bool,
    pub marks: Vec<Mark>,
    /// Milliseconds since 1970. Not there for an issue without marks.
    pub marked_at_ms: Option<u64>,
    pub blocked_by: Vec<Blocker>,
    /// The numbers of the pull requests known to belong to the issue,
    /// beside those of its tasks.
    pub pull_requests: Vec<u64>,
}

impl PickupIssue {
    /// `issue` of the local file that holds `issues`, in the main checkout
    /// `repository`. The file does not say how an issue is marked, as an
    /// agent can write it, so the marks come from the caller.
    pub fn from_local(
        repository: &Path,
        issues: &LocalIssues,
        issue: &LocalIssue,
        marks: Vec<Mark>,
        marked_at_ms: Option<u64>,
    ) -> Self {
        let is_open = |number| {
            issues
                .issue(number)
                .is_none_or(|issue| issue.state == LocalIssueState::Open)
        };
        Self {
            origin: IssueOrigin {
                source: IssueSource::Local,
                number: issue.number,
            },
            repository: repository.to_owned(),
            title: issue.title.clone(),
            body: issue.description.clone(),
            open: issue.state == LocalIssueState::Open,
            marks,
            marked_at_ms,
            blocked_by: issue
                .blocked_by
                .iter()
                .map(|&number| Blocker {
                    number,
                    open: is_open(number),
                })
                .collect(),
            pull_requests: Vec::new(),
        }
    }
}

/// How far Benterm goes with an issue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PickupMode {
    PlanOnly,
    WithApproval,
    WithoutApproval,
}

/// What Benterm does with an issue it may take up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pickup {
    pub mode: PickupMode,
    /// Whether the role for heavy work does it.
    pub heavy: bool,
}

/// Why an issue is not taken up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotPicked {
    /// It has none of the marks that say how far to go.
    NotMarked,
    Proposal,
    Closed,
    /// The numbers of the issues to be done first that are still open.
    Blocked(Vec<u64>),
    /// The ids of its tasks, open ones first.
    HasTasks(Vec<u64>),
    /// The numbers of its pull requests.
    HasPullRequests(Vec<u64>),
}

impl fmt::Display for NotPicked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let list = |numbers: &[u64], before: &str| {
            let numbers: Vec<String> = numbers.iter().map(|n| format!("{before}{n}")).collect();
            numbers.join(", ")
        };
        match self {
            Self::NotMarked => write!(
                f,
                "it has none of {}, {} and {}",
                Mark::Plan.name(),
                Mark::Implement.name(),
                Mark::Auto.name()
            ),
            Self::Proposal => write!(f, "it has {}", Mark::Proposal.name()),
            Self::Closed => f.write_str("it is closed"),
            Self::Blocked(numbers) => write!(f, "it waits for {}", list(numbers, "#")),
            Self::HasTasks(ids) => write!(f, "it already has the task {}", list(ids, "")),
            Self::HasPullRequests(numbers) => {
                write!(f, "it already has the pull request {}", list(numbers, "#"))
            }
        }
    }
}

/// How far `marks` let Benterm go, or nothing when none of them says so.
/// `without_approval` is as in [`pickup`], which also decides whether the
/// issue is taken up at all.
pub fn mode_of(marks: &[Mark], without_approval: bool) -> Option<PickupMode> {
    let has = |mark| marks.contains(&mark);
    // With several of them, the most careful one counts.
    if has(Mark::Plan) {
        Some(PickupMode::PlanOnly)
    } else if has(Mark::Implement) || (has(Mark::Auto) && !without_approval) {
        Some(PickupMode::WithApproval)
    } else if has(Mark::Auto) {
        Some(PickupMode::WithoutApproval)
    } else {
        None
    }
}

/// Decides whether `issue` is taken up, and how far Benterm goes with it,
/// or gives every reason why it is not. `tasks` are those of the issue, as
/// [`crate::tasks_for_issue`] finds them, and closed ones count too.
/// `without_approval` is whether the settings let the repository go
/// without approval.
pub fn pickup(
    issue: &PickupIssue,
    tasks: &IssueTasks,
    without_approval: bool,
) -> Result<Pickup, Vec<NotPicked>> {
    let has = |mark| issue.marks.contains(&mark);
    let mode = mode_of(&issue.marks, without_approval);

    let mut reasons = Vec::new();
    if mode.is_none() {
        reasons.push(NotPicked::NotMarked);
    }
    if has(Mark::Proposal) {
        reasons.push(NotPicked::Proposal);
    }
    if !issue.open {
        reasons.push(NotPicked::Closed);
    }
    let blockers = issue.blocked_by.iter().filter(|blocker| blocker.open);
    let blockers: Vec<u64> = blockers.map(|blocker| blocker.number).collect();
    if !blockers.is_empty() {
        reasons.push(NotPicked::Blocked(blockers));
    }
    let tasks = || tasks.open.iter().chain(&tasks.closed);
    let ids: Vec<u64> = tasks().map(|task| task.id).collect();
    if !ids.is_empty() {
        reasons.push(NotPicked::HasTasks(ids));
    }
    let mut pull_requests = issue.pull_requests.clone();
    for link in tasks().filter_map(|task| task.pull_request.as_ref()) {
        if !pull_requests.contains(&link.number) {
            pull_requests.push(link.number);
        }
    }
    if !pull_requests.is_empty() {
        reasons.push(NotPicked::HasPullRequests(pull_requests));
    }

    match mode {
        Some(mode) if reasons.is_empty() => Ok(Pickup {
            mode,
            heavy: has(Mark::Heavy),
        }),
        _ => Err(reasons),
    }
}
