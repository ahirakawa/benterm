//! The notifications a window showed, kept in memory so that they can be
//! read again after they went from the corner. Nothing of them is written
//! to a file, since they can hold a terminal's output or a command.

use std::collections::VecDeque;

/// How many are kept. A newer one pushes out the oldest.
pub const KEPT_NOTIFICATIONS: usize = 100;

/// A notification and when it was shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggedNotification<T> {
    /// Milliseconds since 1970.
    pub at_ms: u64,
    pub notification: T,
}

/// The notifications shown, at most a limited number.
#[derive(Debug, Clone)]
pub struct NotificationLog<T> {
    limit: usize,
    /// From the oldest to the newest.
    kept: VecDeque<LoggedNotification<T>>,
}

impl<T> Default for NotificationLog<T> {
    fn default() -> Self {
        Self::new(KEPT_NOTIFICATIONS)
    }
}

impl<T> NotificationLog<T> {
    /// Keeps at most `limit`.
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            kept: VecDeque::new(),
        }
    }

    /// Keeps `notification`, shown at `at_ms`, dropping the oldest when
    /// there would be too many.
    pub fn push(&mut self, at_ms: u64, notification: T) {
        self.kept.push_back(LoggedNotification {
            at_ms,
            notification,
        });
        while self.kept.len() > self.limit {
            self.kept.pop_front();
        }
    }

    /// The ones kept, the newest first.
    pub fn newest_first(&self) -> impl Iterator<Item = &LoggedNotification<T>> {
        self.kept.iter().rev()
    }

    pub fn len(&self) -> usize {
        self.kept.len()
    }

    pub fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }
}
