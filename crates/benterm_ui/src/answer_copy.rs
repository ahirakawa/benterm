//! Copying part of an agent's answer as the agent wrote it.
//!
//! Claude Code and Codex wrap their answers to the width of the pane
//! and indent the lines, and the terminal cannot tell those line breaks
//! from the ones the answer has. So a copy of a selection is looked up
//! in the answers of the conversation's transcript, with blanks and
//! Markdown's marks left out on both sides, and the part of the answer
//! it matches is copied instead.

use std::ops::Range;
use std::path::{Path, PathBuf};

use benterm_report::{Kind, load_transcript_tail};
use benterm_session::{Agent, Conversation};

/// The most of a transcript a copy reads: its end, which holds the
/// recent answers. Answers older than that are copied as shown.
const MAX_READ_BYTES: u64 = 4 * 1024 * 1024;

/// What the match leaves out besides blanks: Markdown's marks, and what
/// the agents show in their place or before an answer. Left out of the
/// answer as well as of the selection, a mark only makes a match less
/// sure. Within the part matched the answer has the marks the screen
/// shows; those the selection shows at its ends are looked for in the
/// answer afterwards.
const MARKS: [char; 13] = [
    '*', '`', '#', '-', '~', '>', '•', '◦', '▪', '⏺', '●', '▎', '│',
];

/// The marks the screen does not show, with which the agents mark bold
/// and code.
const UNSHOWN_MARKS: [char; 2] = ['*', '`'];

/// What the screen shows in front of a list item for its marker.
const BULLETS: [char; 6] = ['-', '*', '+', '•', '◦', '▪'];

/// What only the screen has: the agents' marks in front of an answer,
/// a list item or a quote.
const SCREEN_MARKS: [char; 7] = ['•', '◦', '▪', '⏺', '●', '▎', '│'];

/// Where the agents keep their transcripts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TranscriptRoots {
    /// The folder of Claude Code's settings, whose `projects` holds a
    /// folder per working folder with a transcript per conversation.
    pub claude: Option<PathBuf>,
    /// The folder of Codex, whose `sessions/YYYY/MM/DD` hold the rollout
    /// files.
    pub codex: Option<PathBuf>,
}

impl TranscriptRoots {
    /// The folders the agents use when started from this app's
    /// environment: `CLAUDE_CONFIG_DIR` and `CODEX_HOME`, or their
    /// folders in the home folder.
    pub fn from_env() -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let folder = |variable: &str, in_home: &str| {
            std::env::var_os(variable)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .or_else(|| home.as_ref().map(|home| home.join(in_home)))
        };
        Self {
            claude: folder("CLAUDE_CONFIG_DIR", ".claude"),
            codex: folder("CODEX_HOME", ".codex"),
        }
    }

    /// The transcript of `conversation`, if it is where its agent keeps
    /// it.
    pub(crate) fn transcript_of(&self, conversation: &Conversation) -> Option<PathBuf> {
        match conversation.agent {
            Agent::Claude => claude_transcript(self.claude.as_deref()?, conversation.id()),
            Agent::Codex => codex_transcript(self.codex.as_deref()?, conversation.id()),
            // Its answers are copied as the screen shows them.
            Agent::Antigravity => None,
        }
    }
}

/// The part of a recent answer in the transcript at `path` that
/// `selected` shows; see [`original_text`].
pub(crate) fn copied_from(path: &Path, selected: &str) -> Option<String> {
    let entries = load_transcript_tail(path, MAX_READ_BYTES).ok()?;
    let answers: Vec<&str> = entries
        .iter()
        .filter(|entry| entry.kind == Kind::Assistant && !entry.text.is_empty())
        .map(|entry| entry.text.as_str())
        .collect();
    original_text(selected, &answers)
}

fn is_matched(c: char) -> bool {
    !c.is_whitespace() && !MARKS.contains(&c)
}

/// An answer with only the characters that are matched, and where each
/// of them is in the answer.
struct Folded {
    text: String,
    /// For each character of `text`, where it starts in `text`.
    starts: Vec<usize>,
    /// For each character of `text`, where it is in the answer.
    places: Vec<Range<usize>>,
}

fn fold(answer: &str) -> Folded {
    let mut folded = Folded {
        text: String::new(),
        starts: Vec::new(),
        places: Vec::new(),
    };
    for (at, c) in answer.char_indices().filter(|(_, c)| is_matched(*c)) {
        folded.starts.push(folded.text.len());
        folded.places.push(at..at + c.len_utf8());
        folded.text.push(c);
    }
    folded
}

/// The part of one of `answers` that `selected`, text copied from the
/// screen, shows: `None` when no answer has it, when two places have
/// it, or when it is in a code block or a table, which the screen shows
/// too differently from the answer.
pub fn original_text(selected: &str, answers: &[&str]) -> Option<String> {
    let wanted: String = selected.chars().filter(|c| is_matched(*c)).collect();
    let length = wanted.chars().count();
    if length == 0 {
        return None;
    }
    let mut found = None;
    for answer in answers {
        let folded = fold(answer);
        let mut from = 0;
        while let Some(at) = folded.text[from..].find(&wanted).map(|at| from + at) {
            if found.is_some() {
                return None;
            }
            let first = folded.starts.binary_search(&at).ok()?;
            let last = first + length - 1;
            found = Some((*answer, folded.places[first].start..folded.places[last].end));
            // Overlapping places count too.
            from = at + folded.text[at..].chars().next().map_or(1, char::len_utf8);
        }
    }
    let (answer, range) = found?;
    let start = start_of_copy(answer, range.start, selected)?;
    let end = end_of_copy(answer, range.end, selected)?;
    if unshown_blocks(answer)
        .iter()
        .any(|block| block.start < end && start < block.end)
    {
        return None;
    }
    let range = with_emphasis_marks(answer, start..end);
    Some(with_code_marks(answer, range))
}

/// What the selection shows between its edge and its first or last
/// matched letter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Mark(char),
    /// One blank or more.
    Blank,
}

/// What `chars`, from the edge of the selection inward, show before a
/// matched letter, in that order; a blank at the edge says nothing.
fn shown_from_edge(chars: impl Iterator<Item = char>) -> Vec<Shown> {
    let mut shown = Vec::new();
    for c in chars.take_while(|c| !is_matched(*c)) {
        if !c.is_whitespace() {
            shown.push(Shown::Mark(c));
        } else if shown.last().is_some_and(|last| *last != Shown::Blank) {
            shown.push(Shown::Blank);
        }
    }
    shown
}

fn marks_of(shown: &[Shown]) -> impl Iterator<Item = char> + '_ {
    shown.iter().filter_map(|shown| match shown {
        Shown::Mark(c) => Some(*c),
        Shown::Blank => None,
    })
}

/// Where the answer, read in `chars` from `place` outward, has what
/// `shown` is, past the marks the screen does not show: the place of the last
/// mark, `None` when the answer does not have it there.
fn find_shown(
    chars: impl Iterator<Item = (usize, char)>,
    shown: &[Shown],
    place: usize,
    mark_place: impl Fn(usize, char) -> usize,
) -> Option<usize> {
    let mut chars = chars.peekable();
    let mut at = place;
    // From the matched letters out to the edge of the selection.
    for wanted in shown.iter().rev() {
        while chars
            .peek()
            .is_some_and(|(_, c)| UNSHOWN_MARKS.contains(c) && *wanted != Shown::Mark(*c))
        {
            chars.next();
        }
        match wanted {
            Shown::Mark(mark) => {
                let (place, _) = chars.next_if(|(_, c)| c == mark)?;
                at = mark_place(place, *mark);
            }
            Shown::Blank => {
                chars.next_if(|(_, c)| c.is_whitespace())?;
                while chars.next_if(|(_, c)| c.is_whitespace()).is_some() {}
            }
        }
    }
    Some(at)
}

/// Where the copy starts so that it has the marks the selection shows
/// before its first matched letter at `start`. A bullet the screen shows
/// for a list item becomes the item's marker, and a mark only the screen
/// has is left out. `None` when the selection shows a mark the answer
/// does not have there, and the copy cannot be told.
fn start_of_copy(answer: &str, start: usize, selected: &str) -> Option<usize> {
    let shown = shown_from_edge(selected.chars());
    let before = answer[..start].char_indices().rev();
    if let Some(at) = find_shown(before, &shown, start, |place, _| place) {
        return Some(at);
    }
    let lead: Vec<char> = marks_of(&shown).collect();
    let line_start = answer[..start].rfind('\n').map_or(0, |at| at + 1);
    let before = answer[line_start..start].trim_end_matches(UNSHOWN_MARKS);
    let indent = before.len() - before.trim_start().len();
    let is_marker = matches!(before.trim(), "-" | "*" | "+") && before.ends_with(' ');
    match lead.as_slice() {
        [bullet] if is_marker && BULLETS.contains(bullet) => Some(line_start + indent),
        _ if lead.iter().all(|c| SCREEN_MARKS.contains(c)) => Some(start),
        _ => None,
    }
}

/// Where the copy ends so that it has the marks the selection shows
/// after its last matched letter at `end`; see [`start_of_copy`].
fn end_of_copy(answer: &str, end: usize, selected: &str) -> Option<usize> {
    let shown = shown_from_edge(selected.chars().rev());
    let after = answer[end..]
        .char_indices()
        .map(|(place, c)| (end + place, c));
    find_shown(after, &shown, end, |place, mark| place + mark.len_utf8()).or_else(|| {
        marks_of(&shown)
            .all(|c| SCREEN_MARKS.contains(&c))
            .then_some(end)
    })
}

/// Takes in the marks of bold, italic or struck text right before and
/// after `range` when they close what the part opens or open what it
/// closes.
fn with_emphasis_marks(answer: &str, range: Range<usize>) -> Range<usize> {
    let run = |run: &str| {
        let emphasis = run.chars().all(|c| c == '*') || run == "~~";
        if emphasis { run.len() } else { 0 }
    };
    let marks = ['*', '~'];
    let before = &answer[..range.start];
    let before = run(&before[before.trim_end_matches(marks).len()..]);
    let after = &answer[range.end..];
    let after = run(&after[..after.len() - after.trim_start_matches(marks).len()]);
    let balanced = |part: &str| {
        part.matches('*').count().is_multiple_of(2) && part.matches("~~").count().is_multiple_of(2)
    };
    [(before, after), (before, 0), (0, after)]
        .into_iter()
        .map(|(before, after)| range.start - before..range.end + after)
        .find(|wider| balanced(&answer[wider.clone()]))
        .unwrap_or(range)
}

/// The part of the answer in `range`, with a span of inline code it
/// starts or ends in closed. A part within one span is its code alone,
/// to be pasted as it is.
fn with_code_marks(answer: &str, range: Range<usize>) -> String {
    let in_code = |at: usize| answer[..at].matches('`').count() % 2 == 1;
    let (opens, closes) = (in_code(range.start), in_code(range.end));
    let part = &answer[range];
    if opens && closes && !part.contains('`') {
        return part.to_owned();
    }
    let mut text = String::with_capacity(part.len() + 2);
    if opens {
        text.push('`');
    }
    text.push_str(part);
    if closes {
        text.push('`');
    }
    text
}

/// The code blocks and the rows of tables in `answer`.
fn unshown_blocks(answer: &str) -> Vec<Range<usize>> {
    let mut blocks = Vec::new();
    let mut fence: Option<(usize, &str)> = None;
    let mut at = 0;
    for line in answer.split_inclusive('\n') {
        let text = line.trim_start();
        let end = at + line.len();
        match fence {
            Some((start, mark)) => {
                if text.starts_with(mark) {
                    blocks.push(start..end);
                    fence = None;
                }
            }
            None => {
                if let Some(mark) = ["```", "~~~"]
                    .into_iter()
                    .find(|mark| text.starts_with(mark))
                {
                    fence = Some((at, mark));
                } else if text.starts_with('|') {
                    blocks.push(at..end);
                }
            }
        }
        at = end;
    }
    if let Some((start, _)) = fence {
        blocks.push(start..answer.len());
    }
    blocks
}

/// The transcript of the conversation `id` of Claude Code, in the
/// folder of whichever project it was started in.
pub fn claude_transcript(root: &Path, id: &str) -> Option<PathBuf> {
    let name = format!("{id}.jsonl");
    std::fs::read_dir(root.join("projects"))
        .ok()?
        .flatten()
        .map(|project| project.path().join(&name))
        .find(|path| path.is_file())
}

/// The rollout file of the conversation `id` of Codex, looked for from
/// the newest day on.
pub fn codex_transcript(root: &Path, id: &str) -> Option<PathBuf> {
    let suffix = format!("-{id}.jsonl");
    for year in folders_newest_first(&root.join("sessions")) {
        for month in folders_newest_first(&year) {
            for day in folders_newest_first(&month) {
                let found = std::fs::read_dir(&day).ok().and_then(|files| {
                    files.flatten().map(|file| file.path()).find(|path| {
                        path.file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| {
                                name.starts_with("rollout-") && name.ends_with(&suffix)
                            })
                            && path.is_file()
                    })
                });
                if found.is_some() {
                    return found;
                }
            }
        }
    }
    None
}

fn folders_newest_first(folder: &Path) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = std::fs::read_dir(folder)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect()
        })
        .unwrap_or_default();
    folders.sort_unstable_by(|a, b| b.cmp(a));
    folders
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copied(selected: &str, answers: &[&str]) -> Option<String> {
        original_text(selected, answers)
    }

    #[test]
    fn a_wrapped_japanese_paragraph_is_copied_on_one_line() {
        let answer = "結果を報告します。\n\n変更はターミナルの選択範囲を会話の記録と照らし合わせて、元の文をコピーするものです。テストはすべて通りました。\n\n次は PR を作ります。";
        // As Claude Code shows it, wrapped at the pane's width.
        let selected = "変更はターミナルの選択範囲を会話の記録と照らし合わせて、元\n  の文をコピーするものです。テストはすべて通りました。";
        assert_eq!(
            copied(selected, &[answer]).as_deref(),
            Some(
                "変更はターミナルの選択範囲を会話の記録と照らし合わせて、元の文をコピーするものです。テストはすべて通りました。"
            )
        );
    }

    #[test]
    fn a_wrapped_english_paragraph_is_copied_on_one_line_from_the_middle() {
        let answer = "The copy now looks the selection up in the transcript and copies the original text, so a paragraph pasted elsewhere stays one line.";
        let selected = "up in the transcript and copies\n  the original text, so a paragraph";
        assert_eq!(
            copied(selected, &[answer]).as_deref(),
            Some("up in the transcript and copies the original text, so a paragraph")
        );
    }

    #[test]
    fn the_break_between_paragraphs_stays() {
        let answer = "First paragraph that is long\nenough.\n\nSecond paragraph.";
        let selected = "⏺ First paragraph that is long enough.\n\n  Second paragraph.";
        assert_eq!(
            copied(selected, &[answer]).as_deref(),
            Some("First paragraph that is long\nenough.\n\nSecond paragraph.")
        );
    }

    #[test]
    fn items_of_a_list_keep_their_breaks_from_the_middle_of_one() {
        let answer = "Changes:\n\n- The copy looks the selection up in the transcript of the agent.\n- A shell pane copies as before.";
        // Codex shows the items with bullets, wrapped and indented.
        let selected = "selection up in the transcript of\n    the agent.\n  • A shell pane copies";
        assert_eq!(
            copied(selected, &[answer]).as_deref(),
            Some("selection up in the transcript of the agent.\n- A shell pane copies")
        );
    }

    #[test]
    fn a_selection_from_a_bullet_keeps_the_bullet() {
        let answer = "- one item\n- two item";
        let selected = "  - one item\n  - two item";
        assert_eq!(
            copied(selected, &[answer]).as_deref(),
            Some("- one item\n- two item")
        );
    }

    #[test]
    fn bold_and_inline_code_do_not_stop_the_match() {
        let answer =
            "Run **all the checks** with `cargo test --workspace` before\nthe pull request.";
        // The screen shows bold and code by their color, without marks.
        let selected = "Run all the checks with cargo test\n  --workspace before the pull request.";
        assert_eq!(copied(selected, &[answer]).as_deref(), Some(answer));
        // Marks right at an end of the selection go with it when they
        // close what the selection opened.
        let selected = "checks with cargo test --workspace";
        assert_eq!(
            copied(selected, &[answer]).as_deref(),
            Some("checks** with `cargo test --workspace`")
        );
    }

    const MARKED: &str = "Settings live in `~/.codex/config.toml`. See issue #357 and run `cargo test --no-fail-fast`. Price is -5 degrees.";

    #[test]
    fn marks_the_selection_shows_at_its_ends_are_copied() {
        for selected in [
            "~/.codex/config.toml",
            "#357",
            "--no-fail-fast",
            "-5 degrees",
            "See issue #",
        ] {
            assert_eq!(
                copied(selected, &[MARKED]).as_deref(),
                Some(selected),
                "{selected:?}"
            );
        }
    }

    #[test]
    fn a_mark_the_selection_does_not_show_is_not_added() {
        let answer = "Open ~/notes now, or -x.";
        assert_eq!(
            copied("/notes now", &[answer]).as_deref(),
            Some("/notes now")
        );
        assert_eq!(copied("x.", &[answer]).as_deref(), Some("x."));
    }

    #[test]
    fn a_mark_shown_where_the_answer_has_none_copies_the_screen() {
        let answer = "Use the value 5 here, and see 7 there.";
        assert_eq!(copied("-5 here", &[answer]), None);
        assert_eq!(copied("see 7 #", &[answer]), None);
    }

    #[test]
    fn a_selection_inside_inline_code_is_copied_as_code_or_bare() {
        // Within one span of code, the code's text alone, to paste as it is.
        assert_eq!(
            copied("cargo test --no-fail-fast", &[MARKED]).as_deref(),
            Some("cargo test --no-fail-fast")
        );
        assert_eq!(copied("test --no", &[MARKED]).as_deref(), Some("test --no"));
        // From inside a span of code to after it, and from before one to
        // inside it, the span is closed.
        assert_eq!(
            copied("test --no-fail-fast. Price", &[MARKED]).as_deref(),
            Some("`test --no-fail-fast`. Price")
        );
        assert_eq!(
            copied("and run cargo test", &[MARKED]).as_deref(),
            Some("and run `cargo test`")
        );
    }

    #[test]
    fn a_selection_of_a_whole_bold_span_keeps_its_marks() {
        let answer = "Before **the bold part** after.";
        assert_eq!(
            copied("the bold part", &[answer]).as_deref(),
            Some("**the bold part**")
        );
        assert_eq!(
            copied("Before the bold", &[answer]).as_deref(),
            Some("Before **the bold")
        );
    }

    #[test]
    fn text_in_no_answer_is_not_found() {
        let answer = "An answer about something else.";
        assert_eq!(copied("$ cargo build\n   Compiling", &[answer]), None);
        assert_eq!(copied("  \n ", &[answer]), None);
    }

    #[test]
    fn text_found_in_two_places_is_not_copied_from_either() {
        let first = "Tests pass.\n\nDone with the change.";
        let second = "Done with the change.";
        assert_eq!(copied("Done with the\n  change.", &[first, second]), None);
        assert_eq!(
            copied("Done with the change.", &[first]).as_deref(),
            Some("Done with the change.")
        );
    }

    #[test]
    fn a_selection_in_a_code_block_or_a_table_is_not_copied_from_the_answer() {
        let answer = "Run this:\n\n```sh\ncargo test --workspace --no-fail-fast\n```\n\n| key | value |\n|---|---|\n| one | two |";
        assert_eq!(
            copied("cargo test --workspace --no-fail-fast", &[answer]),
            None
        );
        assert_eq!(copied("one", &[answer]), None);
        assert_eq!(copied("Run this:", &[answer]).as_deref(), Some("Run this:"));
    }

    #[test]
    fn the_transcript_of_claude_code_is_found_under_any_project() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("projects").join("-some-project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(root.path().join("projects").join("-other")).unwrap();
        let path = project.join("0b1c-22.jsonl");
        std::fs::write(&path, "").unwrap();
        assert_eq!(claude_transcript(root.path(), "0b1c-22"), Some(path));
        assert_eq!(claude_transcript(root.path(), "0b1c"), None);
    }

    #[test]
    fn the_rollout_of_codex_is_found_by_its_conversation_id() {
        let root = tempfile::tempdir().unwrap();
        let day = root.path().join("sessions/2026/12/09");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::create_dir_all(root.path().join("sessions/2026/12/10")).unwrap();
        let path = day.join("rollout-2026-12-09T10-00-00-0b1c-22.jsonl");
        std::fs::write(&path, "").unwrap();
        std::fs::write(day.join("rollout-2026-12-09T09-00-00-ff-0b1c-2.jsonl"), "").unwrap();
        assert_eq!(codex_transcript(root.path(), "0b1c-22"), Some(path));
        assert_eq!(codex_transcript(root.path(), "0b1c-3"), None);
    }
}
