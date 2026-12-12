//! What the user closed, kept for a while so that it can be opened again
//! where it was.

use std::time::{Duration, Instant};

use crate::{Axis, LayoutError, Node, PaneId, PaneTree, Rect, Size, min_size_of};

/// How many closed panes and tabs a window keeps to open again.
pub const KEEP_CLOSED: usize = 10;

/// How long a closed pane or tab is kept to open again.
pub const KEEP_CLOSED_FOR: Duration = Duration::from_secs(10 * 60);

/// Where a closed pane was in its tree, to put a pane back there.
#[derive(Clone, Debug, PartialEq)]
pub struct PanePlace {
    /// The panes on the other side of the split the pane was in, which
    /// took its space.
    side: Vec<PaneId>,
    /// The other panes of the tree when the pane was closed.
    others: Vec<PaneId>,
    axis: Axis,
    /// The share of the space the first side had on the screen.
    ratio: f64,
    /// Whether the closed pane was the first side of its split.
    first: bool,
}

impl PanePlace {
    /// Follows panes that were closed and opened again under a new id:
    /// each `(old, new)` pair names one.
    pub fn rename(&mut self, renamed: &[(PaneId, PaneId)]) {
        for id in self.side.iter_mut().chain(self.others.iter_mut()) {
            if let Some((_, new)) = renamed.iter().find(|(old, _)| old == id) {
                *id = *new;
            }
        }
    }
}

impl PaneTree {
    /// Closes a pane as [`PaneTree::close`] does, and returns where it
    /// was.
    pub fn close_with_place(&mut self, id: PaneId, tab: Size) -> Result<PanePlace, LayoutError> {
        self.check_known(id)?;
        if matches!(self.root, Node::Leaf(_)) {
            return Err(LayoutError::LastPane);
        }
        self.root
            .fix_ratios(Rect::new(0, 0, tab.width, tab.height), self.min_pane);
        let Some(Node::Split {
            axis,
            ratio,
            first,
            second,
        }) = self.root.parent_of(id)
        else {
            unreachable!("a pane that is not the root has a parent");
        };
        let closed_first = matches!(**first, Node::Leaf(leaf) if leaf == id);
        let mut side = Vec::new();
        if closed_first { second } else { first }.collect_panes(&mut side);
        let (axis, ratio) = (*axis, *ratio);
        self.close(id, tab)?;
        let others = self
            .panes()
            .into_iter()
            .filter(|pane| !side.contains(pane))
            .collect();
        Ok(PanePlace {
            side,
            others,
            axis,
            ratio,
            first: closed_first,
        })
    }

    /// Puts a new pane where a closed one was, at the size it had, and
    /// focuses it. The new pane takes its share of the part of the tree
    /// that took the closed pane's space, as that part is now; if none
    /// of its panes is left, of the focused pane. Fails if the tab would
    /// then be smaller than [`PaneTree::min_size`].
    pub fn reopen(&mut self, place: &PanePlace, tab: Size) -> Result<PaneId, LayoutError> {
        let mut root = self.root.clone();
        root.fix_ratios(Rect::new(0, 0, tab.width, tab.height), self.min_pane);
        let side: Vec<PaneId> = place
            .side
            .iter()
            .copied()
            .filter(|pane| self.contains(*pane))
            .collect();
        let target = if side.is_empty() {
            root.find_mut(self.focused)
                .expect("the focused pane is in the tree")
        } else {
            root.place_of(&side, &place.others)
        };
        let new = PaneId::next();
        let kept = std::mem::replace(target, Node::Leaf(new));
        let (first, second) = if place.first {
            (Node::Leaf(new), kept)
        } else {
            (kept, Node::Leaf(new))
        };
        *target = Node::Split {
            axis: place.axis,
            ratio: place.ratio,
            first: Box::new(first),
            second: Box::new(second),
        };
        let min = min_size_of(&root, self.min_pane);
        if min.width > tab.width || min.height > tab.height {
            return Err(LayoutError::TooSmall);
        }
        self.root = root;
        self.focused = new;
        self.zoomed = None;
        Ok(new)
    }
}

impl Node {
    /// The split whose side is the pane `id`.
    fn parent_of(&self, id: PaneId) -> Option<&Node> {
        let Node::Split { first, second, .. } = self else {
            return None;
        };
        let is = |node: &Node| matches!(node, Node::Leaf(leaf) if *leaf == id);
        if is(first) || is(second) {
            return Some(self);
        }
        first.parent_of(id).or_else(|| second.parent_of(id))
    }

    /// The largest node below this one that has all of `side` and none
    /// of `others`, or else the smallest that has all of `side`. This
    /// node has all of `side`.
    fn place_of(&mut self, side: &[PaneId], others: &[PaneId]) -> &mut Node {
        let has_all = |node: &Node| side.iter().all(|pane| node.contains(*pane));
        let has_others = others.iter().any(|pane| self.contains(*pane));
        let into_first = match &*self {
            Node::Split { first, second, .. } if has_others => {
                if has_all(first) {
                    Some(true)
                } else if has_all(second) {
                    Some(false)
                } else {
                    None
                }
            }
            _ => None,
        };
        match (into_first, self) {
            (Some(true), Node::Split { first, .. }) => first.place_of(side, others),
            (Some(false), Node::Split { second, .. }) => second.place_of(side, others),
            (_, node) => node,
        }
    }
}

/// What was closed, newest last, for as long as it is kept.
#[derive(Clone, Debug)]
pub struct ClosedList<T> {
    entries: Vec<(Instant, T)>,
    limit: usize,
    keep_for: Duration,
}

impl<T> Default for ClosedList<T> {
    /// A list that keeps [`KEEP_CLOSED`] entries for [`KEEP_CLOSED_FOR`].
    fn default() -> Self {
        Self::new(KEEP_CLOSED, KEEP_CLOSED_FOR)
    }
}

impl<T> ClosedList<T> {
    /// A list that keeps at most `limit` entries, each for `keep_for`
    /// after it was closed.
    pub fn new(limit: usize, keep_for: Duration) -> Self {
        Self {
            entries: Vec::new(),
            limit,
            keep_for,
        }
    }

    /// Keeps `item`, closed at `now`. The oldest goes past the limit.
    pub fn push(&mut self, now: Instant, item: T) {
        self.forget_expired(now);
        self.entries.push((now, item));
        let over = self.entries.len().saturating_sub(self.limit);
        self.entries.drain(..over);
    }

    /// Takes the entry closed last, if one closed within the time it is
    /// kept before `now`.
    pub fn pop(&mut self, now: Instant) -> Option<T> {
        self.forget_expired(now);
        self.entries.pop().map(|(_, item)| item)
    }

    /// The entries, oldest first.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.entries.iter_mut().map(|(_, item)| item)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Drops what was closed the time it is kept or longer before
    /// `now`.
    pub fn forget_expired(&mut self, now: Instant) {
        let keep_for = self.keep_for;
        self.entries
            .retain(|(at, _)| now.saturating_duration_since(*at) < keep_for);
    }

    /// When the entry kept longest is to be dropped, if there is one.
    pub fn expires_at(&self) -> Option<Instant> {
        let oldest = self.entries.iter().map(|(at, _)| *at).min()?;
        Some(oldest + self.keep_for)
    }

    /// Keeps only the entries `keep` holds for.
    pub fn retain(&mut self, mut keep: impl FnMut(&T) -> bool) {
        self.entries.retain(|(_, item)| keep(item));
    }
}
