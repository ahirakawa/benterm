//! The lines on which the shell started its prompts (OSC 133 ; A), for
//! the view to scroll from one prompt to another. A line is counted from
//! the first line the terminal had, so it stays the same while the rows
//! scroll up and while old rows are dropped from the scrollback.

use benterm_core::{AlacrittyCore, GridSize, TerminalCore};

const PROMPT: &str = "\x1b]133;A\x07";

fn fed(rows: u16, scrollback_limit: usize, text: &str) -> AlacrittyCore {
    let mut core = AlacrittyCore::new(GridSize::new(rows, 20), scrollback_limit);
    core.feed(text.as_bytes());
    core
}

#[test]
fn the_prompts_before_and_after_a_line_are_found() {
    // Line 0 is the first prompt, 1 to 4 its output, 5 the second prompt.
    let core = fed(
        4,
        100,
        &format!("{PROMPT}$ a\r\n1\r\n2\r\n3\r\n4\r\n{PROMPT}$ b\r\n5\r\n"),
    );
    assert_eq!(core.prompt_before(7), Some(5));
    assert_eq!(core.prompt_before(5), Some(0));
    assert_eq!(core.prompt_before(0), None);
    assert_eq!(core.prompt_after(0), Some(5));
    assert_eq!(core.prompt_after(3), Some(5));
    assert_eq!(core.prompt_after(5), None);
}

#[test]
fn without_the_marks_there_is_no_prompt() {
    let core = fed(4, 100, "$ a\r\n1\r\n2\r\n3\r\n4\r\n$ b\r\n");
    assert_eq!(core.prompt_before(100), None);
    assert_eq!(core.prompt_after(0), None);
}

#[test]
fn a_prompt_whose_line_left_the_scrollback_is_forgotten() {
    // Two rows of scrollback: the first prompt is dropped, and the lines
    // keep their numbers.
    let core = fed(
        4,
        2,
        &format!("{PROMPT}$ a\r\n1\r\n2\r\n3\r\n4\r\n{PROMPT}$ b\r\n5\r\n"),
    );
    assert_eq!(core.scrollback_evicted(), 2);
    assert_eq!(core.prompt_before(7), Some(5));
    assert_eq!(core.prompt_before(5), None);
}

#[test]
fn a_prompt_on_the_alternate_screen_is_not_kept() {
    let core = fed(4, 100, &format!("\x1b[?1049h{PROMPT}$ "));
    assert_eq!(core.prompt_before(100), None);
}

/// The text of `line`, counted as the prompts' lines are.
fn line_text(core: &AlacrittyCore, line: u64) -> String {
    let index = usize::try_from(line - core.scrollback_evicted()).unwrap();
    let history = core.scrollback_len();
    let row = if index < history {
        core.scrollback_rows(index..index + 1).remove(0)
    } else {
        let row = u16::try_from(index - history).unwrap();
        core.screen_rows(row..row + 1).remove(0)
    };
    row.text().trim_end().to_owned()
}

/// The text of the last prompt kept, or `None` without one.
fn last_prompt(core: &AlacrittyCore) -> Option<String> {
    core.prompt_before(u64::MAX)
        .map(|line| line_text(core, line))
}

#[test]
fn a_full_reset_forgets_the_prompts() {
    let mut core = fed(4, 100, &format!("{PROMPT}$ a\r\n"));
    core.feed(b"\x1bc");
    assert_eq!(core.prompt_before(u64::MAX), None);
}

#[test]
fn a_full_reset_on_the_alternate_screen_forgets_the_prompts() {
    let mut core = fed(4, 100, &format!("{PROMPT}$ a\r\n\x1b[?1049h"));
    core.feed(b"\x1bc");
    assert_eq!(core.prompt_before(u64::MAX), None);
}

#[test]
fn erasing_the_screen_below_the_cursor_forgets_its_prompts() {
    let mut core = fed(4, 100, &format!("{PROMPT}$ a\r\n1\r\n{PROMPT}$ b\r\n"));
    core.feed(b"\x1b[2;1H\x1b[J");
    assert_eq!(last_prompt(&core).as_deref(), Some("$ a"));
    core.feed(b"\x1b[H\x1b[J");
    assert_eq!(core.prompt_before(u64::MAX), None);
}

#[test]
fn erasing_the_screen_above_the_cursor_forgets_its_prompts() {
    let mut core = fed(4, 100, &format!("{PROMPT}$ a\r\n1\r\n{PROMPT}$ b\r\n"));
    core.feed(b"\x1b[2;1H\x1b[1J");
    assert_eq!(core.prompt_after(0), Some(2));
    assert_eq!(core.prompt_before(2), None);
}

#[test]
fn a_pane_made_lower_keeps_the_prompts_on_their_text() {
    // The scrollback is full and the cursor is on the last row, so the
    // top row goes into the scrollback and its oldest row is dropped.
    let mut core = fed(
        4,
        2,
        &format!("{PROMPT}$ a\r\n1\r\n2\r\n3\r\n4\r\n{PROMPT}$ b\r\n5\r\n6"),
    );
    core.resize(GridSize::new(3, 20));
    assert_eq!(last_prompt(&core).as_deref(), Some("$ b"));
}

#[test]
fn a_line_feed_in_a_scrolling_region_below_the_top_drops_nothing() {
    // The scrollback is full and holds the prompt.
    let mut core = fed(4, 2, &format!("{PROMPT}$ a\r\n1\r\n2\r\n3\r\n4\r\n5"));
    core.feed(b"\x1b[2;4r\x1b[4;1H\n");
    assert_eq!(last_prompt(&core).as_deref(), Some("$ a"));
}

#[test]
fn a_prompt_after_output_that_fills_the_row_is_on_the_next_row() {
    let core = fed(4, 100, &format!("{}{PROMPT}$ b", "x".repeat(20)));
    assert_eq!(core.prompt_before(u64::MAX), Some(1));
    assert_eq!(last_prompt(&core).as_deref(), Some("$ b"));
}

#[test]
fn with_one_row_of_scrollback_a_return_at_the_right_edge_is_no_wrap() {
    let core = fed(2, 1, &format!("a\r\n{PROMPT}$ b\r\n{}\r\n", "y".repeat(20)));
    assert_eq!(core.scrollback_evicted(), 1);
    assert_eq!(last_prompt(&core).as_deref(), Some("$ b"));
}

#[test]
fn without_a_scrollback_no_prompt_is_kept() {
    // The view cannot scroll, and the lines that leave the screen are not
    // counted.
    let core = fed(2, 0, &format!("{PROMPT}$ a\r\n1\r\n2\r\n"));
    assert_eq!(core.prompt_before(u64::MAX), None);
}

#[test]
fn the_prompts_stay_after_a_visit_to_the_alternate_screen() {
    let mut core = fed(4, 100, &format!("{PROMPT}$ a\r\n1\r\n{PROMPT}$ b\r\n"));
    core.feed(b"\x1b[?1049hfull screen\r\n\x1b[?1049l");
    assert_eq!(core.prompt_before(u64::MAX), Some(2));
    assert_eq!(core.prompt_before(2), Some(0));
    assert_eq!(last_prompt(&core).as_deref(), Some("$ b"));
}
