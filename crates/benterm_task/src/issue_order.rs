//! The order of the issues under a heading of the list of the Issues
//! tab, which the other lists of local issues follow too.

use std::cmp::{Ordering, Reverse};

use crate::local_issues::LocalIssuePriority;

/// What an issue is put in order by: the higher priority first, and an
/// issue without one last; then the issue most others wait for; then
/// the one made first. An issue without the time it was made is older
/// than every issue with one, which were made by a later build, and of
/// two such issues the one of the smaller number is the older.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IssueRank {
    pub priority: Option<LocalIssuePriority>,
    /// How many open issues wait for this one.
    pub waiting: usize,
    pub created_at_ms: Option<u64>,
    pub number: u64,
}

impl IssueRank {
    fn key(
        &self,
    ) -> (
        bool,
        Option<LocalIssuePriority>,
        Reverse<usize>,
        Option<u64>,
        u64,
    ) {
        (
            self.priority.is_none(),
            self.priority,
            Reverse(self.waiting),
            self.created_at_ms,
            self.number,
        )
    }
}

impl Ord for IssueRank {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key().cmp(&other.key())
    }
}

impl PartialOrd for IssueRank {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
