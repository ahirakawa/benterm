//! The shell's marks around a command (OSC 133, the semantic prompt
//! marks of FinalTerm). `alacritty_terminal` drops them, so
//! [`Scanner`](crate::scan::Scanner) picks out the ones the app uses: the
//! start of a command, which may tell its line, the end of a command,
//! which tells its exit code, and the start of a prompt, at which what
//! the program before it was doing is over. The core also keeps the
//! lines the prompts started on, for the view to scroll to.
//!
//! The core keeps the lines on which the output of commands started too,
//! for the app to copy the output of one command.
//!
//! The mark of the input (`B`) is no event, and alacritty shows nothing
//! for any mark.

use std::collections::BTreeSet;
use std::ops::{Bound, Range};

use crate::event::TerminalEvent;

/// `params` are the fields of an OSC sequence, split at semicolons.
pub(crate) fn parse(params: &[&[u8]]) -> Option<TerminalEvent> {
    match params {
        // OSC 133 ; D [; exit code [; options]]
        [b"133", b"D", rest @ ..] => {
            let exit_code = rest
                .first()
                .and_then(|field| std::str::from_utf8(field).ok())
                .and_then(|text| text.parse().ok());
            Some(TerminalEvent::CommandFinished { exit_code })
        }
        // OSC 133 ; C [; options], kitty's `cmdline_url=` among them
        [b"133", b"C", options @ ..] => {
            let command = options
                .iter()
                .find_map(|option| option.strip_prefix(b"cmdline_url="))
                .map(|encoded| command_line(&percent_decoded(encoded)));
            Some(TerminalEvent::CommandStarted { command })
        }
        // OSC 133 ; A [; options]
        [b"133", b"A", ..] => Some(TerminalEvent::PromptStarted),
        _ => None,
    }
}

/// The most characters of the line of a command that are kept, the
/// ellipsis at the end of a longer one among them.
pub const COMMAND_CHARS: usize = 120;

/// Undoes the encoding of a URL: `%` and two hex digits stand for a
/// byte. A `%` without them stands for itself.
fn percent_decoded(encoded: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(encoded.len());
    let mut rest = encoded;
    while let Some((&first, after)) = rest.split_first() {
        let byte = (first == b'%')
            .then(|| after.get(..2))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match byte {
            Some(byte) => {
                bytes.push(byte);
                rest = &after[2..];
            }
            None => {
                bytes.push(first);
                rest = after;
            }
        }
    }
    bytes
}

/// The first line of a command as the app shows it: a tab is a space,
/// other control characters are left out, and a long one is cut.
fn command_line(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let first = text.split(['\n', '\r']).next().unwrap_or_default();
    let line: String = first
        .chars()
        .filter_map(|c| match c {
            '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect();
    let line = line.trim();
    if line.chars().count() <= COMMAND_CHARS {
        return line.to_owned();
    }
    let mut cut: String = line.chars().take(COMMAND_CHARS - 1).collect();
    cut.push('…');
    cut
}

/// The lines on which prompts started, and those on which the output of
/// commands started (OSC 133 ; C). A line is counted from the first line
/// the terminal had, scrollback and screen together, so it stays the
/// same while rows scroll up and while old rows are dropped.
#[derive(Debug, Default)]
pub(crate) struct PromptLines {
    lines: BTreeSet<u64>,
    outputs: BTreeSet<u64>,
}

impl PromptLines {
    pub(crate) fn record(&mut self, line: u64) {
        self.lines.insert(line);
    }

    /// Keeps `line` as the start of the output of a command.
    pub(crate) fn record_output(&mut self, line: u64) {
        self.outputs.insert(line);
    }

    /// Forgets the marks on lines before `line`, which have been dropped,
    /// but the last of each: the command it marks may go on in the lines
    /// that are kept.
    pub(crate) fn forget_before(&mut self, line: u64) {
        for marks in [&mut self.lines, &mut self.outputs] {
            let kept = marks.split_off(&line);
            let last = marks.last().copied();
            *marks = kept;
            marks.extend(last);
        }
    }

    /// Forgets the marks on `lines`, whose text has been erased.
    pub(crate) fn forget(&mut self, lines: Range<u64>) {
        for marks in [&mut self.lines, &mut self.outputs] {
            let mut after = marks.split_off(&lines.start);
            let mut kept_after = after.split_off(&lines.end);
            marks.append(&mut kept_after);
        }
    }

    /// Forgets every mark.
    pub(crate) fn clear(&mut self) {
        self.lines.clear();
        self.outputs.clear();
    }

    /// Whether any prompt is kept.
    pub(crate) fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// The last prompt before `line`.
    pub(crate) fn before(&self, line: u64) -> Option<u64> {
        self.lines.range(..line).next_back().copied()
    }

    /// The first prompt after `line`.
    pub(crate) fn after(&self, line: u64) -> Option<u64> {
        self.lines
            .range((Bound::Excluded(line), Bound::Unbounded))
            .next()
            .copied()
    }

    /// The first start of output in `lines`.
    pub(crate) fn output_in(&self, lines: Range<u64>) -> Option<u64> {
        self.outputs.range(lines).next().copied()
    }
}

/// Which lines of a command to take.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandPart {
    /// What the command printed.
    Output,
    /// The prompt with the command line, and what the command printed.
    CommandAndOutput,
}

/// The lines of a command that the terminal still has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandLines {
    /// Counted as the prompts' lines are. Empty when the command printed
    /// nothing, or when nothing of it is kept.
    pub lines: Range<u64>,
    /// Whether the first lines of it have been dropped from the
    /// scrollback, so that `lines` holds only the rest.
    pub cut: bool,
}

/// Why there is no command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoCommand {
    /// The shell marks no prompts.
    NoMarks,
    /// No command has run there yet: the prompt the shell waits at, or
    /// a line above the first prompt.
    NotYet,
}
