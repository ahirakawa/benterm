//! The usage of the agents: the command palette opens it; it shows the
//! limits of Codex with when they were written, the tokens of each day
//! and of each conversation of the made-up transcripts, the costs the
//! transcripts have, and what it could not read.

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use benterm_terminal::PtyConfig;
use benterm_ui::answer_copy::TranscriptRoots;
use benterm_ui::session::open_session_window;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{
    BentermWindow, ShowUsage, ShownLimit, ShownUsage, SpawnTerminal, StartedTerminal, bind_keys,
};
use gpui::{TestAppContext, VisualTestContext, WindowHandle};
use serde_json::{Value, json};

const CLAUDE_A: &str = "0b1c2d3e-0000-4000-8000-00000000000a";
const CLAUDE_B: &str = "0b1c2d3e-0000-4000-8000-00000000000b";
const CODEX: &str = "0b1c2d3e-0000-4000-8000-00000000000c";

/// A second since 1970 the files were written about: 2027-01-15 08:00
/// UTC.
const BASE: u64 = 1_800_000_000;

struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("repo")).unwrap();
        Self { _dir: dir, root }
    }

    fn roots(&self) -> TranscriptRoots {
        TranscriptRoots {
            claude: Some(self.root.join("claude")),
            codex: Some(self.root.join("codex")),
        }
    }

    fn claude(&self, id: &str, lines: &[Value], at: u64) {
        let path = self
            .root
            .join("claude/projects/-made-up")
            .join(format!("{id}.jsonl"));
        write(&path, lines, at);
    }

    fn codex(&self, id: &str, lines: &[Value], at: u64) {
        let path = self
            .root
            .join("codex/sessions/2027/01/15")
            .join(format!("rollout-2027-01-15T08-00-00-{id}.jsonl"));
        write(&path, lines, at);
    }

    /// Two conversations of Claude Code with a cost, and one of Codex
    /// with its limits: one window reset long ago, one later than now.
    fn three(&self) {
        self.claude(CLAUDE_A, &[cost_state(1.25, 1000)], 10);
        self.claude(CLAUDE_B, &[cost_state(0.5, 20)], 20);
        self.codex(
            CODEX,
            &[
                json!({"timestamp": "2027-01-15T07:30:00.000Z", "type": "event_msg",
                "payload": {"type": "token_count",
                    "info": {"total_token_usage": {"input_tokens": 1500, "cached_input_tokens": 500,
                        "cache_write_input_tokens": 0, "output_tokens": 34,
                        "reasoning_output_tokens": 0, "total_tokens": 1534}},
                    "rate_limits": {"limit_id": "codex",
                        "primary": {"used_percent": 42.5, "window_minutes": 300,
                            "resets_at": 1_700_000_000u64},
                        "secondary": {"used_percent": 7.0, "window_minutes": 10080,
                            "resets_at": 4_000_000_000u64}}}}),
            ],
            30,
        );
    }
}

fn write(path: &Path, lines: &[Value], at: u64) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    fs::write(path, text).unwrap();
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(BASE + at);
    file.set_modified(time).unwrap();
}

fn cost_state(cost: f64, output: u64) -> Value {
    json!({"type": "cost-state", "totalCostUSD": cost, "hasUnknownModelCost": false,
        "modelUsage": {"model-a": {"inputTokens": 1, "outputTokens": output,
            "cacheReadInputTokens": 0, "cacheCreationInputTokens": 0, "costUSD": cost}}})
}

fn shells(place: &Place) -> SpawnTerminal {
    let root = place.root.clone();
    Rc::new(move |_, theme, directory, size| {
        let mut pty = PtyConfig::command("/bin/sh", ["-i"]);
        pty.cwd = Some(directory.map_or_else(|| root.join("repo"), Path::to_owned));
        pty.size = size;
        pty.env = vec![
            ("PS1".into(), "benterm-test$ ".into()),
            ("ENV".into(), "/dev/null".into()),
            ("HOME".into(), root.clone().into()),
        ];
        StartedTerminal::spawn(pty, theme)
    })
}

struct Harness {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
}

impl Harness {
    fn open(place: &Place, cx: &mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let spawn = shells(place);
        let window = cx
            .update(|cx| open_session_window(spawn, ConfigFeed::defaults(), None, cx))
            .unwrap();
        let mut h = Self {
            window,
            cx: VisualTestContext::from_window(window.into(), cx),
        };
        h.cx.update(|window, _| window.activate_window());
        let roots = place.roots();
        h.window
            .update(&mut h.cx, |root, _, _| root.set_transcript_roots(roots))
            .unwrap();
        h.cx.run_until_parked();
        h
    }

    fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.cx.run_until_parked();
            if done(self) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting until {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn is_open(&mut self) -> bool {
        self.window
            .update(&mut self.cx, |root, _, _| root.usage().is_some())
            .unwrap()
    }

    fn show(&mut self) {
        self.cx.dispatch_action(ShowUsage);
        self.wait_loaded();
    }

    fn wait_loaded(&mut self) {
        self.wait_until("the transcripts are read", |h| {
            h.window
                .update(&mut h.cx, |root, _, cx| {
                    !root.usage().expect("it is open").read(cx).is_loading()
                })
                .unwrap()
        });
    }

    fn shown(
        &mut self,
    ) -> (
        Vec<ShownLimit>,
        Vec<ShownUsage>,
        Vec<ShownUsage>,
        Vec<String>,
    ) {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                let view = root.usage().expect("it is open");
                let view = view.read(cx);
                (
                    view.limits_shown(),
                    view.days_shown(),
                    view.conversations_shown(),
                    view.notes(),
                )
            })
            .unwrap()
    }
}

#[gpui::test]
fn the_usage_is_shown_by_limit_day_and_conversation(cx: &mut TestAppContext) {
    let place = Place::new();
    place.three();
    let mut h = Harness::open(&place, cx);
    h.show();
    let (limits, days, conversations, notes) = h.shown();

    assert_eq!(limits.len(), 1);
    let limit = &limits[0];
    assert_eq!(limit.name, "Codex codex");
    assert_eq!(limit.used, "5 時間 42.5% · 7 日 7%");
    // When the numbers were written, as the clock of the user shows it.
    assert!(limit.note.contains("2027-01-1"), "{limit:?}");
    assert!(limit.note.contains("の記録です"), "{limit:?}");
    // The window of five hours reset long ago.
    assert!(
        limit.note.contains("5 時間の枠は") && limit.note.contains("を過ぎています"),
        "{limit:?}"
    );
    assert!(limit.note.contains("7 日の枠は"), "{limit:?}");

    // Of one day at most, whatever the clock of the machine.
    let agents: Vec<_> = days.iter().map(|d| d.agent.as_str()).collect();
    assert_eq!(agents, ["Claude Code", "Codex"]);
    let claude = &days[0];
    assert_eq!(claude.tokens, "1,022");
    assert_eq!(claude.cost.as_deref(), Some("$1.75"));
    assert!(claude.detail.contains("Output 1,020"), "{claude:?}");
    assert!(claude.when.contains("会話 2 件"), "{claude:?}");
    assert_eq!(days[1].tokens, "1,534");
    assert_eq!(days[1].cost, None);

    let ids: Vec<_> = conversations.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, [CODEX, CLAUDE_B, CLAUDE_A]);
    assert_eq!(conversations[0].agent, "Codex");
    assert_eq!(
        conversations[0].detail,
        "Input 1,000 · Cache Read 500 · Cache Write 0 · Output 34"
    );
    assert_eq!(conversations[2].cost.as_deref(), Some("$1.25"));
    assert!(
        conversations[2].when.starts_with("2027-01-1"),
        "{:?}",
        conversations[2]
    );

    assert!(
        notes
            .iter()
            .any(|n| n.contains("Claude Code") && n.contains("枠")),
        "{notes:?}"
    );
    assert!(notes.iter().any(|n| n.contains("Antigravity")), "{notes:?}");
    assert!(
        !notes.iter().any(|n| n.contains("読んでいません")),
        "{notes:?}"
    );
}

#[gpui::test]
fn the_command_palette_opens_the_usage_and_escape_closes_it(cx: &mut TestAppContext) {
    let place = Place::new();
    place.three();
    let mut h = Harness::open(&place, cx);
    h.keys("cmd-k");
    h.cx.simulate_input("show usage");
    h.keys("enter");
    assert!(h.is_open());
    h.wait_loaded();
    h.keys("escape");
    assert!(!h.is_open());
}

#[gpui::test]
fn without_transcripts_it_says_so(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut h = Harness::open(&place, cx);
    h.show();
    let (limits, days, conversations, notes) = h.shown();
    assert!(limits.is_empty() && days.is_empty() && conversations.is_empty());
    assert!(
        notes.iter().any(|n| n.contains("使用量の記録がありません")),
        "{notes:?}"
    );
}
