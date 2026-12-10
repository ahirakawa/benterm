//! The shell's marks around a command (OSC 133, the semantic prompt
//! marks of FinalTerm). `alacritty_terminal` drops them, so
//! [`Scanner`](crate::scan::Scanner) picks out the ones the app uses: the
//! end of a command, which tells its exit code, and the start of a
//! prompt, at which what the program before it was doing is over. The
//! core also keeps the lines the prompts started on, for the view to
//! scroll to.
//!
//! The marks of the input and the start of a command (`B`, `C`) are no
//! events, and alacritty shows nothing for any mark.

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
        // OSC 133 ; A [; options]
        [b"133", b"A", ..] => Some(TerminalEvent::PromptStarted),
        _ => None,
    }
}

/// The lines on which prompts started. A line is counted from the first
/// line the terminal had, scrollback and screen together, so it stays
/// the same while rows scroll up and while old rows are dropped.
#[derive(Debug, Default)]
pub(crate) struct PromptLines {
    lines: BTreeSet<u64>,
}

impl PromptLines {
    pub(crate) fn record(&mut self, line: u64) {
        self.lines.insert(line);
    }

    /// Forgets the prompts on lines before `line`, which have been
    /// dropped.
    pub(crate) fn forget_before(&mut self, line: u64) {
        self.lines = self.lines.split_off(&line);
    }

    /// Forgets the prompts on `lines`, whose text has been erased.
    pub(crate) fn forget(&mut self, lines: Range<u64>) {
        let mut after = self.lines.split_off(&lines.start);
        let mut kept_after = after.split_off(&lines.end);
        self.lines.append(&mut kept_after);
        after.clear();
    }

    /// Forgets every prompt.
    pub(crate) fn clear(&mut self) {
        self.lines.clear();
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
}
