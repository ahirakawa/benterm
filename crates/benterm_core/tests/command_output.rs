//! The lines of one command, from the shell's marks (OSC 133): its
//! prompt (A), the start of its output (C) and the prompt after it.
//! Lines are counted as the prompts' lines are, from the first line the
//! terminal had.

use benterm_core::{AlacrittyCore, CommandLines, CommandPart, GridSize, NoCommand, TerminalCore};

const PROMPT: &str = "\x1b]133;A\x07";
const OUTPUT: &str = "\x1b]133;C\x07";
const END: &str = "\x1b]133;D;0\x07";

fn fed(rows: u16, scrollback_limit: usize, text: &str) -> AlacrittyCore {
    let mut core = AlacrittyCore::new(GridSize::new(rows, 20), scrollback_limit);
    core.feed(text.as_bytes());
    core
}

fn lines(lines: std::ops::Range<u64>, cut: bool) -> CommandLines {
    CommandLines { lines, cut }
}

/// A command as zsh runs it with Benterm's integration: the prompt and
/// the command on line `at`, the output after it, then the next prompt.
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
fn the_last_command_is_the_one_before_the_prompt_the_shell_waits_at() {
    // Lines 0 to 2 are `a`, 3 to 5 `b`, 6 the prompt the shell waits at.
    let text = format!(
        "{}{}{PROMPT}$ ",
        command("a", &["1", "2"]),
        command("b", &["3", "4"])
    );
    let core = fed(4, 100, &text);
    assert_eq!(
        core.last_command(CommandPart::Output),
        Ok(lines(4..6, false))
    );
    assert_eq!(
        core.last_command(CommandPart::CommandAndOutput),
        Ok(lines(3..6, false))
    );
}

#[test]
fn the_command_at_a_line_is_the_one_whose_prompt_is_at_or_above_it() {
    let text = format!(
        "{}{}{PROMPT}$ ",
        command("a", &["1", "2"]),
        command("b", &["3", "4"])
    );
    let core = fed(4, 100, &text);
    for line in 0..3 {
        assert_eq!(
            core.command_at(line, CommandPart::Output),
            Ok(lines(1..3, false)),
            "line {line}"
        );
    }
    assert_eq!(
        core.command_at(0, CommandPart::CommandAndOutput),
        Ok(lines(0..3, false))
    );
    assert_eq!(
        core.command_at(5, CommandPart::Output),
        Ok(lines(4..6, false))
    );
}

#[test]
fn a_command_still_running_reaches_to_the_cursor() {
    let text = format!("{}{PROMPT}$ b\r\n{OUTPUT}3\r\n4", command("a", &["1"]));
    let core = fed(4, 100, &text);
    assert_eq!(
        core.command_at(3, CommandPart::Output),
        Ok(lines(3..5, false))
    );
    // The last command that finished is still `a`.
    assert_eq!(
        core.last_command(CommandPart::Output),
        Ok(lines(1..2, false))
    );
}

#[test]
fn the_prompt_the_shell_waits_at_has_no_command() {
    let core = fed(4, 100, &format!("{}{PROMPT}$ ", command("a", &["1"])));
    assert_eq!(
        core.command_at(2, CommandPart::Output),
        Err(NoCommand::NotYet)
    );
    let first = fed(4, 100, &format!("{PROMPT}$ "));
    assert_eq!(
        first.last_command(CommandPart::Output),
        Err(NoCommand::NotYet)
    );
}

#[test]
fn without_the_marks_there_is_no_command() {
    let core = fed(4, 100, "$ a\r\n1\r\n$ ");
    assert_eq!(
        core.last_command(CommandPart::Output),
        Err(NoCommand::NoMarks)
    );
    assert_eq!(
        core.command_at(1, CommandPart::Output),
        Err(NoCommand::NoMarks)
    );
}

#[test]
fn blank_lines_at_the_end_of_the_output_are_left_out() {
    let text = format!("{}{PROMPT}$ ", command("a", &["1", "", "  "]));
    let core = fed(6, 100, &text);
    assert_eq!(
        core.last_command(CommandPart::Output),
        Ok(lines(1..2, false))
    );
}

#[test]
fn a_command_with_no_output_has_no_lines() {
    let text = format!("{}{PROMPT}$ ", command("true", &[]));
    let core = fed(4, 100, &text);
    assert_eq!(
        core.last_command(CommandPart::Output),
        Ok(lines(1..1, false))
    );
    assert_eq!(
        core.last_command(CommandPart::CommandAndOutput),
        Ok(lines(0..1, false))
    );
}

#[test]
fn without_the_start_of_the_output_it_starts_after_the_line_of_the_prompt() {
    // bash with Benterm's integration marks prompts and ends, not starts.
    let text = format!("{PROMPT}$ a\r\n1\r\n2\r\n{END}{PROMPT}$ ");
    let core = fed(4, 100, &text);
    assert_eq!(
        core.last_command(CommandPart::Output),
        Ok(lines(1..3, false))
    );
    // A command line that wraps takes the rows it wrapped onto.
    let long = "x".repeat(30);
    let text = format!("{PROMPT}$ {long}\r\n1\r\n{END}{PROMPT}$ ");
    let core = fed(4, 100, &text);
    assert_eq!(
        core.last_command(CommandPart::Output),
        Ok(lines(2..3, false))
    );
}

#[test]
fn output_whose_start_left_the_scrollback_is_cut_to_what_is_kept() {
    // Four rows of scrollback and four of screen: `a`'s prompt and its
    // first lines of output are dropped.
    let output: Vec<String> = (1..=10).map(|n| n.to_string()).collect();
    let output: Vec<&str> = output.iter().map(String::as_str).collect();
    let text = format!("{}{PROMPT}$ ", command("a", &output));
    let core = fed(4, 4, &text);
    let evicted = core.scrollback_evicted();
    assert!(evicted > 1, "{evicted}");
    assert_eq!(
        core.last_command(CommandPart::Output),
        Ok(lines(evicted..11, true))
    );
    assert_eq!(
        core.last_command(CommandPart::CommandAndOutput),
        Ok(lines(evicted..11, true))
    );
}

#[test]
fn a_full_reset_forgets_the_commands() {
    let mut core = fed(4, 100, &format!("{}{PROMPT}$ ", command("a", &["1"])));
    core.feed(b"\x1bc");
    assert_eq!(
        core.last_command(CommandPart::Output),
        Err(NoCommand::NoMarks)
    );
}
