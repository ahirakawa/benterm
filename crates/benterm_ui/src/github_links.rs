//! What the Issues tab reads of the issues of GitHub that local issues
//! are linked to. It only reads, with `gh` as the rest of the tab does,
//! and only while the tab is shown.

use std::path::Path;
use std::time::Duration;

use benterm_github::{Github, LinkedIssue, Repository};
use benterm_task::GithubLink;

use crate::issue_graph::error_guidance;

/// How often the linked issues are read again while the tab is shown.
pub const LINK_POLL_INTERVAL: Duration = Duration::from_secs(60);

/// Reads the issues of GitHub that local issues are linked to. A test
/// gives one of its own.
pub trait LinkedIssueReader: Send + Sync {
    /// The repository on GitHub (`owner/name`) of the checkout `root`,
    /// if it has one. It runs git, so it is not for the main thread.
    fn own_repository(&self, root: &Path) -> Option<String>;

    /// The issue `link`, or why it cannot be read, in Japanese. It runs
    /// `gh`, so it is not for the main thread.
    fn fetch_issue(&self, link: &GithubLink) -> Result<LinkedIssue, String>;
}

impl LinkedIssueReader for Github {
    fn own_repository(&self, root: &Path) -> Option<String> {
        self.repository_from_dir(root)
            .ok()
            .map(|repository| repository.to_string())
    }

    fn fetch_issue(&self, link: &GithubLink) -> Result<LinkedIssue, String> {
        let repository = Repository {
            owner: link.owner.clone(),
            name: link.name.clone(),
        };
        Github::fetch_issue(self, &repository, link.number)
            .map_err(|error| error_guidance(&error).0)
    }
}

/// What is known of a linked issue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkRead {
    /// It has not been read yet.
    Reading,
    Read(LinkedIssue),
    /// It could not be read, and why.
    Failed(String),
}

impl LinkRead {
    pub fn is_closed(&self) -> bool {
        matches!(self, Self::Read(issue) if issue.state != benterm_github::IssueState::Open)
    }
}
