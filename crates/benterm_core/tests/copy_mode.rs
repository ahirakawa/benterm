//! Moving through the lines of a terminal with keys, to select text and
//! copy it without a pointer.

use benterm_core::copy_mode::{Command, CopyMode, Grid, Motion, Position, Shape, command};
use benterm_core::{AlacrittyCore, GridSize, Row, TerminalCore};

/// The rows a terminal of `cols` columns shows after printing `lines`,
/// one per row.
fn rows(cols: u16, lines: &[&str]) -> Vec<Row> {
    let height = u16::try_from(lines.len()).unwrap();
    let mut core = AlacrittyCore::new(GridSize::new(height, cols), 0);
    core.feed(lines.join("\r\n").as_bytes());
    core.snapshot().rows
}

fn at(line: usize, col: u16) -> Position {
    Position { line, col }
}

/// Moves a cursor that starts at `from` by each of `motions` in turn, in a
/// view of 2 rows, and returns where it ends.
fn moved(rows: &[Row], from: Position, motions: &[Motion]) -> Position {
    let cols = u16::try_from(rows[0].cells.len()).unwrap();
    let grid = Grid {
        line_count: rows.len(),
        cols,
        page: 2,
    };
    let mut mode = CopyMode::new(from);
    for &motion in motions {
        mode.move_by(motion, &grid, |line| rows.get(line).cloned());
    }
    mode.cursor()
}

#[test]
fn arrows_and_hjkl_move_the_cursor() {
    let key = |name| command(name, false, false, false);
    for (name, motion) in [
        ("left", Motion::Left),
        ("h", Motion::Left),
        ("down", Motion::Down),
        ("j", Motion::Down),
        ("up", Motion::Up),
        ("k", Motion::Up),
        ("right", Motion::Right),
        ("l", Motion::Right),
    ] {
        assert_eq!(key(name), Some(Command::Move(motion)), "{name}");
    }
}

#[test]
fn keys_move_by_words_and_to_the_ends_of_a_line() {
    let key = |name| command(name, false, false, false);
    assert_eq!(key("w"), Some(Command::Move(Motion::NextWord)));
    assert_eq!(key("b"), Some(Command::Move(Motion::PreviousWord)));
    assert_eq!(key("e"), Some(Command::Move(Motion::WordEnd)));
    assert_eq!(key("0"), Some(Command::Move(Motion::LineStart)));
    assert_eq!(key("home"), Some(Command::Move(Motion::LineStart)));
    assert_eq!(key("$"), Some(Command::Move(Motion::LineEnd)));
    assert_eq!(key("end"), Some(Command::Move(Motion::LineEnd)));
    assert_eq!(
        command("left", false, false, true),
        Some(Command::Move(Motion::PreviousWord))
    );
    assert_eq!(
        command("right", false, false, true),
        Some(Command::Move(Motion::NextWord))
    );
}

#[test]
fn keys_choose_how_to_select_search_copy_and_leave() {
    assert_eq!(
        command("v", false, false, false),
        Some(Command::Select(Shape::Characters))
    );
    assert_eq!(
        command("v", true, false, false),
        Some(Command::Select(Shape::Lines))
    );
    assert_eq!(
        command("v", false, true, false),
        Some(Command::Select(Shape::Block))
    );
    assert_eq!(command("/", false, false, false), Some(Command::Search));
    assert_eq!(command("n", false, false, false), Some(Command::NextMatch));
    assert_eq!(
        command("n", true, false, false),
        Some(Command::PreviousMatch)
    );
    assert_eq!(command("y", false, false, false), Some(Command::Copy));
    assert_eq!(command("enter", false, false, false), Some(Command::Copy));
    assert_eq!(command("escape", false, false, false), Some(Command::Exit));
    assert_eq!(command("x", false, false, false), None);
    assert_eq!(command("h", false, true, false), None);
}

#[test]
fn the_cursor_moves_by_cells_and_stays_inside_the_grid() {
    let rows = rows(10, &["abc", "def", "ghi"]);
    assert_eq!(
        moved(&rows, at(0, 0), &[Motion::Left, Motion::Up]),
        at(0, 0)
    );
    assert_eq!(
        moved(&rows, at(0, 0), &[Motion::Right, Motion::Down]),
        at(1, 1)
    );
    assert_eq!(
        moved(&rows, at(2, 9), &[Motion::Right, Motion::Down]),
        at(2, 9)
    );
}

#[test]
fn the_cursor_steps_over_both_halves_of_a_wide_character() {
    let rows = rows(10, &["a漢b", "abcd"]);
    assert_eq!(moved(&rows, at(0, 0), &[Motion::Right]), at(0, 1));
    assert_eq!(moved(&rows, at(0, 1), &[Motion::Right]), at(0, 3));
    assert_eq!(moved(&rows, at(0, 3), &[Motion::Left]), at(0, 1));
    // Moving onto the second half lands on the first.
    assert_eq!(moved(&rows, at(1, 2), &[Motion::Up]), at(0, 1));
}

#[test]
fn word_keys_move_to_the_start_and_end_of_words() {
    let rows = rows(30, &["ls  -la foo/bar", "next line"]);
    assert_eq!(moved(&rows, at(0, 0), &[Motion::NextWord]), at(0, 4));
    assert_eq!(
        moved(&rows, at(0, 0), &[Motion::NextWord, Motion::NextWord]),
        at(0, 8)
    );
    // The last word of a line goes on to the first of the next.
    assert_eq!(moved(&rows, at(0, 8), &[Motion::NextWord]), at(1, 0));
    assert_eq!(moved(&rows, at(1, 0), &[Motion::PreviousWord]), at(0, 8));
    assert_eq!(moved(&rows, at(0, 5), &[Motion::PreviousWord]), at(0, 4));
    assert_eq!(moved(&rows, at(0, 0), &[Motion::WordEnd]), at(0, 1));
    assert_eq!(
        moved(&rows, at(0, 1), &[Motion::WordEnd]),
        at(0, 6),
        "from the end of a word, to the end of the next"
    );
}

#[test]
fn a_word_goes_on_across_a_wrapped_row() {
    let mut core = AlacrittyCore::new(GridSize::new(3, 5), 0);
    core.feed(b"abc defgh ij");
    let rows = core.snapshot().rows;
    assert_eq!(moved(&rows, at(0, 4), &[Motion::WordEnd]), at(1, 3));
    assert_eq!(moved(&rows, at(1, 2), &[Motion::PreviousWord]), at(0, 4));
}

#[test]
fn line_keys_move_to_the_first_column_and_the_last_character() {
    let rows = rows(20, &["  hello  ", ""]);
    assert_eq!(moved(&rows, at(0, 4), &[Motion::LineStart]), at(0, 0));
    assert_eq!(moved(&rows, at(0, 0), &[Motion::LineEnd]), at(0, 6));
    assert_eq!(moved(&rows, at(1, 5), &[Motion::LineEnd]), at(1, 0));
}

#[test]
fn page_keys_move_by_the_height_of_the_view_and_g_to_the_ends() {
    let rows = rows(10, &["a", "b", "c", "d", "e", "f"]);
    assert_eq!(moved(&rows, at(5, 0), &[Motion::PageUp]), at(3, 0));
    assert_eq!(moved(&rows, at(0, 0), &[Motion::PageDown]), at(2, 0));
    assert_eq!(moved(&rows, at(3, 4), &[Motion::Top]), at(0, 0));
    assert_eq!(moved(&rows, at(3, 4), &[Motion::Bottom]), at(5, 0));
}

#[test]
fn a_selection_reaches_from_where_it_started_to_the_cursor() {
    let rows = rows(10, &["abc", "def"]);
    let grid = Grid {
        line_count: 2,
        cols: 10,
        page: 2,
    };
    let row = |line: usize| rows.get(line).cloned();
    let mut mode = CopyMode::new(at(0, 1));
    assert_eq!(mode.selection(), None);
    mode.select(Shape::Characters);
    mode.move_by(Motion::Down, &grid, row);
    assert_eq!(
        mode.selection(),
        Some((at(0, 1), at(1, 1), Shape::Characters))
    );
    // Another shape keeps where the selection started.
    mode.select(Shape::Block);
    assert_eq!(mode.selection(), Some((at(0, 1), at(1, 1), Shape::Block)));
    // The same shape again stops selecting.
    mode.select(Shape::Block);
    assert_eq!(mode.selection(), None);
}

#[test]
fn the_cursor_keeps_its_line_when_old_lines_are_dropped() {
    let mut mode = CopyMode::new(at(5, 2));
    mode.select(Shape::Lines);
    mode.jump_to(at(7, 0));
    mode.shift_up(3);
    assert_eq!(mode.cursor(), at(4, 0));
    assert_eq!(mode.selection(), Some((at(2, 2), at(4, 0), Shape::Lines)));
    mode.shift_up(10);
    assert_eq!(mode.cursor(), at(0, 0));
    assert_eq!(mode.selection(), None, "the start of the selection is gone");
}

#[test]
fn moving_up_and_down_keeps_the_column_a_wide_character_moved_it_from() {
    let rows = rows(10, &["abcd", "a漢b", "abcd", ""]);
    // On the second half of 漢 the cursor shows the whole character, and
    // the next line takes the column it came from.
    assert_eq!(moved(&rows, at(0, 2), &[Motion::Down]), at(1, 1));
    assert_eq!(
        moved(&rows, at(0, 2), &[Motion::Down, Motion::Down]),
        at(2, 2)
    );
    assert_eq!(
        moved(&rows, at(0, 3), &[Motion::Down, Motion::Down, Motion::Down]),
        at(3, 3),
        "an empty line keeps the column too"
    );
    // A move along the line forgets the column.
    assert_eq!(
        moved(
            &rows,
            at(0, 2),
            &[Motion::Down, Motion::Right, Motion::Down]
        ),
        at(2, 3)
    );
}

#[test]
fn o_selects_the_output_of_the_command_at_the_cursor() {
    assert_eq!(
        command("o", false, false, false),
        Some(Command::SelectOutput)
    );
}

#[test]
fn whole_lines_can_be_selected_at_once() {
    let mut mode = CopyMode::new(at(7, 3));
    mode.select_lines(2..5);
    assert_eq!(mode.selection(), Some((at(2, 0), at(4, 0), Shape::Lines)));
    assert_eq!(mode.cursor(), at(4, 0));
}
