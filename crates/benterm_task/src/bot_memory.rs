//! The history of the bots' memory: `bot_memory_history.json` beside the
//! session file.
//!
//! It holds what each bot's `MEMORY.md` held, a version each time it was
//! found changed: when the bot starts and when a turn of it ends. The
//! file is outside the homes, where the bots write, so a bot cannot
//! change its history. A version can be put back in the memory file,
//! and that is kept as a version too. Past [`BOT_MEMORY_HISTORY_COUNT`]
//! versions or [`BOT_MEMORY_HISTORY_BYTES`] bytes of a bot, its oldest
//! go first; its newest always stays.
//!
//! The file is read and changed as the tasks file is; see [`crate::store`].

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::store::{VERSION, now_ms, read, update};
use crate::{DiffLine, LineKind, TaskError};

/// The most versions one bot has.
pub const BOT_MEMORY_HISTORY_COUNT: usize = 50;
/// The most bytes the versions of one bot have together.
pub const BOT_MEMORY_HISTORY_BYTES: usize = 1 << 20;
/// The most pairs of lines [`memory_diff`] weighs against each other.
/// Past it every line is shown as removed and added.
const DIFF_CELLS: usize = 4 << 20;

/// What a message calls the file.
const WHAT: &str = "memory history file";

/// What a bot's memory file held at one time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryVersion {
    /// Never given to another version of the same file.
    pub id: u64,
    /// The name of the bot.
    pub bot: String,
    /// Milliseconds since 1970.
    pub at_ms: u64,
    pub content: String,
    /// The version the user put back, when this is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored_from: Option<u64>,
    /// What a newer build wrote, kept as it is.
    #[serde(flatten)]
    other: Map<String, Value>,
}

#[derive(Debug, Serialize, Deserialize)]
struct HistoryFile {
    version: u64,
    #[serde(default)]
    next_id: u64,
    #[serde(default)]
    versions: Vec<MemoryVersion>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

impl Default for HistoryFile {
    fn default() -> Self {
        Self {
            version: VERSION,
            next_id: 1,
            versions: Vec::new(),
            other: Map::new(),
        }
    }
}

impl HistoryFile {
    fn last_of(&self, bot: &str) -> Option<&MemoryVersion> {
        self.versions
            .iter()
            .rev()
            .find(|version| version.bot == bot)
    }

    fn push(&mut self, bot: &str, content: String, restored_from: Option<u64>) -> MemoryVersion {
        let used = self.versions.iter().map(|v| v.id).max().unwrap_or(0);
        let id = used.saturating_add(1).max(self.next_id);
        self.next_id = id.saturating_add(1);
        let version = MemoryVersion {
            id,
            bot: bot.to_owned(),
            at_ms: now_ms(),
            content,
            restored_from,
            other: Map::new(),
        };
        self.versions.push(version.clone());
        self.trim(bot);
        version
    }

    /// Drops the oldest versions of `bot` past the limits, but not its
    /// newest.
    fn trim(&mut self, bot: &str) {
        loop {
            let of_bot = || self.versions.iter().filter(|v| v.bot == bot);
            let count = of_bot().count();
            let bytes: usize = of_bot().map(|v| v.content.len()).sum();
            if count <= 1
                || (count <= BOT_MEMORY_HISTORY_COUNT && bytes <= BOT_MEMORY_HISTORY_BYTES)
            {
                return;
            }
            let oldest = self
                .versions
                .iter()
                .position(|v| v.bot == bot)
                .expect("the bot has versions");
            self.versions.remove(oldest);
        }
    }
}

/// `bot_memory_history.json` beside the session file at `session`.
pub fn bot_memory_history_path_beside(session: &Path) -> PathBuf {
    session.with_file_name("bot_memory_history.json")
}

/// What the memory file at `path` holds, or nothing if it is not there.
fn read_memory(path: &Path) -> Result<String, TaskError> {
    match fs::read_to_string(path) {
        Ok(content) => Ok(content),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(TaskError::new(format!(
            "the memory file could not be read ({})",
            error.kind()
        ))),
    }
}

/// The history file, or versions that are kept only as long as the
/// store.
#[derive(Debug, Default)]
pub struct MemoryHistory {
    path: Option<PathBuf>,
    /// The versions of a store without a file.
    memory: Mutex<HistoryFile>,
}

impl MemoryHistory {
    /// The store of the history file at `path`. Nothing is read or
    /// written until the store is asked. Without a path the versions are
    /// kept in the store alone.
    pub fn open(path: Option<&Path>) -> Self {
        Self {
            path: path.map(Path::to_owned),
            memory: Mutex::default(),
        }
    }

    fn update<T>(
        &self,
        change: impl FnOnce(&mut HistoryFile) -> Result<T, TaskError>,
    ) -> Result<T, TaskError> {
        match &self.path {
            Some(path) => update(path, WHAT, change),
            None => change(&mut self.memory.lock().expect("no holder panics")),
        }
    }

    /// The versions of the bot `bot`, oldest first.
    pub fn versions(&self, bot: &str) -> Result<Vec<MemoryVersion>, TaskError> {
        let versions = match &self.path {
            Some(path) => read::<HistoryFile>(path, WHAT)?.versions,
            None => self
                .memory
                .lock()
                .expect("no holder panics")
                .versions
                .clone(),
        };
        Ok(versions.into_iter().filter(|v| v.bot == bot).collect())
    }

    /// Keeps what the memory file `memory` of the bot `bot` holds, if it
    /// is not what its newest version has, and gives the new version.
    pub fn note(&self, bot: &str, memory: &Path) -> Result<Option<MemoryVersion>, TaskError> {
        let content = read_memory(memory)?;
        self.update(|file| {
            if file
                .last_of(bot)
                .is_some_and(|last| last.content == content)
            {
                return Ok(None);
            }
            Ok(Some(file.push(bot, content, None)))
        })
    }

    /// Puts the version `id` of the bot `bot` back in its memory file
    /// `memory`, and gives the version that keeps it. What the file held
    /// is kept first, if it is not kept yet.
    pub fn restore(&self, bot: &str, id: u64, memory: &Path) -> Result<MemoryVersion, TaskError> {
        let now = read_memory(memory)?;
        self.update(|file| {
            let content = file
                .versions
                .iter()
                .find(|v| v.id == id && v.bot == bot)
                .map(|v| v.content.clone())
                .ok_or_else(|| TaskError::new(format!("there is no version {id} of the memory")))?;
            if !file.last_of(bot).is_some_and(|last| last.content == now) {
                file.push(bot, now, None);
            }
            fs::write(memory, &content).map_err(|error| {
                TaskError::new(format!(
                    "the memory file could not be written ({})",
                    error.kind()
                ))
            })?;
            Ok(file.push(bot, content, Some(id)))
        })
    }

    /// Gives the versions of the bot `from` to the bot it is renamed `to`.
    pub fn rename_bot(&self, from: &str, to: &str) -> Result<(), TaskError> {
        self.update(|file| {
            for version in file.versions.iter_mut().filter(|v| v.bot == from) {
                to.clone_into(&mut version.bot);
            }
            Ok(())
        })
    }

    /// Forgets the versions of the bot `bot`, whose memory was removed.
    pub fn remove_bot(&self, bot: &str) -> Result<(), TaskError> {
        self.update(|file| {
            file.versions.retain(|v| v.bot != bot);
            Ok(())
        })
    }
}

/// The lines of `after` and of `before`, as a diff from `before` to
/// `after`: the lines both have, and those taken away and added between.
pub fn memory_diff(before: &str, after: &str) -> Vec<DiffLine> {
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = after.lines().collect();
    let line = |kind, old: Option<usize>, new: Option<usize>, text: &str| DiffLine {
        kind,
        old: old.map(|at| at as u32 + 1),
        new: new.map(|at| at as u32 + 1),
        text: text.to_owned(),
    };
    if old.len().saturating_mul(new.len()) > DIFF_CELLS {
        let removed = old
            .iter()
            .enumerate()
            .map(|(at, text)| line(LineKind::Removed, Some(at), None, text));
        let added = new
            .iter()
            .enumerate()
            .map(|(at, text)| line(LineKind::Added, None, Some(at), text));
        return removed.chain(added).collect();
    }
    // How many lines the rest of each have in common, from each place on.
    let width = new.len() + 1;
    let mut common = vec![0u32; (old.len() + 1) * width];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            common[i * width + j] = if old[i] == new[j] {
                common[(i + 1) * width + j + 1] + 1
            } else {
                common[(i + 1) * width + j].max(common[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut lines = Vec::new();
    while i < old.len() || j < new.len() {
        if i < old.len() && j < new.len() && old[i] == new[j] {
            lines.push(line(LineKind::Context, Some(i), Some(j), old[i]));
            i += 1;
            j += 1;
        } else if i < old.len()
            && (j == new.len() || common[(i + 1) * width + j] >= common[i * width + j + 1])
        {
            lines.push(line(LineKind::Removed, Some(i), None, old[i]));
            i += 1;
        } else {
            lines.push(line(LineKind::Added, None, Some(j), new[j]));
            j += 1;
        }
    }
    lines
}
