//! The `[worktrees]` section: where the worktrees of tasks are put.

use std::path::{Path, PathBuf};

use toml::Table;

use crate::read::Reader;

/// Where the worktrees of tasks are put.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeSettings {
    /// The directory the worktrees go under, each at
    /// `<repository>/<branch>`. A relative path, or one that starts with
    /// `~/`, is relative to the home directory. A task keeps the place it
    /// was made at when this changes.
    pub directory: PathBuf,
    /// Whether the app removes, by itself, the worktree of a task that
    /// has been one to clean up for [`clean_up_after_minutes`]: its pull
    /// request is merged, nothing in it is uncommitted or unpushed, and
    /// no agent works in it. Off unless turned on.
    ///
    /// [`clean_up_after_minutes`]: Self::clean_up_after_minutes
    pub clean_up: bool,
    pub clean_up_after_minutes: usize,
}

/// The shortest and the longest time before a worktree is cleaned up by
/// itself, in minutes: a minute to a week.
pub const CLEAN_UP_MINUTES_RANGE: (usize, usize) = (1, 10_080);

impl WorktreeSettings {
    pub(crate) const KEYS: &'static [&'static str] =
        &["directory", "clean_up", "clean_up_after_minutes"];

    pub(crate) fn read(r: &mut Reader, table: Option<&Table>) -> Self {
        let d = Self::default();
        let path = "worktrees";
        r.unknown_keys(table, path, Self::KEYS);
        Self {
            directory: r.path(table, path, "directory", d.directory),
            clean_up: r.boolean(table, path, "clean_up", d.clean_up),
            clean_up_after_minutes: r.count(
                table,
                path,
                "clean_up_after_minutes",
                d.clean_up_after_minutes,
                CLEAN_UP_MINUTES_RANGE,
            ),
        }
    }

    /// The directory as an absolute path, for the home directory `home`.
    /// `None` when the directory is below a home directory that is not
    /// known.
    pub fn root(&self, home: Option<&Path>) -> Option<PathBuf> {
        crate::file::below_home(&self.directory, home)
    }
}

impl Default for WorktreeSettings {
    fn default() -> Self {
        Self {
            // Not below `Library/Application Support`: a space in the
            // path of a checkout trips up scripts that do not quote it.
            directory: PathBuf::from(".local/share/benterm/worktrees"),
            clean_up: false,
            clean_up_after_minutes: 60,
        }
    }
}
