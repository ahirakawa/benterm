//! Folding the output of a command away from view: which lines a fold
//! hides, and how the rows on view are counted past them. The lines of
//! the terminal stay as they are.

use benterm_core::fold::{Fold, FoldMap, Folds};
use benterm_core::{AlacrittyCore, CommandLines, CommandPart, GridSize, TerminalCore};

const PROMPT: &str = "\x1b]133;A\x07";
const OUTPUT: &str = "\x1b]133;C\x07";
const END: &str = "\x1b]133;D;0\x07";

fn lines(lines: std::ops::Range<u64>, cut: bool) -> CommandLines {
    CommandLines { lines, cut }
}

fn command(name: &str, output: &[&str]) -> String {
    let mut text = format!("{PROMPT}$ {name}\r\n{OUTPUT}");
    for line in output {
        text.push_str(line);
        text.push_str("\r\n");
    }
    text.push_str(END);
    text
}

#[test]
fn a_fold_hides_the_output_and_keeps_the_command_line() {
    // `a` is on line 0, its output on lines 1 to 3.
    let fold = Fold::new(0, lines(1..4, false), 0).expect("there is output");
    assert_eq!(fold.hidden, 1..4);
    assert_eq!(fold.command_line(), 0);
    assert_eq!(fold.hidden_count(), 3);
}

#[test]
fn a_fold_of_output_whose_start_was_dropped_keeps_the_first_line_kept() {
    // Lines before 5 have been dropped: the first line kept tells what is
    // folded there.
    let fold = Fold::new(0, lines(5..9, true), 5).expect("there is output");
    assert_eq!(fold.hidden, 6..9);
    assert_eq!(fold.command_line(), 5);
    // The prompt was dropped, the output was not.
    let fold = Fold::new(3, lines(5..9, false), 5).expect("there is output");
    assert_eq!(fold.hidden, 6..9);
}

#[test]
fn nothing_is_folded_without_output() {
    assert_eq!(Fold::new(0, lines(1..1, false), 0), None);
    assert_eq!(Fold::new(0, lines(5..6, true), 5), None);
}

#[test]
fn the_output_of_a_command_the_core_found_is_what_is_folded() {
    let text = format!(
        "{}{}{PROMPT}$ ",
        command("a", &["1", "2"]),
        command("b", &["3", "4"])
    );
    let mut core = AlacrittyCore::new(GridSize::new(4, 20), 100);
    core.feed(text.as_bytes());
    let output = core.command_at(3, CommandPart::Output).unwrap();
    let fold = Fold::new(3, output, core.scrollback_evicted()).unwrap();
    assert_eq!(fold.hidden, 4..6);
}

fn two_folds() -> Folds {
    // Lines 2 to 4 and 8 to 9 are hidden; 1 and 7 are the command lines.
    let mut folds = Folds::default();
    folds.add(Fold::new(7, lines(8..10, false), 0).unwrap());
    folds.add(Fold::new(1, lines(2..5, false), 0).unwrap());
    folds
}

#[test]
fn folds_are_found_by_their_prompt_by_a_hidden_line_and_by_the_command_line() {
    let folds = two_folds();
    assert_eq!(
        folds.of_prompt(7).map(|fold| fold.hidden.clone()),
        Some(8..10)
    );
    assert_eq!(folds.containing(3).map(|fold| fold.prompt), Some(1));
    assert_eq!(folds.containing(1), None);
    assert_eq!(folds.containing(5), None);
    assert_eq!(folds.on_command_line(7).map(|fold| fold.prompt), Some(7));
    assert_eq!(folds.on_command_line(8), None);
}

#[test]
fn a_fold_is_taken_away_by_its_prompt() {
    let mut folds = two_folds();
    assert!(folds.remove(1));
    assert!(!folds.remove(1));
    assert_eq!(folds.containing(3), None);
    assert!(folds.containing(9).is_some());
}

#[test]
fn rows_skip_the_hidden_lines() {
    let map = two_folds().map(0);
    // Rows 0 1 | 2 3 4 5 | 6 7: lines 0 1 | 5 6 7 | 10 11 ...
    let shown: Vec<usize> = (0..8).map(|row| map.line_of(row)).collect();
    assert_eq!(shown, [0, 1, 5, 6, 7, 10, 11, 12]);
    assert_eq!(map.row_of(0), Ok(0));
    assert_eq!(map.row_of(5), Ok(2));
    assert_eq!(map.row_of(10), Ok(5));
    // A hidden line is under the row of its command line.
    assert_eq!(map.row_of(3), Err(1));
    assert_eq!(map.row_of(9), Err(4));
    assert_eq!(map.rows(12), 7);
    assert_eq!(map.hidden_count(), 5);
}

#[test]
fn the_map_counts_from_the_first_line_kept() {
    // Line 0 has been dropped: line 1 is the first of the view, and the
    // view's lines are one less.
    let map = two_folds().map(1);
    assert_eq!(map.line_of(0), 0);
    assert_eq!(map.line_of(1), 4);
    assert_eq!(map.row_of(8), Err(3));
}

#[test]
fn without_folds_rows_are_lines() {
    let map = FoldMap::default();
    assert_eq!(map.line_of(7), 7);
    assert_eq!(map.row_of(7), Ok(7));
    assert_eq!(map.rows(9), 9);
    assert!(map.is_empty());
}

#[test]
fn the_folds_that_no_longer_fit_are_dropped() {
    let mut folds = two_folds();
    folds.retain(|fold| fold.prompt != 7);
    assert!(folds.of_prompt(7).is_none());
    assert!(folds.of_prompt(1).is_some());
    folds.clear();
    assert!(folds.is_empty());
}
