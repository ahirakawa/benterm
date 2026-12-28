//! Copy mode: moving a cursor of its own through the lines of a terminal
//! with keys, to select text and copy it without a pointer.
//!
//! Lines are numbered from the oldest scrollback row (0) to the last
//! screen row, so a line keeps its number while the scrollback grows.

use crate::{CellWidth, Row, RowEnd};

/// A cell: its line and its column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position {
    pub line: usize,
    pub col: u16,
}

/// How a selection takes the cells between its two ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shape {
    /// The characters from one end to the other, in reading order.
    Characters,
    /// Whole lines.
    Lines,
    /// The same columns of every line.
    Block,
}

/// Where a key moves the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    /// To the start of the next word.
    NextWord,
    /// To the start of this word, or of the one before.
    PreviousWord,
    /// To the end of this word, or of the next.
    WordEnd,
    /// To the first column.
    LineStart,
    /// To the last character that is not a blank.
    LineEnd,
    /// To the oldest line.
    Top,
    /// To the last line.
    Bottom,
    PageUp,
    PageDown,
}

/// What a key does in copy mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Command {
    Move(Motion),
    /// Starts selecting in this shape, changes the shape, or with the
    /// shape already in use stops selecting.
    Select(Shape),
    /// Selects the lines of the output of the command at the cursor, as
    /// the shell marks it.
    SelectOutput,
    /// Copies what is selected and leaves the mode.
    Copy,
    /// Leaves the mode.
    Exit,
    /// Opens the search of the pane.
    Search,
    NextMatch,
    PreviousMatch,
}

/// The command of a key, if it has one: `key` is the name of the key, as
/// `left`, `$` or `v`, with the modifiers held. A key with Command is
/// not given here.
pub fn command(key: &str, shift: bool, control: bool, alt: bool) -> Option<Command> {
    use Command::{Copy, Exit, Move, NextMatch, PreviousMatch, Search, Select, SelectOutput};
    use Motion::*;
    let command = match (key, shift, control, alt) {
        ("v", false, true, false) => Select(Shape::Block),
        (_, _, true, _) => return None,
        ("left", false, _, true) => Move(PreviousWord),
        ("right", false, _, true) => Move(NextWord),
        (_, _, _, true) => return None,
        ("left" | "h", false, ..) => Move(Left),
        ("right" | "l", false, ..) => Move(Right),
        ("up" | "k", false, ..) => Move(Up),
        ("down" | "j", false, ..) => Move(Down),
        ("w", false, ..) => Move(NextWord),
        ("b", false, ..) => Move(PreviousWord),
        ("e", false, ..) => Move(WordEnd),
        ("0" | "home", false, ..) => Move(LineStart),
        ("$" | "end", ..) => Move(LineEnd),
        ("g", false, ..) => Move(Top),
        ("g", true, ..) => Move(Bottom),
        ("pageup", false, ..) => Move(PageUp),
        ("pagedown", false, ..) => Move(PageDown),
        ("v", false, ..) => Select(Shape::Characters),
        ("v", true, ..) => Select(Shape::Lines),
        ("o", false, ..) => SelectOutput,
        ("y" | "enter", false, ..) => Copy,
        ("escape", false, ..) => Exit,
        ("/", ..) => Search,
        ("n", false, ..) => NextMatch,
        ("n", true, ..) => PreviousMatch,
        _ => return None,
    };
    Some(command)
}

/// The size of what the cursor moves through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    /// The number of lines, the scrollback and the screen together.
    pub line_count: usize,
    pub cols: u16,
    /// How many lines a page key moves by: the rows of the view.
    pub page: usize,
}

/// The state of copy mode: where the cursor is, and where the selection
/// started and in what shape, while selecting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyMode {
    cursor: Position,
    /// The column moves up and down go back to, where the last move along
    /// a line left the cursor. A wide character may have moved the cursor
    /// left of it since.
    wanted_col: Option<u16>,
    selecting: Option<(Position, Shape)>,
}

impl CopyMode {
    /// Copy mode with the cursor at `cursor` and nothing selected.
    pub fn new(cursor: Position) -> Self {
        Self {
            cursor,
            wanted_col: None,
            selecting: None,
        }
    }

    pub fn cursor(&self) -> Position {
        self.cursor
    }

    /// Where the selection started, where the cursor is, and the shape,
    /// while selecting.
    pub fn selection(&self) -> Option<(Position, Position, Shape)> {
        self.selecting
            .map(|(anchor, shape)| (anchor, self.cursor, shape))
    }

    /// Starts selecting in `shape` at the cursor, changes the shape of the
    /// selection to `shape`, or stops selecting if `shape` is the shape
    /// already.
    pub fn select(&mut self, shape: Shape) {
        self.selecting = match self.selecting {
            Some((_, current)) if current == shape => None,
            Some((anchor, _)) => Some((anchor, shape)),
            None => Some((self.cursor, shape)),
        };
    }

    /// Selects `lines`, which are not empty, as whole lines, with the
    /// cursor on the last of them.
    pub fn select_lines(&mut self, lines: std::ops::Range<usize>) {
        let line = |line| Position { line, col: 0 };
        self.selecting = Some((line(lines.start), Shape::Lines));
        self.jump_to(line(lines.end.saturating_sub(1).max(lines.start)));
    }

    pub fn stop_selecting(&mut self) {
        self.selecting = None;
    }

    /// Puts the cursor at `to`.
    pub fn jump_to(&mut self, to: Position) {
        self.cursor = to;
        self.wanted_col = None;
    }

    /// Follows the lines after `evicted` oldest scrollback rows were
    /// dropped. A cursor on a dropped line goes to the first line, and a
    /// selection that started on one is given up.
    pub fn shift_up(&mut self, evicted: usize) {
        self.cursor.line = self.cursor.line.checked_sub(evicted).unwrap_or_else(|| {
            self.cursor.col = 0;
            0
        });
        self.selecting = self.selecting.and_then(|(anchor, shape)| {
            let line = anchor.line.checked_sub(evicted)?;
            Some((Position { line, ..anchor }, shape))
        });
    }

    /// Moves the cursor by `motion` within `grid`. `row` gives the row of
    /// a line.
    pub fn move_by(&mut self, motion: Motion, grid: &Grid, row: impl Fn(usize) -> Option<Row>) {
        let last_line = grid.line_count.saturating_sub(1);
        let last_col = grid.cols.saturating_sub(1);
        let line = self.cursor.line;
        let vertical = matches!(
            motion,
            Motion::Up | Motion::Down | Motion::PageUp | Motion::PageDown
        );
        let col = match self.wanted_col {
            Some(wanted) if vertical => wanted,
            _ => self.cursor.col,
        };
        self.wanted_col = vertical.then_some(col);
        let lines = Lines {
            row: &row,
            last_line,
        };
        let to = match motion {
            Motion::Left => lines.char_before(line, col),
            Motion::Right => lines.char_after(line, col, last_col),
            Motion::Up => lines.at(line.saturating_sub(1), col),
            Motion::Down => lines.at((line + 1).min(last_line), col),
            Motion::NextWord => lines.next_word(self.cursor),
            Motion::PreviousWord => lines.previous_word(self.cursor),
            Motion::WordEnd => lines.word_end(self.cursor),
            Motion::LineStart => Position { line, col: 0 },
            Motion::LineEnd => lines.line_end(line),
            Motion::Top => Position { line: 0, col: 0 },
            Motion::Bottom => Position {
                line: last_line,
                col: 0,
            },
            Motion::PageUp => lines.at(line.saturating_sub(grid.page.max(1)), col),
            Motion::PageDown => lines.at((line + grid.page.max(1)).min(last_line), col),
        };
        self.cursor = Position {
            col: to.col.min(last_col),
            ..to
        };
    }
}

/// The kind of a character, which tells where a word ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Blank,
    Separator,
    Word,
}

/// Characters that end a word, besides blanks. The rest of a path or a
/// URL stays one word. A double click selects words by the same rule.
pub const SEPARATORS: &[char] = &[
    '"', '\'', '`', '|', '│', '(', ')', '[', ']', '{', '}', '<', '>', ',', ';',
];

fn class(ch: char) -> Class {
    if ch.is_whitespace() {
        Class::Blank
    } else if SEPARATORS.contains(&ch) {
        Class::Separator
    } else {
        Class::Word
    }
}

/// The lines the cursor moves through.
struct Lines<'a, F: Fn(usize) -> Option<Row>> {
    row: &'a F,
    last_line: usize,
}

impl<F: Fn(usize) -> Option<Row>> Lines<'_, F> {
    /// `col` of `line`, moved onto the start of the character it is in.
    fn at(&self, line: usize, col: u16) -> Position {
        let col = match (self.row)(line) {
            Some(row) => start_of_char(&row, col),
            None => col,
        };
        Position { line, col }
    }

    fn char_before(&self, line: usize, col: u16) -> Position {
        self.at(line, col.saturating_sub(1))
    }

    fn char_after(&self, line: usize, col: u16, last_col: u16) -> Position {
        let width = (self.row)(line)
            .and_then(|row| row.cells.get(usize::from(col)).map(|cell| cell.width))
            .map_or(1, |width| if width == CellWidth::Wide { 2 } else { 1 });
        let next = col.saturating_add(width);
        if next > last_col {
            Position { line, col }
        } else {
            self.at(line, next)
        }
    }

    fn line_end(&self, line: usize) -> Position {
        let col = (self.row)(line)
            .and_then(|row| {
                row.cells
                    .iter()
                    .rposition(|cell| cell.ch != ' ' || !cell.zero_width.is_empty())
                    .map(|col| start_of_char(&row, col as u16))
            })
            .unwrap_or(0);
        Position { line, col }
    }

    /// The characters from `from` on, forward or backward, each with its
    /// class. Where a line ends, a blank stands for the end, so a word
    /// never goes on into the next line; a row that wraps goes on into
    /// the next without one.
    fn walk(&self, from: Position, forward: bool) -> Walk<'_, F> {
        Walk {
            lines: self,
            row: (self.row)(from.line),
            at: from,
            forward,
            pending_end: false,
            done: false,
        }
    }

    fn next_word(&self, from: Position) -> Position {
        let mut walk = self.walk(from, true);
        let Some((_, start)) = walk.next() else {
            return from;
        };
        let mut last = from;
        let mut left_word = start == Class::Blank;
        for (at, class) in walk {
            match (left_word, class) {
                (_, Class::Blank) => left_word = true,
                (true, _) => return at.unwrap_or(from),
                (false, class) if class != start => return at.unwrap_or(from),
                _ => {}
            }
            if let Some(at) = at {
                last = at;
            }
        }
        last
    }

    fn previous_word(&self, from: Position) -> Position {
        let mut walk = self.walk(from, false);
        walk.next();
        // Back over blanks to the end of a word, then to its start.
        let mut word = None;
        for (at, class) in walk {
            match (word, class) {
                (None, Class::Blank) => {}
                (None, class) => word = Some((at.unwrap_or(from), class)),
                (Some((start, current)), class) if class == current => {
                    word = Some((at.unwrap_or(start), current));
                }
                (Some((start, _)), _) => return start,
            }
        }
        word.map_or(Position { line: 0, col: 0 }, |(start, _)| start)
    }

    fn word_end(&self, from: Position) -> Position {
        let mut walk = self.walk(from, true);
        walk.next();
        let mut word = None;
        for (at, class) in walk {
            match (word, class) {
                (None, Class::Blank) => {}
                (None, class) => word = Some((at.unwrap_or(from), class)),
                (Some((end, current)), class) if class == current => {
                    word = Some((at.unwrap_or(end), current));
                }
                (Some((end, _)), _) => return end,
            }
        }
        word.map_or(from, |(end, _)| end)
    }
}

/// The characters from a position on; see [`Lines::walk`]. Each item is
/// the position of a character and its class, or `None` and a blank for
/// the end of a line.
struct Walk<'a, F: Fn(usize) -> Option<Row>> {
    lines: &'a Lines<'a, F>,
    row: Option<Row>,
    at: Position,
    forward: bool,
    /// The end of a line comes next, before the character at `at`.
    pending_end: bool,
    done: bool,
}

impl<F: Fn(usize) -> Option<Row>> Walk<'_, F> {
    fn class_here(&self) -> Class {
        let Some(row) = &self.row else {
            return Class::Blank;
        };
        let col = usize::from(start_of_char(row, self.at.col));
        row.cells
            .get(col)
            .map_or(Class::Blank, |cell| class(cell.ch))
    }

    /// Steps to the next character. Returns `false` at the end of the
    /// lines.
    fn step(&mut self) -> bool {
        let Some(row) = &self.row else {
            return false;
        };
        let len = row.cells.len();
        if self.forward {
            let width = match row.cells.get(usize::from(self.at.col)).map(|c| c.width) {
                Some(CellWidth::Wide) => 2,
                _ => 1,
            };
            let next = usize::from(self.at.col) + width;
            let text_len = match row.end {
                RowEnd::WrappedBeforeWide => len.saturating_sub(1),
                _ => len,
            };
            if next < text_len {
                self.at.col = next as u16;
                return true;
            }
            if self.at.line >= self.lines.last_line {
                return false;
            }
            let wraps = row.end.wraps();
            self.at = Position {
                line: self.at.line + 1,
                col: 0,
            };
            self.row = (self.lines.row)(self.at.line);
            self.pending_end = !wraps;
            true
        } else {
            if self.at.col > 0 {
                self.at.col = start_of_char(row, self.at.col - 1);
                return true;
            }
            if self.at.line == 0 {
                return false;
            }
            self.at.line -= 1;
            self.row = (self.lines.row)(self.at.line);
            let Some(row) = &self.row else {
                return false;
            };
            let text_len = match row.end {
                RowEnd::WrappedBeforeWide => row.cells.len().saturating_sub(1),
                _ => row.cells.len(),
            };
            self.at.col = start_of_char(row, text_len.saturating_sub(1) as u16);
            self.pending_end = !row.end.wraps();
            true
        }
    }
}

impl<F: Fn(usize) -> Option<Row>> Iterator for Walk<'_, F> {
    type Item = (Option<Position>, Class);

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        if self.pending_end {
            self.pending_end = false;
            return Some((None, Class::Blank));
        }
        let item = (Some(self.at), self.class_here());
        if !self.step() {
            self.done = true;
        }
        Some(item)
    }
}

/// `col` moved left onto the start of the wide character whose second
/// half it is.
fn start_of_char(row: &Row, col: u16) -> u16 {
    let spacer = row
        .cells
        .get(usize::from(col))
        .is_some_and(|cell| cell.width == CellWidth::WideSpacer);
    if spacer { col.saturating_sub(1) } else { col }
}
