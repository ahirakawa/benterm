//! The history of a bot's memory: what `MEMORY.md` held before each
//! change, kept beside the session file and outside the bot's home, so
//! that the bot cannot write it. A version can be put back, and putting
//! it back is kept too. The oldest versions go first when there are too
//! many, or too many bytes.

use std::path::PathBuf;

use benterm_task::{
    BOT_MEMORY_HISTORY_BYTES, BOT_MEMORY_HISTORY_COUNT, BotLaunch, BotStore, BotValues, LineKind,
    MemoryHistory, bot_memory_history_path_beside, bot_settings, bots_path_beside, memory_diff,
};

struct Place {
    _dir: tempfile::TempDir,
    session: PathBuf,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let session = dir.path().join("state/session.json");
        Self { _dir: dir, session }
    }

    /// The store as an app that has just started has it.
    fn history(&self) -> MemoryHistory {
        MemoryHistory::open(Some(&bot_memory_history_path_beside(&self.session)))
    }

    /// The memory file of a new bot named `name`.
    fn bot(&self, name: &str) -> (PathBuf, PathBuf) {
        let bot = BotStore::open(Some(&bots_path_beside(&self.session)))
            .create(BotValues {
                name: name.into(),
                ..BotValues::default()
            })
            .unwrap();
        (bot.home.clone(), bot.memory_path())
    }
}

#[test]
fn a_changed_memory_is_kept_once_after_a_restart() {
    let place = Place::new();
    let (_, memory) = place.bot("scout");
    std::fs::write(&memory, "first\n").unwrap();
    let kept = place.history().note("scout", &memory).unwrap();
    assert_eq!(kept.map(|version| version.content), Some("first\n".into()));
    // Nothing changed since.
    assert_eq!(place.history().note("scout", &memory).unwrap(), None);
    std::fs::write(&memory, "first\nsecond\n").unwrap();
    place.history().note("scout", &memory).unwrap().unwrap();

    let versions = place.history().versions("scout").unwrap();
    let contents: Vec<&str> = versions.iter().map(|v| v.content.as_str()).collect();
    assert_eq!(contents, ["first\n", "first\nsecond\n"]);
    assert!(versions[0].id < versions[1].id);
    assert!(versions.iter().all(|v| v.restored_from.is_none()));
}

#[test]
fn a_missing_memory_file_is_kept_as_empty() {
    let place = Place::new();
    let (_, memory) = place.bot("scout");
    std::fs::remove_file(&memory).unwrap();
    let kept = place.history().note("scout", &memory).unwrap().unwrap();
    assert_eq!(kept.content, "");
}

#[test]
fn each_bot_has_its_own_history() {
    let place = Place::new();
    let (_, a) = place.bot("a");
    let (_, b) = place.bot("b");
    std::fs::write(&a, "of a").unwrap();
    std::fs::write(&b, "of b").unwrap();
    place.history().note("a", &a).unwrap();
    place.history().note("b", &b).unwrap();
    let of_a = place.history().versions("a").unwrap();
    assert_eq!(of_a.len(), 1);
    assert_eq!(of_a[0].content, "of a");
}

#[test]
fn putting_a_version_back_writes_the_memory_and_is_kept_too() {
    let place = Place::new();
    let (_, memory) = place.bot("scout");
    std::fs::write(&memory, "good\n").unwrap();
    let good = place.history().note("scout", &memory).unwrap().unwrap();
    std::fs::write(&memory, "bad\n").unwrap();
    place.history().note("scout", &memory).unwrap().unwrap();
    // The bot changed it again, and the turn has not ended.
    std::fs::write(&memory, "worse\n").unwrap();

    let restored = place.history().restore("scout", good.id, &memory).unwrap();
    assert_eq!(std::fs::read_to_string(&memory).unwrap(), "good\n");
    assert_eq!(restored.restored_from, Some(good.id));

    let versions = place.history().versions("scout").unwrap();
    let contents: Vec<&str> = versions.iter().map(|v| v.content.as_str()).collect();
    // What it held before it was put back is not lost.
    assert_eq!(contents, ["good\n", "bad\n", "worse\n", "good\n"]);
    assert_eq!(versions.last().unwrap(), &restored);
}

#[test]
fn putting_back_a_version_that_is_not_there_changes_nothing() {
    let place = Place::new();
    let (_, memory) = place.bot("scout");
    std::fs::write(&memory, "now").unwrap();
    assert!(place.history().restore("scout", 99, &memory).is_err());
    assert_eq!(std::fs::read_to_string(&memory).unwrap(), "now");
    assert!(place.history().versions("scout").unwrap().is_empty());
}

#[test]
fn a_version_of_another_bot_is_not_put_back() {
    let place = Place::new();
    let (_, a) = place.bot("a");
    let (_, b) = place.bot("b");
    std::fs::write(&a, "of a").unwrap();
    let of_a = place.history().note("a", &a).unwrap().unwrap();
    assert!(place.history().restore("b", of_a.id, &b).is_err());
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "");
}

#[test]
fn the_oldest_versions_go_first_past_the_count() {
    let place = Place::new();
    let (_, memory) = place.bot("scout");
    let history = place.history();
    for n in 0..BOT_MEMORY_HISTORY_COUNT + 3 {
        std::fs::write(&memory, n.to_string()).unwrap();
        history.note("scout", &memory).unwrap();
    }
    let versions = history.versions("scout").unwrap();
    assert_eq!(versions.len(), BOT_MEMORY_HISTORY_COUNT);
    assert_eq!(versions[0].content, "3");
    assert_eq!(
        versions.last().unwrap().content,
        (BOT_MEMORY_HISTORY_COUNT + 2).to_string()
    );
}

#[test]
fn the_oldest_versions_go_first_past_the_bytes_and_the_newest_stays() {
    let place = Place::new();
    let (_, memory) = place.bot("scout");
    let history = place.history();
    let third = BOT_MEMORY_HISTORY_BYTES / 3 + 1;
    for ch in ['a', 'b', 'c'] {
        std::fs::write(&memory, ch.to_string().repeat(third)).unwrap();
        history.note("scout", &memory).unwrap();
    }
    let versions = history.versions("scout").unwrap();
    let firsts: Vec<char> = versions
        .iter()
        .map(|v| v.content.chars().next().unwrap())
        .collect();
    assert_eq!(firsts, ['b', 'c']);
    // One version over the limit alone is still kept.
    std::fs::write(&memory, "d".repeat(BOT_MEMORY_HISTORY_BYTES + 1)).unwrap();
    history.note("scout", &memory).unwrap();
    let versions = history.versions("scout").unwrap();
    assert_eq!(versions.len(), 1);
    assert!(versions[0].content.starts_with('d'));
}

#[test]
fn a_renamed_bot_keeps_its_history_and_a_removed_one_loses_it() {
    let place = Place::new();
    let (_, memory) = place.bot("old");
    std::fs::write(&memory, "kept").unwrap();
    place.history().note("old", &memory).unwrap();
    place.history().rename_bot("old", "new").unwrap();
    assert!(place.history().versions("old").unwrap().is_empty());
    assert_eq!(place.history().versions("new").unwrap().len(), 1);
    place.history().remove_bot("new").unwrap();
    assert!(place.history().versions("new").unwrap().is_empty());
}

#[test]
fn the_history_is_outside_the_home_where_the_bot_cannot_write() {
    let place = Place::new();
    let (home, memory) = place.bot("scout");
    std::fs::write(&memory, "x").unwrap();
    place.history().note("scout", &memory).unwrap();
    let file = bot_memory_history_path_beside(&place.session);
    assert!(file.exists());
    let file = file.canonicalize().unwrap();
    let home = home.canonicalize().unwrap();
    assert!(!file.starts_with(&home));
    // The bot may write no file but the memory file of its home.
    let settings: serde_json::Value =
        serde_json::from_str(&bot_settings(&BotLaunch::default())).unwrap();
    let writes: Vec<&str> = settings["permissions"]["allow"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|rule| rule.as_str())
        .filter(|rule| rule.starts_with("Edit(") || rule.starts_with("Write("))
        .collect();
    assert!(!writes.is_empty());
    for rule in writes {
        let path = rule
            .split_once('(')
            .unwrap()
            .1
            .trim_end_matches(')')
            .trim_start_matches("./");
        let reached = home.join(path);
        assert_eq!(reached, memory.canonicalize().unwrap(), "{rule}");
        assert_ne!(reached, file, "{rule}");
    }
}

#[test]
fn the_diff_of_two_versions_has_the_lines_kept_added_and_removed() {
    let lines = memory_diff("a\nb\nc\n", "a\nc\nd\n");
    let marked: Vec<(LineKind, &str)> = lines
        .iter()
        .map(|line| (line.kind, line.text.as_str()))
        .collect();
    assert_eq!(
        marked,
        [
            (LineKind::Context, "a"),
            (LineKind::Removed, "b"),
            (LineKind::Context, "c"),
            (LineKind::Added, "d"),
        ]
    );
    assert_eq!(lines[2].old, Some(3));
    assert_eq!(lines[2].new, Some(2));
    assert_eq!(lines[3].old, None);
    assert_eq!(lines[3].new, Some(3));
}

#[test]
fn the_diff_from_nothing_adds_every_line() {
    let lines = memory_diff("", "a\nb");
    assert!(lines.iter().all(|line| line.kind == LineKind::Added));
    assert_eq!(lines.len(), 2);
}
