//! What an agent asks permission for, said in one short line: the name
//! of the tool and the part of its input that says what it does. The
//! hook makes the line, so that the rest of the input stays with the
//! agent.

use serde_json::Value;

/// The most characters a line of [`permission_ask`] and [`ask_line`] has.
pub const ASK_LIMIT: usize = 200;

/// What an agent asks permission for, in one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub line: String,
    /// Whether the line has all that was asked: `false` when it was cut
    /// at [`ASK_LIMIT`]. A line that is not whole is never allowed from
    /// a notification, as what was cut off is not read.
    pub whole: bool,
}

/// The fields of a tool's input that say what it does, the first one
/// there taken: a command, a file, a place on the web, what is looked for.
const SAYING_FIELDS: [&str; 7] = [
    "command",
    "file_path",
    "notebook_path",
    "path",
    "url",
    "pattern",
    "query",
];

/// `Tool: what it does` for a tool and its input, as [`ask_line`] makes
/// it: `None` without the tool, or without a field of the input that
/// says what it does. A command given as its words is joined with spaces.
pub fn permission_ask(tool: Option<&str>, input: Option<&Value>) -> Option<Ask> {
    let tool = tool?;
    let input = input?;
    let saying = SAYING_FIELDS
        .iter()
        .filter_map(|field| match input.get(field)? {
            Value::String(text) => Some(text.clone()),
            Value::Array(words) => {
                let words: Vec<&str> = words.iter().filter_map(Value::as_str).collect();
                Some(words.join(" "))
            }
            _ => None,
        })
        .find(|text| !text.trim().is_empty())?;
    ask_line(&format!("{tool}: {saying}"))
}

/// `text` on one line: without control characters, its words between
/// single spaces, and cut to [`ASK_LIMIT`] characters with `…` last when
/// it is longer, which [`Ask::whole`] then says. `None` when nothing is
/// left.
pub fn ask_line(text: &str) -> Option<Ask> {
    let words: Vec<String> = text
        .split(char::is_whitespace)
        .map(|word| word.chars().filter(|ch| !ch.is_control()).collect())
        .filter(|word: &String| !word.is_empty())
        .collect();
    let line = words.join(" ");
    if line.is_empty() {
        return None;
    }
    if line.chars().count() <= ASK_LIMIT {
        return Some(Ask { line, whole: true });
    }
    let mut cut: String = line.chars().take(ASK_LIMIT - 1).collect();
    cut.push('…');
    Some(Ask {
        line: cut,
        whole: false,
    })
}
