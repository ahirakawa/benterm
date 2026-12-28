//! The past conversations are read from made-up transcripts of Claude Code
//! and Codex in a temporary folder, in the shapes the agents write.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant, SystemTime};

use benterm_session::Agent;
use benterm_session::past::{Limits, Past, Roots, clean, find, shown_time};
use serde_json::{Value, json};

const CLAUDE_ID: &str = "0b1c2d3e-0000-4000-8000-000000000001";
const CODEX_ID: &str = "0b1c2d3e-0000-4000-8000-000000000002";

/// A second since 1970 to set the times of the files from.
const BASE: u64 = 1_800_000_000;

struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_owned();
        Self { _dir: dir, root }
    }

    fn roots(&self) -> Roots {
        Roots {
            claude: Some(self.root.join("claude")),
            codex: Some(self.root.join("codex")),
        }
    }

    /// Writes a transcript of Claude Code with `lines`, last written at
    /// `BASE + at` seconds.
    fn claude(&self, id: &str, lines: &[Value], at: u64) -> PathBuf {
        let path = self
            .root
            .join("claude/projects/-home-u-repo")
            .join(format!("{id}.jsonl"));
        write(&path, lines, at);
        path
    }

    fn codex(&self, id: &str, lines: &[Value], at: u64) -> PathBuf {
        let path = self
            .root
            .join("codex/sessions/2026/12/20")
            .join(format!("rollout-2026-12-20T10-00-00-{id}.jsonl"));
        write(&path, lines, at);
        path
    }
}

fn write(path: &Path, lines: &[Value], at: u64) {
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    write_text(path, &text, at);
}

fn write_text(path: &Path, text: &str, at: u64) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(BASE + at))
        .unwrap();
}

fn claude_user(cwd: &str, text: &str) -> Value {
    json!({"type": "user", "cwd": cwd, "sessionId": CLAUDE_ID, "uuid": "u1",
        "timestamp": "2026-12-20T10:00:00.000Z",
        "message": {"role": "user", "content": text}})
}

fn claude_answer(text: &str) -> Value {
    json!({"type": "assistant", "cwd": "/home/u/repo", "uuid": "a1",
        "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}})
}

fn claude_title(title: &str) -> Value {
    json!({"type": "ai-title", "aiTitle": title, "sessionId": CLAUDE_ID})
}

fn codex_meta(id: &str, cwd: &str) -> Value {
    json!({"timestamp": "2026-12-20T10:00:00.000Z", "type": "session_meta",
        "payload": {"id": id, "cwd": cwd, "timestamp": "2026-12-20T10:00:00.000Z"}})
}

fn codex_message(role: &str, text: &str) -> Value {
    json!({"timestamp": "2026-12-20T10:00:01.000Z", "type": "response_item",
        "payload": {"type": "message", "role": role,
            "content": [{"type": if role == "user" { "input_text" } else { "output_text" }, "text": text}]}})
}

fn found(place: &Place) -> Vec<Past> {
    find(&place.roots(), Limits::default(), &AtomicBool::new(false))
        .unwrap()
        .conversations
}

fn ms(at: u64) -> u64 {
    (BASE + at) * 1000
}

/// A usual pair: a conversation of Claude Code in `/home/u/repo`, and a
/// later one of Codex in `/home/u/other`.
fn two(place: &Place) {
    place.claude(
        CLAUDE_ID,
        &[
            json!({"type": "permission-mode", "permissionMode": "default", "sessionId": CLAUDE_ID}),
            json!({"type": "user", "isMeta": true, "cwd": "/home/u/repo",
                "message": {"role": "user", "content": "<system-reminder>notes</system-reminder>"}}),
            json!({"type": "user", "cwd": "/home/u/repo",
                "message": {"role": "user", "content": "<command-name>/clear</command-name>"}}),
            claude_user("/home/u/repo", "設定の画面を直してほしい\n細かいことは任せる"),
            claude_answer("画面の余白を詰めました。"),
            claude_title("Fix the settings screen"),
        ],
        10,
    );
    place.codex(
        CODEX_ID,
        &[
            codex_meta(CODEX_ID, "/home/u/other"),
            codex_message("developer", "rules"),
            codex_message("user", "# AGENTS.md instructions for /home/u/other"),
            codex_message(
                "user",
                "<environment_context>\n  <cwd>/home/u/other</cwd>\n</environment_context>",
            ),
            codex_message("user", "Add a flag for the dry run"),
            codex_message("assistant", "The flag is --dry-run now."),
        ],
        20,
    );
}

#[test]
fn conversations_are_listed_newest_first_with_folder_agent_time_and_first_prompt() {
    let place = Place::new();
    two(&place);
    let found = found(&place);
    assert_eq!(found.len(), 2, "{found:?}");

    let codex = &found[0];
    assert_eq!(codex.conversation.agent, Agent::Codex);
    assert_eq!(codex.conversation.id(), CODEX_ID);
    assert_eq!(codex.folder.as_deref(), Some(Path::new("/home/u/other")));
    assert_eq!(codex.last_ms, ms(20));
    assert_eq!(
        codex.first_prompt.as_deref(),
        Some("Add a flag for the dry run")
    );
    assert_eq!(codex.title, None);

    let claude = &found[1];
    assert_eq!(claude.conversation.agent, Agent::Claude);
    assert_eq!(claude.conversation.id(), CLAUDE_ID);
    assert_eq!(claude.folder.as_deref(), Some(Path::new("/home/u/repo")));
    assert_eq!(claude.last_ms, ms(10));
    // On one line.
    assert_eq!(
        claude.first_prompt.as_deref(),
        Some("設定の画面を直してほしい 細かいことは任せる")
    );
    assert_eq!(claude.title.as_deref(), Some("Fix the settings screen"));
    assert_eq!(
        claude.conversation.resume_command(),
        format!("claude --resume {CLAUDE_ID}")
    );
    assert_eq!(
        codex.conversation.resume_command(),
        format!("codex resume {CODEX_ID}")
    );
}

#[test]
fn the_last_title_of_claude_code_is_taken() {
    let place = Place::new();
    place.claude(
        CLAUDE_ID,
        &[
            claude_user("/home/u/repo", "first"),
            claude_title("Old title"),
            claude_answer("answer"),
            claude_title("New title"),
        ],
        1,
    );
    assert_eq!(found(&place)[0].title.as_deref(), Some("New title"));
}

#[test]
fn the_title_of_codex_comes_from_its_session_index() {
    let place = Place::new();
    two(&place);
    let index = [
        json!({"id": CODEX_ID, "thread_name": "Old name", "updated_at": "2026-12-20T10:00:00Z"}),
        json!({"id": "another", "thread_name": "Other", "updated_at": "2026-12-20T10:00:00Z"}),
        json!({"id": CODEX_ID, "thread_name": "Dry run flag", "updated_at": "2026-12-20T11:00:00Z"}),
    ];
    write(&place.root.join("codex/session_index.jsonl"), &index, 0);
    assert_eq!(found(&place)[0].title.as_deref(), Some("Dry run flag"));
}

#[test]
fn a_file_that_is_no_conversation_is_left_out() {
    let place = Place::new();
    two(&place);
    // Not named by an id that can be typed into a shell.
    place.claude("not an id", &[claude_user("/home/u/repo", "x")], 30);
    // Neither is a file that is not a transcript, nor a subagent's.
    write_text(
        &place.root.join("claude/projects/-home-u-repo/notes.txt"),
        "x",
        30,
    );
    place.claude(
        &format!("{CLAUDE_ID}/subagents/agent-1"),
        &[claude_user("/home/u/repo", "x")],
        30,
    );
    // A transcript without a prompt yet is still a conversation.
    let empty = "0b1c2d3e-0000-4000-8000-000000000009";
    place.claude(
        empty,
        &[json!({"type": "permission-mode", "sessionId": empty})],
        5,
    );
    let found = found(&place);
    let ids: Vec<&str> = found.iter().map(|past| past.conversation.id()).collect();
    assert_eq!(ids, [CODEX_ID, CLAUDE_ID, empty]);
    assert_eq!(found[2].first_prompt, None);
    assert_eq!(found[2].folder, None);
}

#[test]
fn control_characters_are_taken_out_of_what_is_shown() {
    let place = Place::new();
    place.claude(
        CLAUDE_ID,
        &[
            claude_user("/home/u/repo", "a\u{1b}[31mred\u{7}\tb\u{202e}c\r\nd\u{0}"),
            claude_title("t\u{1b}]0;x\u{7}itle\u{200b}"),
        ],
        1,
    );
    let past = &found(&place)[0];
    assert_eq!(past.first_prompt.as_deref(), Some("a[31mred bc d"));
    assert_eq!(past.title.as_deref(), Some("t]0;xitle"));
    assert_eq!(clean("  x \n\n y  ", 100), "x y");
}

#[test]
fn a_long_first_prompt_is_cut() {
    let place = Place::new();
    let long = "あ".repeat(5000);
    place.claude(CLAUDE_ID, &[claude_user("/home/u/repo", &long)], 1);
    let prompt = found(&place)[0].first_prompt.clone().unwrap();
    assert!(prompt.chars().count() <= 201, "{}", prompt.chars().count());
    assert!(prompt.ends_with('…'));
    assert_eq!(clean("abcdef", 3), "abc…");
    assert_eq!(clean("abc", 3), "abc");
}

#[test]
fn titles_prompts_answers_and_folders_are_searched_in_any_case() {
    let place = Place::new();
    two(&place);
    let found = found(&place);
    let (codex, claude) = (&found[0], &found[1]);
    assert!(claude.matches("settings"));
    assert!(claude.matches("SETTINGS screen"));
    assert!(claude.matches("余白"));
    assert!(claude.matches("細かい"));
    assert!(claude.matches("u/repo"));
    assert!(claude.matches(""));
    assert!(!claude.matches("dry"));
    assert!(!claude.matches("settings dry"));
    assert!(codex.matches("--DRY-run"));
    assert!(codex.matches("flag"));
    // What the agent's program wrote is no prompt.
    assert!(!codex.matches("AGENTS.md"));
    assert!(!claude.matches("system-reminder"));
}

#[test]
fn a_conversation_is_in_a_checkout_when_its_folder_is_in_it() {
    let place = Place::new();
    two(&place);
    let claude = found(&place).remove(1);
    assert!(claude.is_in(Path::new("/home/u/repo")));
    assert!(claude.is_in(Path::new("/home/u")));
    assert!(!claude.is_in(Path::new("/home/u/rep")));
    assert!(!claude.is_in(Path::new("/home/u/repo/sub")));
}

#[test]
fn only_the_newest_files_are_read() {
    let place = Place::new();
    for at in 0..5u64 {
        let id = format!("0b1c2d3e-0000-4000-8000-00000000010{at}");
        place.claude(&id, &[claude_user("/home/u/repo", &format!("n{at}"))], at);
    }
    let limits = Limits {
        max_files: 3,
        ..Limits::default()
    };
    let found = find(&place.roots(), limits, &AtomicBool::new(false)).unwrap();
    let prompts: Vec<_> = found
        .conversations
        .iter()
        .map(|past| past.first_prompt.clone().unwrap())
        .collect();
    assert_eq!(prompts, ["n4", "n3", "n2"]);
    assert_eq!(found.left_out, 2);
}

#[test]
fn of_a_long_transcript_its_start_and_its_end_are_read() {
    let place = Place::new();
    let filler: Vec<Value> = (0..400)
        .map(|n| claude_answer(&format!("middle {n} {}", "x".repeat(1000))))
        .collect();
    let mut lines = vec![claude_user("/home/u/repo", "the first prompt")];
    lines.extend(filler);
    lines.push(claude_answer("the last answer"));
    lines.push(claude_title("The title at the end"));
    place.claude(CLAUDE_ID, &lines, 1);
    let limits = Limits::default();
    let past = &find(&place.roots(), limits, &AtomicBool::new(false))
        .unwrap()
        .conversations[0];
    assert!(
        fs::metadata(
            place
                .root
                .join("claude/projects/-home-u-repo")
                .join(format!("{CLAUDE_ID}.jsonl"))
        )
        .unwrap()
        .len()
            > limits.head_bytes + limits.tail_bytes
    );
    assert_eq!(past.first_prompt.as_deref(), Some("the first prompt"));
    assert_eq!(past.title.as_deref(), Some("The title at the end"));
    assert!(past.matches("the last answer"));
    assert!(!past.matches("middle 200 "));
}

/// Every file under `root` with what it holds and when it was changed.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let mut files = BTreeMap::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap().flatten() {
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                folders.push(path.clone());
            }
            let bytes = if meta.is_file() {
                fs::read(&path).unwrap()
            } else {
                Vec::new()
            };
            files.insert(path, (bytes, meta.modified().unwrap()));
        }
    }
    files
}

#[test]
fn the_transcripts_are_only_read() {
    let place = Place::new();
    two(&place);
    write(
        &place.root.join("codex/session_index.jsonl"),
        &[json!({"id": CODEX_ID, "thread_name": "n"})],
        0,
    );
    let before = snapshot(&place.root);
    assert_eq!(found(&place).len(), 2);
    assert_eq!(snapshot(&place.root), before);
}

#[test]
fn a_search_that_is_stopped_finds_nothing() {
    let place = Place::new();
    two(&place);
    assert_eq!(
        find(&place.roots(), Limits::default(), &AtomicBool::new(true)),
        None
    );
}

#[test]
fn without_folders_nothing_is_found() {
    let place = Place::new();
    let found = find(&place.roots(), Limits::default(), &AtomicBool::new(false)).unwrap();
    assert!(found.conversations.is_empty());
    assert_eq!(found.left_out, 0);
    let none = Roots::default();
    assert!(
        find(&none, Limits::default(), &AtomicBool::new(false))
            .unwrap()
            .conversations
            .is_empty()
    );
}

#[test]
fn times_are_shown_in_the_users_clock() {
    // 2027-01-15 08:00:00 UTC.
    let at_ms = 1_800_000_000_000;
    assert_eq!(shown_time(at_ms, 0), "2027-01-15 08:00");
    assert_eq!(shown_time(at_ms, 9 * 3600), "2027-01-15 17:00");
    assert_eq!(shown_time(at_ms, -9 * 3600), "2027-01-14 23:00");
}

/// How long reading takes with many long transcripts. Run with
/// `cargo test -p benterm_session --release --test past -- --ignored --nocapture`.
#[test]
#[ignore]
fn reading_many_long_transcripts() {
    let place = Place::new();
    let answer = claude_answer(&"word ".repeat(400)).to_string();
    let mut text = claude_user("/home/u/repo", "the first prompt").to_string();
    text.push('\n');
    while text.len() < 1024 * 1024 {
        text.push_str(&answer);
        text.push('\n');
    }
    let count = 1000;
    for n in 0..count {
        let id = format!("0b1c2d3e-0000-4000-8000-{n:012}");
        let path = place
            .root
            .join(format!("claude/projects/-home-u-repo-{}", n % 100))
            .join(format!("{id}.jsonl"));
        write_text(&path, &text, n);
    }
    let started = Instant::now();
    let found = find(&place.roots(), Limits::default(), &AtomicBool::new(false)).unwrap();
    let took = started.elapsed();
    let started = Instant::now();
    let matched = found
        .conversations
        .iter()
        .filter(|past| past.matches("first prompt word"))
        .count();
    let searched = started.elapsed();
    println!(
        "{count} transcripts of 1 MiB: {} read in {took:?}, {} left out, searched in {searched:?} ({matched} matched)",
        found.conversations.len(),
        found.left_out
    );
}
