//! The usage of the agents is read from made-up transcripts of Claude Code
//! and Codex in a temporary folder, in the shapes the agents write. The
//! texts in them are made up and stand for what the agents write.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime};

use benterm_session::Agent;
use benterm_session::past::{Limits, Roots};
use benterm_session::usage::{
    ConversationUsage, LIMITS, Tokens, Usage, days, read, reads_lines_of,
};
use serde_json::{Value, json};

const CLAUDE_A: &str = "0b1c2d3e-0000-4000-8000-000000000001";
const CLAUDE_B: &str = "0b1c2d3e-0000-4000-8000-000000000002";
const CODEX_A: &str = "0b1c2d3e-0000-4000-8000-000000000003";
const CODEX_B: &str = "0b1c2d3e-0000-4000-8000-000000000004";

/// A second since 1970 to set the times of the files from:
/// 2027-01-15 08:00 UTC.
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

    fn claude_path(&self, id: &str) -> PathBuf {
        self.root
            .join("claude/projects/-home-u-repo")
            .join(format!("{id}.jsonl"))
    }

    fn codex_path(&self, id: &str) -> PathBuf {
        self.root
            .join("codex/sessions/2027/01/15")
            .join(format!("rollout-2027-01-15T08-00-00-{id}.jsonl"))
    }

    fn claude(&self, id: &str, lines: &[Value], at: u64) -> PathBuf {
        let path = self.claude_path(id);
        write(&path, &lines_text(lines), at);
        path
    }

    fn codex(&self, id: &str, lines: &[Value], at: u64) -> PathBuf {
        let path = self.codex_path(id);
        write(&path, &lines_text(lines), at);
        path
    }

    fn read(&self) -> Usage {
        read(&self.roots(), LIMITS, &AtomicBool::new(false)).expect("not stopped")
    }
}

fn lines_text(lines: &[Value]) -> String {
    lines.iter().map(|line| format!("{line}\n")).collect()
}

fn write(path: &Path, text: &str, at: u64) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    set_time(path, at);
}

fn set_time(path: &Path, at: u64) {
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(BASE + at))
        .unwrap();
}

fn ms(at: u64) -> u64 {
    (BASE + at) * 1000
}

/// A line of the user, whose text is made up.
fn claude_user() -> Value {
    json!({"type": "user", "cwd": "/home/u/repo", "uuid": "u1",
        "message": {"role": "user", "content": "made-up prompt"}})
}

/// A line of an answer with its usage, as Claude Code writes one for each
/// part of a message, each with the usage of the whole message.
fn claude_answer(id: &str, input: u64, cache_read: u64, cache_write: u64, output: u64) -> Value {
    json!({"type": "assistant", "cwd": "/home/u/repo", "requestId": "req",
        "message": {"id": id, "role": "assistant", "model": "model-a",
            "content": [{"type": "text", "text": "made-up answer"}],
            "usage": {"input_tokens": input, "output_tokens": output,
                "cache_read_input_tokens": cache_read,
                "cache_creation_input_tokens": cache_write,
                "cache_creation": {"ephemeral_5m_input_tokens": 0}}}})
}

/// The running sum Claude Code writes of a conversation, with two models.
fn cost_state(cost: f64, unknown: bool) -> Value {
    json!({"type": "cost-state", "sessionId": CLAUDE_A, "totalCostUSD": cost,
        "hasUnknownModelCost": unknown, "totalDuration": 1000,
        "modelUsage": {
            "model-a": {"inputTokens": 10, "outputTokens": 200, "cacheReadInputTokens": 3000,
                "cacheCreationInputTokens": 400, "thinkingTokens": 5, "costUSD": cost - 0.25},
            "model-b": {"inputTokens": 1, "outputTokens": 20, "cacheReadInputTokens": 300,
                "cacheCreationInputTokens": 40, "thinkingTokens": 0, "costUSD": 0.25}}})
}

/// What [`cost_state`] counts.
const COST_STATE_TOKENS: Tokens = Tokens {
    input: 11,
    cache_read: 3300,
    cache_write: 440,
    output: 220,
};

fn codex_message() -> Value {
    json!({"timestamp": "2027-01-15T07:00:00.000Z", "type": "response_item",
        "payload": {"type": "message", "role": "user",
            "content": [{"type": "input_text", "text": "made-up prompt"}]}})
}

/// A count of Codex: the running sum of the conversation, and its limits
/// as they were at `timestamp`.
fn codex_count(timestamp: &str, input: u64, cached: u64, output: u64, limits: Value) -> Value {
    json!({"timestamp": timestamp, "type": "event_msg",
        "payload": {"type": "token_count",
            "info": {"total_token_usage": {"input_tokens": input, "cached_input_tokens": cached,
                "cache_write_input_tokens": 0, "output_tokens": output,
                "reasoning_output_tokens": 1, "total_tokens": input + output},
                "last_token_usage": {"input_tokens": 1, "cached_input_tokens": 0,
                "cache_write_input_tokens": 0, "output_tokens": 1,
                "reasoning_output_tokens": 0, "total_tokens": 2}},
            "rate_limits": limits}})
}

fn codex_limits(id: &str, primary: f64, secondary: f64, resets_at: u64) -> Value {
    json!({"limit_id": id, "limit_name": null, "plan_type": "made-up",
        "primary": {"used_percent": primary, "window_minutes": 300, "resets_at": resets_at},
        "secondary": {"used_percent": secondary, "window_minutes": 10080,
            "resets_at": resets_at + 86_400},
        "credits": {"has_credits": false, "unlimited": false, "balance": "0"}})
}

fn of<'a>(usage: &'a Usage, id: &str) -> &'a ConversationUsage {
    usage
        .conversations
        .iter()
        .find(|c| c.conversation.id() == id)
        .unwrap_or_else(|| panic!("{id} is read"))
}

#[test]
fn the_last_cost_state_of_claude_code_gives_its_tokens_and_cost() {
    let place = Place::new();
    place.claude(
        CLAUDE_A,
        &[
            claude_user(),
            claude_answer("msg-1", 1, 2, 3, 4),
            cost_state(0.75, false),
            claude_answer("msg-2", 5, 6, 7, 8),
            cost_state(1.5, false),
        ],
        10,
    );
    let usage = place.read();
    let read = of(&usage, CLAUDE_A);
    assert_eq!(read.conversation.agent, Agent::Claude);
    assert_eq!(read.last_ms, ms(10));
    assert_eq!(read.tokens, COST_STATE_TOKENS);
    assert_eq!(read.tokens.total(), 11 + 3300 + 440 + 220);
    assert_eq!(read.cost_usd, Some(1.5));
    assert!(!read.partial);
}

#[test]
fn a_cost_the_record_does_not_know_whole_is_not_shown() {
    let place = Place::new();
    place.claude(CLAUDE_A, &[cost_state(0.5, true)], 10);
    let usage = place.read();
    let read = of(&usage, CLAUDE_A);
    assert_eq!(read.tokens, COST_STATE_TOKENS);
    assert_eq!(read.cost_usd, None);
}

#[test]
fn answers_after_the_last_cost_state_are_added_without_a_cost() {
    let place = Place::new();
    place.claude(
        CLAUDE_A,
        &[
            cost_state(1.0, false),
            claude_answer("msg-9", 1, 2, 3, 4),
            claude_answer("msg-9", 1, 2, 3, 4),
        ],
        10,
    );
    let usage = place.read();
    let read = of(&usage, CLAUDE_A);
    assert_eq!(
        read.tokens,
        Tokens {
            input: 12,
            cache_read: 3302,
            cache_write: 443,
            output: 224,
        }
    );
    assert_eq!(read.cost_usd, None);
}

#[test]
fn without_a_cost_state_the_answers_are_added_once_each() {
    let place = Place::new();
    place.claude(
        CLAUDE_A,
        &[
            claude_user(),
            claude_answer("msg-1", 1, 10, 100, 1000),
            claude_answer("msg-1", 1, 10, 100, 1000),
            claude_answer("msg-2", 2, 20, 200, 2000),
        ],
        10,
    );
    let usage = place.read();
    let read = of(&usage, CLAUDE_A);
    assert_eq!(
        read.tokens,
        Tokens {
            input: 3,
            cache_read: 30,
            cache_write: 300,
            output: 3000,
        }
    );
    assert_eq!(read.cost_usd, None);
    assert!(!read.partial);
}

#[test]
fn the_last_count_of_codex_gives_its_tokens_without_a_cost() {
    let place = Place::new();
    place.codex(
        CODEX_A,
        &[
            codex_message(),
            codex_count("2027-01-15T07:00:00.000Z", 100, 40, 10, Value::Null),
            codex_count("2027-01-15T07:10:00.000Z", 1000, 600, 50, Value::Null),
            json!({"timestamp": "2027-01-15T07:11:00.000Z", "type": "event_msg",
                "payload": {"type": "token_count", "info": null, "rate_limits": null}}),
        ],
        10,
    );
    let usage = place.read();
    let read = of(&usage, CODEX_A);
    assert_eq!(read.conversation.agent, Agent::Codex);
    // Codex counts the cached input in the input.
    assert_eq!(
        read.tokens,
        Tokens {
            input: 400,
            cache_read: 600,
            cache_write: 0,
            output: 50,
        }
    );
    assert_eq!(read.tokens.total(), 1050);
    assert_eq!(read.cost_usd, None);
}

#[test]
fn a_conversation_without_counts_is_not_listed() {
    let place = Place::new();
    place.claude(CLAUDE_A, &[claude_user()], 10);
    place.codex(CODEX_A, &[codex_message()], 20);
    let usage = place.read();
    assert!(usage.conversations.is_empty());
    assert_eq!((usage.left_out, usage.cut, usage.unreadable), (0, 0, 0));
}

#[test]
fn conversations_are_listed_newest_first() {
    let place = Place::new();
    place.claude(CLAUDE_A, &[cost_state(1.0, false)], 10);
    place.codex(
        CODEX_A,
        &[codex_count(
            "2027-01-15T07:00:00.000Z",
            10,
            0,
            1,
            Value::Null,
        )],
        30,
    );
    place.claude(CLAUDE_B, &[cost_state(2.0, false)], 20);
    let usage = place.read();
    let ids: Vec<_> = usage
        .conversations
        .iter()
        .map(|c| c.conversation.id())
        .collect();
    assert_eq!(ids, [CODEX_A, CLAUDE_B, CLAUDE_A]);
}

#[test]
fn the_newest_limits_of_codex_are_kept_with_when_they_were_written() {
    let place = Place::new();
    let resets = BASE + 3600;
    place.codex(
        CODEX_A,
        &[
            codex_count(
                "2027-01-15T07:00:00.000Z",
                10,
                0,
                1,
                codex_limits("codex", 10.0, 1.0, resets),
            ),
            codex_count(
                "2027-01-15T07:30:00.500Z",
                10,
                0,
                1,
                codex_limits("codex", 42.5, 7.0, resets),
            ),
        ],
        10,
    );
    place.codex(
        CODEX_B,
        &[
            codex_count(
                "2027-01-15T07:20:00.000Z",
                10,
                0,
                1,
                codex_limits("codex", 30.0, 5.0, resets),
            ),
            codex_count(
                "2027-01-15T07:25:00.000Z",
                10,
                0,
                1,
                codex_limits("premium", 3.0, 2.0, resets),
            ),
        ],
        20,
    );
    let usage = place.read();
    let names: Vec<_> = usage.limits.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["codex", "premium"]);
    let codex = &usage.limits[0];
    // 2027-01-15T07:30:00.500Z
    assert_eq!(codex.recorded_ms, (BASE - 1800) * 1000 + 500);
    let primary = codex.primary.as_ref().unwrap();
    assert_eq!(primary.used_percent, 42.5);
    assert_eq!(primary.window_minutes, Some(300));
    assert_eq!(primary.resets_at_ms, Some(resets * 1000));
    assert!(!primary.has_reset(resets * 1000 - 1));
    assert!(primary.has_reset(resets * 1000));
    let secondary = codex.secondary.as_ref().unwrap();
    assert_eq!(secondary.used_percent, 7.0);
    assert_eq!(secondary.window_minutes, Some(10080));
    assert_eq!(usage.limits[1].primary.as_ref().unwrap().used_percent, 3.0);
}

#[test]
fn limits_without_a_time_are_not_kept() {
    let place = Place::new();
    let mut count = codex_count("", 10, 0, 1, codex_limits("codex", 10.0, 1.0, BASE));
    count.as_object_mut().unwrap().remove("timestamp");
    place.codex(CODEX_A, &[count], 10);
    let usage = place.read();
    assert!(usage.limits.is_empty());
    assert_eq!(usage.conversations.len(), 1);
}

#[test]
fn days_add_the_conversations_last_written_on_them_by_agent() {
    let conversation = |agent, id: &str, at: u64, tokens: u64, cost, partial| ConversationUsage {
        conversation: benterm_session::Conversation::new(agent, id).unwrap(),
        last_ms: ms(at),
        tokens: Tokens {
            input: tokens,
            cache_read: 0,
            cache_write: 0,
            output: 1,
        },
        cost_usd: cost,
        partial,
    };
    // BASE is 08:00 UTC; at UTC+9, BASE + 16 hours is on the next day.
    let next_day = 16 * 3600;
    let conversations = [
        conversation(Agent::Codex, CODEX_A, next_day, 7, None, false),
        conversation(Agent::Claude, CLAUDE_A, 20, 100, Some(1.25), false),
        conversation(Agent::Codex, CODEX_B, 15, 5, None, true),
        conversation(Agent::Claude, CLAUDE_B, 10, 10, Some(0.5), false),
    ];
    let shown = days(&conversations, 9 * 3600);
    let rows: Vec<_> = shown
        .iter()
        .map(|d| {
            (
                d.day.as_str(),
                d.agent,
                d.conversations,
                d.tokens.total(),
                d.cost_usd,
                d.partial,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("2027-01-16", Agent::Codex, 1, 8, None, false),
            ("2027-01-15", Agent::Claude, 2, 112, Some(1.75), false),
            ("2027-01-15", Agent::Codex, 1, 6, None, true),
        ]
    );
}

#[test]
fn a_day_has_a_cost_only_when_each_of_its_conversations_has_one() {
    let conversation = |id: &str, cost| ConversationUsage {
        conversation: benterm_session::Conversation::new(Agent::Claude, id).unwrap(),
        last_ms: ms(0),
        tokens: Tokens::default(),
        cost_usd: cost,
        partial: false,
    };
    let shown = days(
        &[
            conversation(CLAUDE_A, Some(1.0)),
            conversation(CLAUDE_B, None),
        ],
        0,
    );
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].cost_usd, None);
}

#[test]
fn broken_lines_are_left_out_and_the_others_counted() {
    let place = Place::new();
    let mut text = lines_text(&[claude_answer("msg-1", 1, 2, 3, 4)]);
    text.push_str("{\"type\":\"assistant\",\"message\":{\"id\":\"msg-x\",\"usage\":{\"input_\n");
    text.push_str(
        "{\"type\":\"assistant\",\"message\":{\"id\":\"msg-y\",\"usage\":{\"input_tokens\":-5}}}\n",
    );
    text.push_str("{\"type\":\"assistant\",\"message\":{\"id\":\"msg-z\",\"usage\":\"many\"}}\n");
    text.push_str("{\"type\":\"cost-state\",\"modelUsage\":[1,2]}\n");
    text.push_str("not json at all\n");
    let mut bytes = text.into_bytes();
    bytes.extend_from_slice(b"\xff\xfe\x00 broken bytes\n");
    bytes.extend_from_slice(lines_text(&[claude_answer("msg-2", 10, 20, 30, 40)]).as_bytes());
    let path = place.claude_path(CLAUDE_A);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, bytes).unwrap();
    set_time(&path, 10);

    let mut text = lines_text(&[codex_count(
        "2027-01-15T07:00:00.000Z",
        10,
        4,
        1,
        Value::Null,
    )]);
    text.push_str("{\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":{\"total_token_usage\":7}}}\n");
    text.push_str("{\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"rate_limits\":{\"primary\":{\"used_percent\":\"half\"}}},\"timestamp\":\"2027-01-15T07:01:00Z\"}\n");
    text.push_str("{\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\"");
    write(&place.codex_path(CODEX_A), &text, 20);

    let usage = place.read();
    assert_eq!(
        of(&usage, CLAUDE_A).tokens,
        Tokens {
            input: 11,
            cache_read: 22,
            cache_write: 33,
            output: 44,
        }
    );
    assert_eq!(of(&usage, CODEX_A).tokens.total(), 11);
    assert!(usage.limits.is_empty());
}

/// A line of the given length whose usage is not read, standing for the
/// long messages in a transcript.
fn filler(bytes: usize) -> String {
    let line = json!({"type": "user", "message": {"role": "user", "content": ""}}).to_string();
    let pad = bytes.saturating_sub(line.len() + 1);
    format!(
        "{}\n",
        json!({"type": "user", "message": {"role": "user", "content": "x".repeat(pad)}})
    )
}

#[test]
fn a_file_too_large_is_read_at_its_start_and_end_and_marked_cut() {
    let place = Place::new();
    let limits = Limits {
        max_files: 10,
        head_bytes: 4096,
        tail_bytes: 4096,
    };
    // An answer at the start, one in the middle that is not read, one at
    // the end.
    let mut text = lines_text(&[claude_answer("msg-1", 1, 0, 0, 1)]);
    for _ in 0..40 {
        text.push_str(&filler(1000));
    }
    text.push_str(&lines_text(&[claude_answer("msg-2", 100, 0, 0, 100)]));
    for _ in 0..40 {
        text.push_str(&filler(1000));
    }
    text.push_str(&lines_text(&[claude_answer("msg-3", 10, 0, 0, 10)]));
    write(&place.claude_path(CLAUDE_A), &text, 10);

    // The same, with the running sum at the end: what it says is whole.
    let mut text = String::new();
    for _ in 0..80 {
        text.push_str(&filler(1000));
    }
    text.push_str(&lines_text(&[cost_state(2.0, false)]));
    write(&place.claude_path(CLAUDE_B), &text, 20);

    let usage = read(&place.roots(), limits, &AtomicBool::new(false)).unwrap();
    let cut = of(&usage, CLAUDE_A);
    assert_eq!(cut.tokens.total(), 22);
    assert!(cut.partial);
    let whole = of(&usage, CLAUDE_B);
    assert_eq!(whole.tokens, COST_STATE_TOKENS);
    assert_eq!(whole.cost_usd, Some(2.0));
    assert!(!whole.partial);
    assert_eq!(usage.cut, 1);
}

#[test]
fn a_cost_state_only_at_the_start_of_a_cut_file_is_marked_cut_without_a_cost() {
    let place = Place::new();
    let limits = Limits {
        max_files: 10,
        head_bytes: 4096,
        tail_bytes: 4096,
    };
    let mut text = lines_text(&[cost_state(1.0, false)]);
    for _ in 0..40 {
        text.push_str(&filler(1000));
    }
    write(&place.claude_path(CLAUDE_A), &text, 10);
    let usage = read(&place.roots(), limits, &AtomicBool::new(false)).unwrap();
    let read = of(&usage, CLAUDE_A);
    assert_eq!(read.tokens, COST_STATE_TOKENS);
    assert!(read.partial);
    assert_eq!(read.cost_usd, None);
}

#[test]
fn only_the_newest_files_are_read_and_the_others_counted() {
    let place = Place::new();
    for (n, at) in [(1, 10), (2, 20), (5, 30)] {
        place.claude(
            &format!("0b1c2d3e-0000-4000-8000-00000000000{n}"),
            &[cost_state(1.0, false)],
            at,
        );
    }
    let limits = Limits {
        max_files: 2,
        ..LIMITS
    };
    let usage = read(&place.roots(), limits, &AtomicBool::new(false)).unwrap();
    assert_eq!(usage.conversations.len(), 2);
    assert_eq!(usage.left_out, 1);
    assert_eq!(usage.conversations[0].last_ms, ms(30));
}

#[test]
fn files_that_cannot_be_read_are_counted_and_the_others_read() {
    let place = Place::new();
    place.claude(CLAUDE_A, &[cost_state(1.0, false)], 10);
    let locked = place.claude(CLAUDE_B, &[cost_state(2.0, false)], 20);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let pipe = place.codex_path(CODEX_A);
    fs::create_dir_all(pipe.parent().unwrap()).unwrap();
    let c_path = std::ffi::CString::new(pipe.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);

    let usage = place.read();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o600)).unwrap();
    let ids: Vec<_> = usage
        .conversations
        .iter()
        .map(|c| c.conversation.id())
        .collect();
    assert_eq!(ids, [CLAUDE_A]);
    // The pipe is not a regular file, so it is not taken for a transcript.
    assert_eq!(usage.unreadable, 1);
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let mut files = BTreeMap::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap().flatten() {
            let path = entry.path();
            let meta = entry.metadata().unwrap();
            if meta.is_dir() {
                folders.push(path);
            } else {
                let modified = meta.modified().unwrap();
                files.insert(path.clone(), (fs::read(&path).unwrap(), modified));
            }
        }
    }
    files
}

#[test]
fn the_transcripts_are_only_read() {
    let place = Place::new();
    place.claude(CLAUDE_A, &[claude_user(), cost_state(1.0, false)], 10);
    place.codex(
        CODEX_A,
        &[codex_count(
            "2027-01-15T07:00:00.000Z",
            10,
            0,
            1,
            codex_limits("codex", 1.0, 1.0, BASE),
        )],
        20,
    );
    let before = snapshot(&place.root);
    let _ = place.read();
    assert_eq!(snapshot(&place.root), before);
}

#[test]
fn a_reading_that_is_stopped_gives_nothing() {
    let place = Place::new();
    place.claude(CLAUDE_A, &[cost_state(1.0, false)], 10);
    assert_eq!(read(&place.roots(), LIMITS, &AtomicBool::new(true)), None);
}

#[test]
fn without_folders_nothing_is_read() {
    let usage = read(&Roots::default(), LIMITS, &AtomicBool::new(false)).unwrap();
    assert_eq!(usage, Usage::default());
}

#[test]
fn only_lines_that_may_have_counts_are_taken_apart() {
    let claude = |line: &Value| reads_lines_of(Agent::Claude, line.to_string().as_bytes());
    let codex = |line: &Value| reads_lines_of(Agent::Codex, line.to_string().as_bytes());
    assert!(claude(&claude_answer("msg-1", 1, 1, 1, 1)));
    assert!(claude(&cost_state(1.0, false)));
    assert!(!claude(&claude_user()));
    assert!(codex(&codex_count(
        "2027-01-15T07:00:00.000Z",
        1,
        0,
        1,
        Value::Null
    )));
    assert!(!codex(&codex_message()));
}

#[test]
fn the_limits_are_fixed() {
    assert_eq!(LIMITS.max_files, 500);
    assert_eq!(LIMITS.head_bytes, 128 * 1024);
    assert_eq!(LIMITS.tail_bytes, 256 * 1024);
}
