//! The output of commands folded away from view. A fold leaves the lines
//! of the terminal as they are: it tells the view which lines it does not
//! draw, and [`FoldMap`] counts the rows on view past them.
//!
//! Lines are counted as the prompts' lines are, from the first line the
//! terminal had (see [`CommandLines`]).

use std::ops::Range;

use crate::command_mark::CommandLines;

/// The output of one command, folded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fold {
    /// The line of the command's prompt.
    pub prompt: u64,
    /// The output as it was found when it was folded. A fold whose
    /// command is found otherwise since no longer fits it.
    pub output: CommandLines,
    /// The lines not drawn.
    pub hidden: Range<u64>,
}

impl Fold {
    /// The fold of `output`, the output of the command whose prompt is on
    /// `prompt`, when `kept_from` is the oldest line kept. The line above
    /// the output, the command line, stays on view to tell what is folded
    /// there; when it is no longer kept, the first line of the output
    /// does. `None` when nothing is left to fold.
    pub fn new(prompt: u64, output: CommandLines, kept_from: u64) -> Option<Self> {
        let start = output.lines.start.max(kept_from + 1);
        let hidden = start..output.lines.end;
        (!hidden.is_empty()).then_some(Self {
            prompt,
            output,
            hidden,
        })
    }

    /// The line on view above the hidden ones.
    pub fn command_line(&self) -> u64 {
        self.hidden.start - 1
    }

    pub fn hidden_count(&self) -> u64 {
        self.hidden.end - self.hidden.start
    }
}

/// The folds of a terminal, in the order of their lines. They do not
/// overlap, as the outputs of two commands do not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folds {
    folds: Vec<Fold>,
}

impl Folds {
    /// Adds `fold`, in place of one of the same prompt.
    pub fn add(&mut self, fold: Fold) {
        self.folds.retain(|old| {
            old.prompt != fold.prompt
                && (old.hidden.end <= fold.hidden.start || fold.hidden.end <= old.hidden.start)
        });
        let at = self
            .folds
            .partition_point(|old| old.hidden.start < fold.hidden.start);
        self.folds.insert(at, fold);
    }

    /// Takes away the fold of the command on `prompt`, if there is one.
    pub fn remove(&mut self, prompt: u64) -> bool {
        let before = self.folds.len();
        self.folds.retain(|fold| fold.prompt != prompt);
        self.folds.len() != before
    }

    pub fn of_prompt(&self, prompt: u64) -> Option<&Fold> {
        self.folds.iter().find(|fold| fold.prompt == prompt)
    }

    /// The fold that hides `line`.
    pub fn containing(&self, line: u64) -> Option<&Fold> {
        self.folds.iter().find(|fold| fold.hidden.contains(&line))
    }

    /// The fold whose command line is `line`.
    pub fn on_command_line(&self, line: u64) -> Option<&Fold> {
        self.folds.iter().find(|fold| fold.command_line() == line)
    }

    pub fn retain(&mut self, keep: impl FnMut(&Fold) -> bool) {
        self.folds.retain(keep);
    }

    pub fn clear(&mut self) {
        self.folds.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.folds.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Fold> {
        self.folds.iter()
    }

    /// The rows of a view whose line 0 is `first`, the oldest line kept.
    pub fn map(&self, first: u64) -> FoldMap {
        let at = |line: u64| usize::try_from(line.saturating_sub(first)).unwrap_or(usize::MAX);
        FoldMap {
            hidden: self
                .folds
                .iter()
                .filter(|fold| fold.hidden.end > first)
                .map(|fold| at(fold.hidden.start)..at(fold.hidden.end))
                .collect(),
        }
    }
}

/// The rows on view of lines some of which are folded away. Lines are
/// those of the view, from 0 for the oldest line kept, and row 0 is the
/// row of line 0. Past the last line rows go on one to a line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoldMap {
    /// In order, apart.
    hidden: Vec<Range<usize>>,
}

impl FoldMap {
    /// Whether no line is hidden: each row is the line of its number.
    pub fn is_empty(&self) -> bool {
        self.hidden.is_empty()
    }

    /// The line on row `row`.
    pub fn line_of(&self, row: usize) -> usize {
        let mut line = row;
        for hidden in &self.hidden {
            if hidden.start <= line {
                line += hidden.len();
            } else {
                break;
            }
        }
        line
    }

    /// The row of `line`, or for a hidden line `Err` with the row of the
    /// line above the hidden ones.
    pub fn row_of(&self, line: usize) -> Result<usize, usize> {
        let mut skipped = 0;
        for hidden in &self.hidden {
            if hidden.end <= line {
                skipped += hidden.len();
            } else if hidden.start <= line {
                return Err((hidden.start - skipped).saturating_sub(1));
            } else {
                break;
            }
        }
        Ok(line - skipped)
    }

    /// The number of rows of `line_count` lines.
    pub fn rows(&self, line_count: usize) -> usize {
        let hidden: usize = self
            .hidden
            .iter()
            .map(|hidden| hidden.end.min(line_count).saturating_sub(hidden.start))
            .sum();
        line_count - hidden
    }

    /// The number of lines hidden.
    pub fn hidden_count(&self) -> usize {
        self.hidden.iter().map(ExactSizeIterator::len).sum()
    }
}
