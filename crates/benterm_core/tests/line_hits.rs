//! The lines the search of all panes lists: one for each row a match
//! starts on, with the text of the row and where the matches are in it.

use benterm_core::{Cell, CellWidth, LineHit, Row, RowEnd, line_hits};

/// A row of `cols` cells that says `text`.
fn row(text: &str, cols: usize, end: RowEnd) -> Row {
    let mut cells = Vec::with_capacity(cols);
    for ch in text.chars() {
        if unicode_width::UnicodeWidthChar::width(ch) == Some(2) {
            cells.push(Cell {
                ch,
                width: CellWidth::Wide,
                ..Cell::default()
            });
            cells.push(Cell {
                ch: ' ',
                width: CellWidth::WideSpacer,
                ..Cell::default()
            });
        } else {
            cells.push(Cell {
                ch,
                ..Cell::default()
            });
        }
    }
    cells.resize(cols, Cell::default());
    Row { cells, end }
}

/// A line with its matches given as the bytes they start and end at.
fn hit(line: u64, text: &str, ranges: &[(usize, usize)]) -> LineHit {
    LineHit {
        line,
        text: text.to_owned(),
        ranges: ranges.iter().map(|&(start, end)| start..end).collect(),
    }
}

#[test]
fn each_row_with_a_match_is_one_line_counted_from_the_first_line_given() {
    let rows = [
        row("needle one", 20, RowEnd::LineEnd),
        row("nothing", 20, RowEnd::LineEnd),
        row("Needle and needle", 20, RowEnd::LineEnd),
    ];
    assert_eq!(
        line_hits(&rows, 1000, "needle", false),
        [
            hit(1000, "needle one", &[(0, 6)]),
            hit(1002, "Needle and needle", &[(0, 6), (11, 17)]),
        ]
    );
}

#[test]
fn case_is_told_apart_only_when_asked() {
    let rows = [row("Needle needle", 20, RowEnd::LineEnd)];
    assert_eq!(
        line_hits(&rows, 0, "Needle", true),
        [hit(0, "Needle needle", &[(0, 6)])]
    );
}

#[test]
fn nothing_is_found_for_an_empty_query() {
    let rows = [row("needle", 20, RowEnd::LineEnd)];
    assert!(line_hits(&rows, 0, "", false).is_empty());
}

#[test]
fn the_ranges_are_in_bytes_of_the_text_past_wide_characters() {
    let rows = [row("あいneedle", 20, RowEnd::LineEnd)];
    assert_eq!(
        line_hits(&rows, 3, "needle", false),
        [hit(3, "あいneedle", &[(6, 12)])]
    );
    assert_eq!(
        line_hits(&rows, 3, "い", false),
        [hit(3, "あいneedle", &[(3, 6)])]
    );
}

#[test]
fn a_match_across_a_wrap_is_listed_on_the_row_it_starts_in() {
    let rows = [
        row("abcnee", 6, RowEnd::Wrapped),
        row("dle", 6, RowEnd::LineEnd),
    ];
    assert_eq!(
        line_hits(&rows, 7, "needle", false),
        [hit(7, "abcnee", &[(3, 6)])]
    );
}
