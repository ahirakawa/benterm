//! In-pane terminal text search (Cmd-F).
//!
//! Searches across both scrollback history and the active screen, supporting
//! case-insensitive (default) and case-sensitive matching, wide characters,
//! and wrapped logical lines.

use benterm_core::Row;
pub use benterm_core::{SearchMatch, find_matches};
use gpui::{App, KeyBinding, actions};

actions!(
    terminal_search,
    [
        /// Opens the search bar for the focused terminal pane.
        OpenSearch,
        FindNext,
        FindPrevious,
    ]
);

/// Key context active while the terminal search bar has focus.
pub(crate) const KEY_CONTEXT: &str = "TerminalSearch";

/// Binds keys for terminal search.
///
/// `cmd-f` opens search from a focused terminal pane (or re-focuses it when
/// already open). `shift-enter`, `cmd-g`, and `cmd-shift-g` navigate matches
/// while the search bar has focus; binding `cmd-shift-g` inside
/// [`KEY_CONTEXT`] lets it take precedence over window-level bindings while
/// searching without interfering with them when search is closed.
pub fn bind_keys(cx: &mut App) {
    let terminal = Some(crate::terminal_view::KEY_CONTEXT);
    let search = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("cmd-f", OpenSearch, terminal),
        KeyBinding::new("cmd-f", OpenSearch, search),
        KeyBinding::new("shift-enter", FindPrevious, search),
        KeyBinding::new("cmd-g", FindNext, search),
        KeyBinding::new("cmd-shift-g", FindPrevious, search),
    ]);
}

/// Pure search state: current query, match list, active match index, and options.
#[derive(Debug, Clone, Default)]
pub(crate) struct SearchState {
    query: String,
    case_sensitive: bool,
    matches: Vec<SearchMatch>,
    current: Option<usize>,
}

impl SearchState {
    pub(crate) fn query(&self) -> &str {
        &self.query
    }

    pub(crate) fn case_sensitive(&self) -> bool {
        self.case_sensitive
    }

    pub(crate) fn toggle_case_sensitive(&mut self) {
        self.case_sensitive = !self.case_sensitive;
    }

    pub(crate) fn matches(&self) -> &[SearchMatch] {
        &self.matches
    }

    pub(crate) fn current_index(&self) -> Option<usize> {
        self.current
    }

    pub(crate) fn current_match(&self) -> Option<&SearchMatch> {
        self.current.and_then(|idx| self.matches.get(idx))
    }

    /// Recomputes matches against `rows`. When `reset_current` is true (e.g.
    /// query or case-sensitivity changed), selects the first match; otherwise
    /// preserves the current index clamped to the new match count.
    pub(crate) fn update(
        &mut self,
        query: &str,
        rows: &[Row],
        first_line: usize,
        reset_current: bool,
    ) {
        self.query = query.to_owned();
        self.matches = find_matches(rows, first_line, query, self.case_sensitive);
        if self.matches.is_empty() {
            self.current = None;
        } else if reset_current {
            self.current = Some(0);
        } else {
            self.current = Some(
                self.current
                    .unwrap_or(0)
                    .min(self.matches.len().saturating_sub(1)),
            );
        }
    }

    /// Advances to the next match, wrapping around to the first.
    pub(crate) fn next(&mut self) -> Option<&SearchMatch> {
        if self.matches.is_empty() {
            self.current = None;
            return None;
        }
        let next = match self.current {
            Some(idx) => (idx + 1) % self.matches.len(),
            None => 0,
        };
        self.current = Some(next);
        self.matches.get(next)
    }

    /// Makes current the last match that starts at or before column `col`
    /// of `line`, or the last match if none does.
    pub(crate) fn select_last_at_or_before(
        &mut self,
        line: usize,
        col: u16,
    ) -> Option<&SearchMatch> {
        let last = self.matches.len().checked_sub(1)?;
        let index = self
            .matches
            .iter()
            .rposition(|found| {
                found
                    .spans
                    .first()
                    .is_some_and(|(start, cols)| (*start, cols.start) <= (line, col))
            })
            .unwrap_or(last);
        self.current = Some(index);
        self.matches.get(index)
    }

    /// Moves to the previous match, wrapping around to the last.
    pub(crate) fn previous(&mut self) -> Option<&SearchMatch> {
        if self.matches.is_empty() {
            self.current = None;
            return None;
        }
        let prev = match self.current {
            Some(0) | None => self.matches.len() - 1,
            Some(idx) => idx - 1,
        };
        self.current = Some(prev);
        self.matches.get(prev)
    }

    /// The sentence shown under the field: said only when the query
    /// matches nothing.
    pub(crate) fn message(&self) -> Option<&'static str> {
        (!self.query.is_empty() && self.matches.is_empty()).then_some("見つかりません")
    }

    /// Human-readable counter (`"1/3"`, `"0/0"`, or `""` when query is empty).
    pub(crate) fn status_label(&self) -> String {
        if self.query.is_empty() {
            return String::new();
        }
        if self.matches.is_empty() {
            return "0/0".to_owned();
        }
        let current = self.current.unwrap_or(0) + 1;
        format!("{current}/{}", self.matches.len())
    }
}
