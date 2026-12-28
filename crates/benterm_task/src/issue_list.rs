//! The local issues of several repositories as one list: which
//! repositories it has, and which of their issues it shows, in what
//! order, for a search, a filter and an order chosen.
//!
//! The repositories are those of `[auto_issues]` and those of the open
//! workspaces, each once by the top directory of its main checkout. An
//! issue is known by that directory and its number, as two repositories
//! may each have an issue of the same number.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::issue_order::IssueRank;
use crate::local_issues::{
    LocalIssue, LocalIssuePriority, LocalIssues, LocalIssuesError, read_local_issues,
};

/// A repository of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssueRepository {
    /// The top directory of its main checkout.
    pub root: PathBuf,
    /// Whether the settings list it. A repository of a workspace alone
    /// that has no issues file has no issues, and nothing is said of it.
    pub listed: bool,
}

impl IssueRepository {
    /// Whether the list leaves out the repository when its issues could
    /// not be read for `error`, and says nothing of it.
    pub fn passes_over(&self, error: &LocalIssuesError) -> bool {
        !self.listed && *error == LocalIssuesError::Missing
    }
}

/// Why a folder of the settings is not a repository of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RepositoryProblem {
    /// There is no folder there.
    NoFolder,
    /// The folder is in no git repository. Says why.
    NotRepository(String),
}

/// The repositories of the list, and the folders of the settings that
/// are none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IssueRepositories {
    /// Those of the settings first, in their order, then those of the
    /// workspaces in theirs.
    pub repositories: Vec<IssueRepository>,
    /// The folder as the settings give it, and what is wrong with it.
    pub problems: Vec<(PathBuf, RepositoryProblem)>,
}

/// The repositories of `listed`, the folders of `[auto_issues]`, and of
/// `workspaces`, the directories of the open workspaces. `main_checkout`
/// gives the top directory of the main checkout of the repository a
/// directory is in; it runs git, so this is not for the main thread. A
/// directory of a workspace that is in no repository is passed over.
pub fn issue_repositories(
    listed: &[PathBuf],
    workspaces: &[PathBuf],
    mut main_checkout: impl FnMut(&Path) -> Result<PathBuf, String>,
) -> IssueRepositories {
    let mut found = IssueRepositories::default();
    let add = |found: &mut IssueRepositories, root: PathBuf, listed: bool| {
        let root = root.canonicalize().unwrap_or(root);
        if !found.repositories.iter().any(|known| known.root == root) {
            found.repositories.push(IssueRepository { root, listed });
        }
    };
    for folder in listed {
        if !folder.is_dir() {
            found
                .problems
                .push((folder.clone(), RepositoryProblem::NoFolder));
            continue;
        }
        match main_checkout(folder) {
            Ok(root) => add(&mut found, root, true),
            Err(why) => found
                .problems
                .push((folder.clone(), RepositoryProblem::NotRepository(why))),
        }
    }
    for directory in workspaces {
        if let Ok(root) = main_checkout(directory) {
            add(&mut found, root, false);
        }
    }
    found
}

/// Reads the issues file of each repository, leaving out those
/// [`IssueRepository::passes_over`]. It reads files, so it is not for
/// the main thread.
pub fn read_issue_repositories(
    repositories: &[IssueRepository],
) -> Vec<(PathBuf, Result<LocalIssues, LocalIssuesError>)> {
    repositories
        .iter()
        .filter_map(|repository| {
            let read = read_local_issues(&repository.root);
            match &read {
                Err(error) if repository.passes_over(error) => None,
                _ => Some((repository.root.clone(), read)),
            }
        })
        .collect()
}

/// An issue of the list, with its repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedIssue {
    /// The top directory of the main checkout of its repository.
    pub root: PathBuf,
    pub issue: LocalIssue,
    /// How many open issues of its repository wait for it.
    pub waiting: usize,
}

impl ListedIssue {
    pub fn rank(&self) -> IssueRank {
        IssueRank {
            priority: self.issue.priority,
            waiting: self.waiting,
            created_at_ms: self.issue.created_at_ms,
            number: self.issue.number,
        }
    }
}

/// Every issue of `repositories`, in their order and in the order of
/// each file.
pub fn listed_issues(repositories: &[(PathBuf, LocalIssues)]) -> Vec<ListedIssue> {
    repositories
        .iter()
        .flat_map(|(root, issues)| {
            issues.issues.iter().map(move |issue| ListedIssue {
                root: root.clone(),
                issue: issue.clone(),
                waiting: waiting_for(issues, issue.number),
            })
        })
        .collect()
}

/// How many open issues of `issues` wait for the issue `number`.
fn waiting_for(issues: &LocalIssues, number: u64) -> usize {
    issues
        .issues
        .iter()
        .filter(|other| other.state.is_open() && other.blocked_by.contains(&number))
        .count()
}

/// The orders the list can be put in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IssueOrder {
    /// The order of [`IssueRank`].
    #[default]
    Rank,
    /// The issue made last first. One without the time it was made
    /// comes after every one with it.
    Created,
    /// The issue changed last first. One without the time it was
    /// changed comes after every one with it.
    Updated,
}

impl IssueOrder {
    pub const ALL: [IssueOrder; 3] = [Self::Rank, Self::Created, Self::Updated];
}

/// What the list shows, and in what order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IssueQuery {
    /// Words each of which the title or the description has, in capitals
    /// or not. Nothing for every issue.
    pub search: String,
    /// The repositories, by the top directories of their main checkouts,
    /// whose issues are shown. None for every repository.
    pub repositories: BTreeSet<PathBuf>,
    /// The priorities whose issues are shown, `None` for the issues
    /// without one. None for every issue.
    pub priorities: BTreeSet<Option<LocalIssuePriority>>,
    pub order: IssueOrder,
}

impl IssueQuery {
    /// Whether it shows every issue.
    pub fn shows_all(&self) -> bool {
        self.search.trim().is_empty() && self.repositories.is_empty() && self.priorities.is_empty()
    }

    /// Whether `listed` is shown.
    pub fn matches(&self, listed: &ListedIssue) -> bool {
        if !self.repositories.is_empty() && !self.repositories.contains(&listed.root) {
            return false;
        }
        if !self.priorities.is_empty() && !self.priorities.contains(&listed.issue.priority) {
            return false;
        }
        let title = listed.issue.title.to_lowercase();
        let description = listed
            .issue
            .description
            .as_deref()
            .unwrap_or_default()
            .to_lowercase();
        self.search.split_whitespace().all(|word| {
            let word = word.to_lowercase();
            title.contains(&word) || description.contains(&word)
        })
    }

    /// Puts `issues` in the order chosen. Of two issues in the same
    /// place, the one that came first stays first.
    pub fn sort(&self, issues: &mut [ListedIssue]) {
        match self.order {
            IssueOrder::Rank => issues.sort_by_key(ListedIssue::rank),
            IssueOrder::Created => issues.sort_by_key(|listed| {
                (
                    listed.issue.created_at_ms.is_none(),
                    Reverse(listed.issue.created_at_ms),
                    listed.rank(),
                )
            }),
            IssueOrder::Updated => issues.sort_by_key(|listed| {
                (
                    listed.issue.updated_at_ms.is_none(),
                    Reverse(listed.issue.updated_at_ms),
                    listed.rank(),
                )
            }),
        }
    }

    /// The issues of `issues` that are shown, in the order chosen.
    pub fn arrange(&self, issues: Vec<ListedIssue>) -> Vec<ListedIssue> {
        let mut shown: Vec<ListedIssue> = issues
            .into_iter()
            .filter(|listed| self.matches(listed))
            .collect();
        self.sort(&mut shown);
        shown
    }
}
