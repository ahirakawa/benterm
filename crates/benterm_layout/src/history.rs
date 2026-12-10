//! The panes the user was in, in the order of their visits.

use crate::PaneId;

/// The panes focused one after another, across tabs and workspaces, with
/// a place in that list that Back and Forward move, as in a web browser.
#[derive(Clone, Debug, Default)]
pub struct PaneHistory {
    entries: Vec<PaneId>,
    /// The entry the user is at. Meaningless while `entries` is empty.
    current: usize,
}

/// Where the user is in the list once the closed panes are out of it.
enum At {
    /// At this entry.
    Entry(usize),
    /// The pane the user was at is closed: between the entry before this
    /// index and the one at it.
    Before(usize),
}

impl PaneHistory {
    /// The most visits kept. The oldest go first.
    pub const LIMIT: usize = 100;

    /// The user is in `pane` now. Staying in the pane the user is at, as
    /// when Back has just gone to it, is not a new visit. A new visit
    /// drops what Back left ahead, and the panes for which `is_open` does
    /// not hold, so that they do not count towards [`Self::LIMIT`].
    pub fn visit(&mut self, pane: PaneId, is_open: impl Fn(PaneId) -> bool) {
        if self.entries.get(self.current) == Some(&pane) {
            return;
        }
        match self.drop_closed(is_open) {
            Some(At::Entry(index)) => self.entries.truncate(index + 1),
            // The pane the user went back to is closed, and the focus
            // went from it to `pane`: what was ahead of it goes too.
            Some(At::Before(index)) => self.entries.truncate(index),
            None => {}
        }
        if self.entries.last() != Some(&pane) {
            self.entries.push(pane);
        }
        if self.entries.len() > Self::LIMIT {
            self.entries.remove(0);
        }
        self.current = self.entries.len() - 1;
    }

    /// The pane before the one the user is at, among the panes for which
    /// `is_open` holds, which becomes the one the user is at.
    pub fn back(&mut self, is_open: impl Fn(PaneId) -> bool) -> Option<PaneId> {
        let target = match self.drop_closed(is_open)? {
            At::Entry(index) | At::Before(index) => index.checked_sub(1)?,
        };
        self.go_to(target)
    }

    /// The pane after the one the user is at, among the panes for which
    /// `is_open` holds, which becomes the one the user is at.
    pub fn forward(&mut self, is_open: impl Fn(PaneId) -> bool) -> Option<PaneId> {
        let target = match self.drop_closed(is_open)? {
            At::Entry(index) => index + 1,
            At::Before(index) => index,
        };
        self.go_to(target)
    }

    fn go_to(&mut self, index: usize) -> Option<PaneId> {
        let pane = *self.entries.get(index)?;
        self.current = index;
        Some(pane)
    }

    /// Takes the panes for which `is_open` does not hold out of the list,
    /// and one of two visits of the same pane that then follow each other.
    /// Returns where the user is, or nothing if the list is empty.
    fn drop_closed(&mut self, is_open: impl Fn(PaneId) -> bool) -> Option<At> {
        let mut kept: Vec<PaneId> = Vec::with_capacity(self.entries.len());
        let mut at = None;
        for (index, &pane) in self.entries.iter().enumerate() {
            if !is_open(pane) {
                if index == self.current {
                    at = Some(At::Before(kept.len()));
                }
                continue;
            }
            if kept.last() != Some(&pane) {
                kept.push(pane);
            }
            if index == self.current {
                at = Some(At::Entry(kept.len() - 1));
            }
        }
        self.entries = kept;
        // Should the move from between two entries find nothing, the user
        // is left at the nearest entry, and `current` stays in the list.
        self.current = match at {
            Some(At::Entry(index) | At::Before(index)) => {
                index.min(self.entries.len().saturating_sub(1))
            }
            None => 0,
        };
        at
    }
}
