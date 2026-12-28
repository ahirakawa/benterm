//! Finding text in the rows of a terminal: the matches of the search of
//! a pane, and the lines that the search of all panes lists.
//!
//! Searches across both scrollback history and the active screen, supporting
//! case-insensitive (default) and case-sensitive matching, wide characters,
//! and wrapped logical lines.

use std::ops::Range;

use crate::{CellWidth, Row, RowEnd};

/// A single match in the terminal buffer (scrollback + screen).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    /// The first line containing this match (0 = oldest scrollback row).
    pub start_line: usize,
    /// Column spans covered by this match, one per row it touches.
    pub spans: Vec<(usize, Range<u16>)>,
}

/// Finds all non-overlapping matches of `query` in `rows`.
///
/// `first_line` is the line index of `rows[0]` (typically `0` when searching
/// from the oldest scrollback row). Adjacent rows connected by [`RowEnd::wraps`]
/// are searched as a single logical line so matches spanning a wrap boundary
/// are found.
pub fn find_matches(
    rows: &[Row],
    first_line: usize,
    query: &str,
    case_sensitive: bool,
) -> Vec<SearchMatch> {
    if query.is_empty() || rows.is_empty() {
        return Vec::new();
    }
    let needle = if case_sensitive {
        query.to_owned()
    } else {
        query.to_lowercase()
    };
    if needle.is_empty() {
        return Vec::new();
    }

    let mut matches = Vec::new();
    let mut row_idx = 0;
    while row_idx < rows.len() {
        let group_start = row_idx;
        while row_idx + 1 < rows.len() && rows[row_idx].end.wraps() {
            row_idx += 1;
        }
        let group_end = row_idx + 1;
        search_logical_line(
            &rows[group_start..group_end],
            first_line + group_start,
            &needle,
            case_sensitive,
            &mut matches,
        );
        row_idx = group_end;
    }
    matches
}

/// How many cells of `row` are searched: not the blank at the end of a
/// row that wraps before a wide character, nor the blanks at the end of
/// the last row of a logical line.
fn searched_cells(row: &Row, is_last_in_group: bool) -> usize {
    let mut cell_len = match row.end {
        RowEnd::WrappedBeforeWide => row.cells.len().saturating_sub(1),
        _ => row.cells.len(),
    };
    if is_last_in_group && !row.end.wraps() {
        while cell_len > 0 {
            let cell = &row.cells[cell_len - 1];
            if cell.ch == ' ' && cell.zero_width.is_empty() && cell.width == CellWidth::Narrow {
                cell_len -= 1;
            } else {
                break;
            }
        }
    }
    cell_len
}

/// Whether the logical line `group` holds `needle`, with its text made
/// as [`search_logical_line`] makes it.
fn logical_line_contains(group: &[Row], needle: &str, case_sensitive: bool) -> bool {
    let mut text = String::new();
    for (offset, row) in group.iter().enumerate() {
        let cell_len = searched_cells(row, offset + 1 == group.len());
        for cell in &row.cells[..cell_len] {
            if cell.width == CellWidth::WideSpacer {
                continue;
            }
            for &ch in std::iter::once(&cell.ch).chain(&cell.zero_width) {
                if case_sensitive {
                    text.push(ch);
                } else {
                    text.extend(ch.to_lowercase());
                }
            }
        }
    }
    text.contains(needle)
}

/// Searches one logical line (`group` of wrapped rows starting at `base_line`)
/// and appends any non-overlapping matches of `needle` to `out`.
fn search_logical_line(
    group: &[Row],
    base_line: usize,
    needle: &str,
    case_sensitive: bool,
    out: &mut Vec<SearchMatch>,
) {
    // Most lines hold no match: their text alone is made, which is far
    // quicker than the mapping below.
    if !logical_line_contains(group, needle, case_sensitive) {
        return;
    }
    // Build the logical line text together with a per-byte mapping back to
    // `(line, col_start, col_end)`. Mapping per byte keeps Unicode case-folding
    // expansions (where 1 char becomes multiple chars) completely safe.
    let mut text = String::new();
    let mut byte_map: Vec<(usize, u16, u16)> = Vec::new();

    for (offset, row) in group.iter().enumerate() {
        let line = base_line + offset;
        let cell_len = searched_cells(row, offset + 1 == group.len());
        for (col, cell) in row.cells[..cell_len].iter().enumerate() {
            if cell.width == CellWidth::WideSpacer {
                continue;
            }
            let col_start = col as u16;
            let col_end =
                col_start.saturating_add(if cell.width == CellWidth::Wide { 2 } else { 1 });
            let mut piece = String::with_capacity(4);
            piece.push(cell.ch);
            piece.extend(&cell.zero_width);
            let mapped = if case_sensitive {
                piece
            } else {
                piece.to_lowercase()
            };
            let bytes = mapped.len();
            text.push_str(&mapped);
            byte_map.extend(std::iter::repeat_n((line, col_start, col_end), bytes));
        }
    }

    if text.len() < needle.len() {
        return;
    }

    let mut pos = 0;
    while pos + needle.len() <= text.len() {
        let Some(found) = text[pos..].find(needle) else {
            break;
        };
        let match_start = pos + found;
        let match_end = match_start + needle.len();
        let mut spans: Vec<(usize, Range<u16>)> = Vec::new();
        for &(line, col_start, col_end) in &byte_map[match_start..match_end] {
            if let Some((last_line, last_range)) = spans.last_mut()
                && *last_line == line
            {
                last_range.start = last_range.start.min(col_start);
                last_range.end = last_range.end.max(col_end);
            } else {
                spans.push((line, col_start..col_end));
            }
        }
        if let Some(&(start_line, _)) = spans.first() {
            out.push(SearchMatch { start_line, spans });
        }
        pos = match_end;
    }
}

/// A line on which a search found what was looked for, as the search of
/// all panes lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineHit {
    /// The line, counted from the first line the terminal had, as the
    /// lines of [`TerminalCore::scrollback_evicted`](crate::TerminalCore::scrollback_evicted)
    /// are: the row the first match on it starts in.
    pub line: u64,
    /// What the row says, without the blanks at its end.
    pub text: String,
    /// Where in `text` the matches that start on the row are, in bytes.
    pub ranges: Vec<Range<usize>>,
}

/// The lines of `rows` on which `query` is found, one for each row that
/// a match starts on, oldest first. `first_line` is the line of
/// `rows[0]`. Matches are found as [`find_matches`] finds them, across
/// wrapped rows too.
pub fn line_hits(rows: &[Row], first_line: u64, query: &str, case_sensitive: bool) -> Vec<LineHit> {
    let mut hits: Vec<LineHit> = Vec::new();
    // Where each cell of the row of the last hit starts in its text.
    let mut starts: Vec<usize> = Vec::new();
    for found in find_matches(rows, 0, query, case_sensitive) {
        let Some((index, cols)) = found.spans.first() else {
            continue;
        };
        let line = first_line + *index as u64;
        if hits.last().is_none_or(|hit| hit.line != line) {
            let (text, cell_starts) = row_text(&rows[*index]);
            starts = cell_starts;
            hits.push(LineHit {
                line,
                text,
                ranges: Vec::new(),
            });
        }
        let hit = hits.last_mut().expect("a hit for the line is there");
        let byte = |col: u16| {
            starts
                .get(usize::from(col))
                .copied()
                .unwrap_or(hit.text.len())
        };
        let range = byte(cols.start)..byte(cols.end);
        hit.ranges.push(range);
    }
    hits
}

/// The text of `row` without the blanks at its end, and where in it each
/// cell starts, in bytes. A cell past the text, or the second half of a
/// wide character, starts where the next character does.
fn row_text(row: &Row) -> (String, Vec<usize>) {
    let mut text = String::new();
    let mut starts = Vec::with_capacity(row.cells.len());
    for cell in &row.cells {
        starts.push(text.len());
        if cell.width == CellWidth::WideSpacer {
            continue;
        }
        text.push(cell.ch);
        text.extend(&cell.zero_width);
    }
    let kept = text.trim_end_matches(' ').len();
    text.truncate(kept);
    for start in &mut starts {
        *start = (*start).min(kept);
    }
    (text, starts)
}
