//! The past conversations of the agents, as their transcripts have them:
//! which folder each was in, when it was last written to, its title and
//! its first prompt, to be listed, searched and taken up again.
//!
//! Claude Code keeps a transcript per conversation in
//! `projects/<folder>/<id>.jsonl` of its settings folder, and Codex in
//! `sessions/YYYY/MM/DD/rollout-<time>-<id>.jsonl` of its own, with the
//! names it gives the conversations in `session_index.jsonl`. Antigravity
//! keeps its conversations in SQLite databases, which are not read here.
//!
//! The transcripts are the user's, with what other people wrote in them,
//! so they are only read: nothing here writes, moves or copies them.
//! Of each the first [`Limits::head_bytes`] and the last
//! [`Limits::tail_bytes`] are read, and only of the newest
//! [`Limits::max_files`]. What is shown of them has no control
//! characters and is cut to [`MAX_SHOWN`] characters.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use serde_json::Value;

use crate::format::{Agent, Conversation};

/// Where the agents keep their transcripts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Roots {
    /// The settings folder of Claude Code, which has `projects`.
    pub claude: Option<PathBuf>,
    /// The folder of Codex, which has `sessions`.
    pub codex: Option<PathBuf>,
}

/// How much is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The most transcripts read, the newest. The others are counted.
    pub max_files: usize,
    /// How much of the start of a transcript is read, where the folder
    /// and the first prompt are.
    pub head_bytes: u64,
    /// How much of its end is read, where the last title and the last
    /// answers are.
    pub tail_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_files: 500,
            head_bytes: 128 * 1024,
            tail_bytes: 64 * 1024,
        }
    }
}

/// The most characters shown of a title or a prompt.
pub const MAX_SHOWN: usize = 200;

/// The most entries of the folders looked at for transcripts.
const MAX_ENTRIES: usize = 50_000;

/// The most of a conversation's text kept to be searched.
const MAX_SEARCHED_BYTES: usize = 64 * 1024;

/// How much of the end of Codex's index of names is read.
const CODEX_INDEX_BYTES: u64 = 1024 * 1024;

/// How the prompts start that Claude Code writes itself.
const CLAUDE_WRAPPERS: [&str; 7] = [
    "<command-",
    "<local-command",
    "Base directory for this skill",
    "<task-notification",
    "[Request interrupted",
    "<system-reminder",
    "Caveat: The messages below",
];

/// How the messages of the user start that Codex writes itself.
const CODEX_WRAPPERS: [&str; 7] = [
    "<environment_context",
    "<user_instructions",
    "<user_shell_command",
    "<hook_prompt",
    "<turn_aborted",
    "<subagent",
    "# AGENTS.md instructions",
];

/// A conversation found in a transcript.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Past {
    pub conversation: Conversation,
    /// The folder the agent worked in, as the transcript says.
    pub folder: Option<PathBuf>,
    /// When the transcript was last written to, in milliseconds since
    /// 1970.
    pub last_ms: u64,
    /// The name the agent gave the conversation, without control
    /// characters.
    pub title: Option<String>,
    /// The first prompt the user typed, on one line, without control
    /// characters, cut to [`MAX_SHOWN`] characters.
    pub first_prompt: Option<String>,
    /// What is searched, in lower case.
    searched: String,
}

impl Past {
    /// Whether each word of `query` is in the title, the folder, or the
    /// prompts and answers that were read, whatever their case.
    pub fn matches(&self, query: &str) -> bool {
        query
            .split_whitespace()
            .all(|word| self.searched.contains(&word.to_lowercase()))
    }

    /// Whether the conversation was in `checkout` or a folder in it.
    pub fn is_in(&self, checkout: &Path) -> bool {
        self.folder
            .as_deref()
            .is_some_and(|folder| folder.starts_with(checkout))
    }
}

/// What [`find`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// The newest first.
    pub conversations: Vec<Past>,
    /// How many transcripts were not read, being older than those.
    pub left_out: usize,
}

/// A transcript to read.
pub(crate) struct Candidate {
    pub(crate) path: PathBuf,
    pub(crate) conversation: Conversation,
    pub(crate) modified_ms: u64,
}

/// The transcripts under `roots`, the newest first.
pub(crate) fn candidates(roots: &Roots) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    let mut entries = 0;
    if let Some(root) = &roots.claude {
        claude_candidates(root, &mut candidates, &mut entries);
    }
    if let Some(root) = &roots.codex {
        codex_candidates(root, &mut candidates, &mut entries);
    }
    candidates.sort_by(|a, b| {
        b.modified_ms
            .cmp(&a.modified_ms)
            .then_with(|| a.path.cmp(&b.path))
    });
    candidates
}

/// The conversations of the transcripts under `roots`, the newest first.
/// `None` once `stop` is set.
pub fn find(roots: &Roots, limits: Limits, stop: &AtomicBool) -> Option<Found> {
    let stopped = || stop.load(Ordering::Relaxed);
    let mut candidates = candidates(roots);
    if stopped() {
        return None;
    }
    let left_out = candidates.len().saturating_sub(limits.max_files);
    candidates.truncate(limits.max_files);
    let names = match &roots.codex {
        Some(root)
            if candidates
                .iter()
                .any(|c| c.conversation.agent == Agent::Codex) =>
        {
            codex_names(&root.join("session_index.jsonl"))
        }
        _ => HashMap::new(),
    };
    let mut conversations = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        if stopped() {
            return None;
        }
        let mut reading = Reading::default();
        let agent = candidate.conversation.agent;
        let read = read_lines(&candidate.path, limits, |part, line| {
            reading.part = part;
            match agent {
                Agent::Codex => reading.codex_line(line),
                _ => reading.claude_line(line),
            }
        });
        if read.is_err() {
            continue;
        }
        if agent == Agent::Codex {
            reading.title = names.get(candidate.conversation.id()).cloned();
        }
        conversations.push(reading.into_past(candidate.conversation, candidate.modified_ms));
    }
    Some(Found {
        conversations,
        left_out,
    })
}

fn millis(time: SystemTime) -> u64 {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// The entries of `folder` that are what `keep` says, as links are not
/// followed: folders, or regular files.
fn entries_of(
    folder: &Path,
    entries: &mut usize,
    keep: impl Fn(&fs::Metadata) -> bool,
) -> Vec<(PathBuf, fs::Metadata)> {
    let Ok(read) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut kept = Vec::new();
    for entry in read.flatten() {
        if *entries >= MAX_ENTRIES {
            break;
        }
        *entries += 1;
        // Of the entry itself, not of what a link leads to.
        let Ok(meta) = entry.metadata() else { continue };
        if keep(&meta) {
            kept.push((entry.path(), meta));
        }
    }
    kept
}

fn claude_candidates(root: &Path, candidates: &mut Vec<Candidate>, entries: &mut usize) {
    for (project, _) in entries_of(&root.join("projects"), entries, fs::Metadata::is_dir) {
        for (path, meta) in entries_of(&project, entries, fs::Metadata::is_file) {
            let id = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_suffix(".jsonl"));
            let Some(conversation) = id.and_then(|id| Conversation::new(Agent::Claude, id)) else {
                continue;
            };
            candidates.push(Candidate {
                modified_ms: meta.modified().map_or(0, millis),
                path,
                conversation,
            });
        }
    }
}

/// The length of the UUIDs Codex names its conversations by.
const CODEX_ID_LENGTH: usize = 36;

fn codex_candidates(root: &Path, candidates: &mut Vec<Candidate>, entries: &mut usize) {
    let is_dir = fs::Metadata::is_dir;
    for (year, _) in entries_of(&root.join("sessions"), entries, is_dir) {
        for (month, _) in entries_of(&year, entries, is_dir) {
            for (day, _) in entries_of(&month, entries, is_dir) {
                for (path, meta) in entries_of(&day, entries, fs::Metadata::is_file) {
                    let id = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .and_then(|name| name.strip_prefix("rollout-")?.strip_suffix(".jsonl"))
                        .and_then(|rest| rest.get(rest.len().checked_sub(CODEX_ID_LENGTH)?..));
                    let Some(conversation) = id.and_then(|id| Conversation::new(Agent::Codex, id))
                    else {
                        continue;
                    };
                    candidates.push(Candidate {
                        modified_ms: meta.modified().map_or(0, millis),
                        path,
                        conversation,
                    });
                }
            }
        }
    }
}

/// Opens for reading without waiting on a pipe, and gives the file only
/// if it is a regular one.
fn open_regular(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a regular file",
        ));
    }
    Ok(file)
}

/// Reads `count` bytes or up to the end from where `file` is.
fn read_part(file: &mut File, count: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(count).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The part of a transcript a line was read from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Part {
    /// The start, or the whole of a short transcript.
    #[default]
    Start,
    End,
}

/// Gives `line` each whole line of the start and of the end of the file
/// at `path`, as JSON, in their order. A line cut by the limits is left
/// out, as is a line that is not JSON.
fn read_lines(path: &Path, limits: Limits, mut line: impl FnMut(Part, &Value)) -> io::Result<()> {
    read_raw_lines(path, limits, |part, text| {
        if let Ok(value) = serde_json::from_slice::<Value>(text) {
            line(part, &value);
        }
    })?;
    Ok(())
}

/// Gives `line` the bytes of each whole line of the start and of the end
/// of the file at `path`, in their order, and says whether the whole file
/// was read. A line cut by the limits is left out.
pub(crate) fn read_raw_lines(
    path: &Path,
    limits: Limits,
    mut line: impl FnMut(Part, &[u8]),
) -> io::Result<bool> {
    let mut file = open_regular(path)?;
    let length = file.metadata()?.len();
    let whole = limits.head_bytes.saturating_add(limits.tail_bytes);
    let mut parts = Vec::new();
    if length <= whole {
        parts.push(read_part(&mut file, whole)?);
    } else {
        let mut head = read_part(&mut file, limits.head_bytes)?;
        head.truncate(
            head.iter()
                .rposition(|byte| *byte == b'\n')
                .map_or(0, |at| at + 1),
        );
        parts.push(head);
        file.seek(SeekFrom::Start(length - limits.tail_bytes))?;
        let tail = read_part(&mut file, limits.tail_bytes)?;
        let start = tail
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(tail.len(), |at| at + 1);
        parts.push(tail[start..].to_vec());
    }
    for (part, bytes) in [Part::Start, Part::End].into_iter().zip(&parts) {
        for text in bytes.split(|byte| *byte == b'\n') {
            line(part, text);
        }
    }
    Ok(length <= whole)
}

/// The last name Codex gave each conversation in its index.
fn codex_names(path: &Path) -> HashMap<String, String> {
    let mut names = HashMap::new();
    let limits = Limits {
        max_files: 0,
        head_bytes: 0,
        tail_bytes: CODEX_INDEX_BYTES,
    };
    let _ = read_lines(path, limits, |_, line| {
        let field = |key| line.get(key).and_then(Value::as_str);
        if let (Some(id), Some(name)) = (field("id"), field("thread_name")) {
            let name = clean(name, MAX_SHOWN);
            if !name.is_empty() {
                names.insert(id.to_owned(), name);
            }
        }
    });
    names
}

/// What has been read of a transcript.
#[derive(Default)]
struct Reading {
    folder: Option<String>,
    title: Option<String>,
    first_prompt: Option<String>,
    /// What is searched of the start, at most half.
    searched: String,
    /// What is searched of the end, whose newest half is kept.
    searched_end: String,
    /// The part being read.
    part: Part,
}

/// The texts of a message's content: the string, or the `text` of its
/// parts.
fn content_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

impl Reading {
    fn folder_from(&mut self, value: Option<&Value>) {
        if self.folder.is_none()
            && let Some(folder) = value.and_then(Value::as_str).filter(|f| !f.is_empty())
        {
            self.folder = Some(folder.to_owned());
        }
    }

    fn search(&mut self, text: &str) {
        let text = text.to_lowercase();
        match self.part {
            Part::Start => {
                let left = (MAX_SEARCHED_BYTES / 2).saturating_sub(self.searched.len());
                self.searched.push_str(start_of(&text, left));
                self.searched.push('\n');
            }
            // Kept whole here, and cut to its newest half at the end: the
            // end read is not longer than the limit of a part.
            Part::End => {
                self.searched_end.push_str(&text);
                self.searched_end.push('\n');
            }
        }
    }

    fn prompt(&mut self, text: &str) {
        if self.first_prompt.is_none() {
            self.first_prompt = Some(clean(text, MAX_SHOWN));
        }
        self.search(text);
    }

    fn claude_line(&mut self, line: &Value) {
        if line.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            return;
        }
        self.folder_from(line.get("cwd"));
        let kind = line.get("type").and_then(Value::as_str);
        if kind == Some("ai-title") {
            if let Some(title) = line.get("aiTitle").and_then(Value::as_str) {
                let title = clean(title, MAX_SHOWN);
                if !title.is_empty() {
                    self.title = Some(title);
                }
            }
            return;
        }
        let content = line.get("message").and_then(|m| m.get("content"));
        match kind {
            Some("user") => {
                let has_result = content.and_then(Value::as_array).is_some_and(|parts| {
                    parts
                        .iter()
                        .any(|part| part.get("type").and_then(Value::as_str) == Some("tool_result"))
                });
                if has_result || line.get("isMeta").and_then(Value::as_bool) == Some(true) {
                    return;
                }
                let text = content_text(content);
                let text = text.trim();
                if !text.is_empty() && !CLAUDE_WRAPPERS.iter().any(|w| text.starts_with(w)) {
                    self.prompt(text);
                }
            }
            Some("assistant") => self.search(content_text(content).trim()),
            _ => {}
        }
    }

    fn codex_line(&mut self, line: &Value) {
        let Some(payload) = line.get("payload") else {
            return;
        };
        match line.get("type").and_then(Value::as_str) {
            Some("session_meta" | "turn_context") => self.folder_from(payload.get("cwd")),
            Some("response_item")
                if payload.get("type").and_then(Value::as_str) == Some("message") =>
            {
                let text = content_text(payload.get("content"));
                let text = text.trim();
                match payload.get("role").and_then(Value::as_str) {
                    Some("user")
                        if !text.is_empty()
                            && !CODEX_WRAPPERS.iter().any(|w| text.starts_with(w)) =>
                    {
                        self.prompt(text);
                    }
                    Some("assistant") => self.search(text),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn into_past(self, conversation: Conversation, last_ms: u64) -> Past {
        // The title and the folder are searched whatever the texts take.
        let mut searched = String::new();
        for text in [&self.title, &self.folder].into_iter().flatten() {
            searched.push_str(&text.to_lowercase());
            searched.push('\n');
        }
        searched.push_str(&self.searched);
        searched.push_str(end_of(&self.searched_end, MAX_SEARCHED_BYTES / 2));
        Past {
            conversation,
            folder: self.folder.map(PathBuf::from),
            last_ms,
            title: self.title,
            first_prompt: self.first_prompt,
            searched,
        }
    }
}

/// The longest start of `text` of at most `bytes` bytes.
fn start_of(text: &str, bytes: usize) -> &str {
    let mut end = text.len().min(bytes);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The longest end of `text` of at most `bytes` bytes.
fn end_of(text: &str, bytes: usize) -> &str {
    let mut start = text.len().saturating_sub(bytes);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

/// Whether `c` changes how text around it is shown without being seen:
/// the marks of direction, and the spaces and joiners of no width.
fn is_format(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// `text` on one line, as it is safe to show: each run of blanks and
/// line breaks one space, without control characters and marks of
/// direction, and cut after `max_chars` characters with `…`.
pub fn clean(text: &str, max_chars: usize) -> String {
    let mut shown = String::new();
    let mut count = 0;
    let mut blank = false;
    for c in text.chars() {
        if c.is_whitespace() {
            blank = true;
            continue;
        }
        if c.is_control() || is_format(c) {
            continue;
        }
        if count == max_chars {
            shown.push('…');
            return shown;
        }
        if blank && !shown.is_empty() {
            if count + 1 == max_chars {
                shown.push('…');
                return shown;
            }
            shown.push(' ');
            count += 1;
        }
        blank = false;
        shown.push(c);
        count += 1;
    }
    shown
}

/// The date and the time of `at_ms`, milliseconds since 1970, on a clock
/// `utc_offset` seconds ahead of UTC: `2026-12-24 10:30`.
pub fn shown_time(at_ms: u64, utc_offset: i64) -> String {
    let seconds = i64::try_from(at_ms / 1000).unwrap_or(i64::MAX) + utc_offset;
    let (days, of_day) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // From the days since 1970 to the date, as Howard Hinnant shows.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let of_era = z.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        of_day / 3600,
        of_day % 3600 / 60
    )
}
