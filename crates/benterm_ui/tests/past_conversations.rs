//! The list of past conversations: the command palette opens it; it
//! lists the conversations of the made-up transcripts with their folder,
//! agent, time and first prompt, finds them by title and content, narrows
//! them to the repository of the pane, and takes the one chosen up again
//! in a new tab.
//!
//! The agents here are scripts named `claude` and `codex` early on the
//! shells' PATH, which write where they ran and with what.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use benterm_terminal::PtyConfig;
use benterm_ui::answer_copy::TranscriptRoots;
use benterm_ui::session::open_session_window;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{
    BentermWindow, ShowPastConversations, ShownConversation, SpawnTerminal, StartedTerminal,
    ToggleRepositoryFilter, bind_keys,
};
use gpui::{TestAppContext, VisualTestContext, WindowHandle};
use serde_json::{Value, json};

const PROMPT: &str = "benterm-test$ ";

const IN_REPO: &str = "0b1c2d3e-0000-4000-8000-00000000000a";
const ELSEWHERE: &str = "0b1c2d3e-0000-4000-8000-00000000000b";
const CODEX: &str = "0b1c2d3e-0000-4000-8000-00000000000c";

/// A temporary folder with `repo`, a git checkout the pane starts in,
/// `other` for a conversation elsewhere, `bin` for the agents, and the
/// made-up transcripts.
struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for name in ["repo/.git", "repo/sub", "other", "bin"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        for agent in ["claude", "codex"] {
            let path = root.join("bin").join(agent);
            let script = format!(
                "#!/bin/sh\n{{ pwd; for a in \"$@\"; do echo \"$a\"; done; }} > '{}'\n",
                root.join(format!("{agent}-ran")).display()
            );
            fs::write(&path, script).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        Self { _dir: dir, root }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn roots(&self) -> TranscriptRoots {
        TranscriptRoots {
            claude: Some(self.path("claude")),
            codex: Some(self.path("codex")),
        }
    }

    fn claude(&self, id: &str, lines: &[Value], at: u64) {
        let path = self
            .path("claude/projects/-made-up")
            .join(format!("{id}.jsonl"));
        write(&path, lines, at);
    }

    fn codex(&self, id: &str, lines: &[Value], at: u64) {
        let path = self
            .path("codex/sessions/2026/12/20")
            .join(format!("rollout-2026-12-20T10-00-00-{id}.jsonl"));
        write(&path, lines, at);
    }

    /// Three conversations: one of Claude Code in the checkout, one in
    /// the other folder, and the newest, of Codex, in the other folder.
    fn three(&self) {
        let (repo, other) = (self.folder("repo/sub"), self.folder("other"));
        self.claude(
            IN_REPO,
            &[
                claude_user(&repo, "設定の画面を直してほしい"),
                claude_answer(&repo, "余白を詰めました。"),
                json!({"type": "ai-title", "aiTitle": "Fix the settings screen"}),
            ],
            10,
        );
        self.claude(
            ELSEWHERE,
            &[claude_user(
                &other,
                "Write the release notes\nfor the next version",
            )],
            20,
        );
        self.codex(
            CODEX,
            &[
                json!({"type": "session_meta", "payload": {"id": CODEX, "cwd": other}}),
                json!({"type": "response_item", "payload": {"type": "message", "role": "user",
                    "content": [{"type": "input_text", "text": "Add a flag for the dry run"}]}}),
            ],
            30,
        );
    }

    fn folder(&self, name: &str) -> String {
        self.path(name).to_str().unwrap().to_owned()
    }

    /// What the agent `agent` wrote when it ran: its folder and its
    /// arguments, one a line.
    fn ran(&self, agent: &str) -> Option<String> {
        fs::read_to_string(self.path(&format!("{agent}-ran"))).ok()
    }
}

fn write(path: &Path, lines: &[Value], at: u64) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    fs::write(path, text).unwrap();
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + at);
    file.set_modified(time).unwrap();
}

fn claude_user(cwd: &str, text: &str) -> Value {
    json!({"type": "user", "cwd": cwd, "message": {"role": "user", "content": text}})
}

fn claude_answer(cwd: &str, text: &str) -> Value {
    json!({"type": "assistant", "cwd": cwd,
        "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}})
}

/// Starts an interactive shell with the place's `bin` first on its PATH,
/// in the directory it is given, or in the checkout without one.
fn shells(place: &Place) -> SpawnTerminal {
    let root = place.root.clone();
    let path = format!(
        "{}:{}",
        root.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    Rc::new(move |_, theme, directory, size| {
        let mut pty = PtyConfig::command("/bin/sh", ["-i"]);
        pty.cwd = Some(directory.map_or_else(|| root.join("repo"), Path::to_owned));
        pty.size = size;
        pty.env = vec![
            ("PATH".into(), path.clone().into()),
            ("PS1".into(), PROMPT.into()),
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
        let repo = place.path("repo");
        h.wait_until("the shell is in the checkout", |h| {
            h.window
                .update(&mut h.cx, |root, _, cx| {
                    root.terminal(cx).read(cx).working_directory()
                })
                .unwrap()
                .is_some_and(|directory| directory == repo)
        });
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
            .update(&mut self.cx, |root, _, _| {
                root.past_conversations().is_some()
            })
            .unwrap()
    }

    /// Opens the list and waits until the transcripts are read.
    fn show(&mut self) {
        self.cx.dispatch_action(ShowPastConversations);
        self.wait_loaded();
    }

    fn wait_loaded(&mut self) {
        self.wait_until("the transcripts are read", |h| {
            h.window
                .update(&mut h.cx, |root, _, cx| {
                    let list = root.past_conversations().expect("the list is open");
                    !list.read(cx).is_loading()
                })
                .unwrap()
        });
    }

    fn shown(&mut self) -> Vec<ShownConversation> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.past_conversations()
                    .expect("the list is open")
                    .read(cx)
                    .shown()
            })
            .unwrap()
    }

    fn ids(&mut self) -> Vec<String> {
        self.shown().into_iter().map(|shown| shown.id).collect()
    }

    fn message(&mut self) -> Option<String> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.past_conversations()
                    .expect("the list is open")
                    .read(cx)
                    .message()
            })
            .unwrap()
    }

    fn only_this_repository(&mut self) -> Option<bool> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.past_conversations()
                    .expect("the list is open")
                    .read(cx)
                    .only_this_repository()
            })
            .unwrap()
    }

    fn tab_count(&mut self) -> usize {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.tabs().read(cx).tabs().len()
            })
            .unwrap()
    }
}

#[gpui::test]
fn the_conversations_are_listed_with_folder_agent_time_and_first_prompt(cx: &mut TestAppContext) {
    let place = Place::new();
    place.three();
    let mut h = Harness::open(&place, cx);
    h.show();
    let shown = h.shown();
    assert_eq!(
        shown.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        [CODEX, ELSEWHERE, IN_REPO]
    );
    let codex = &shown[0];
    assert_eq!(codex.agent, "Codex");
    assert_eq!(codex.title, "Add a flag for the dry run");
    assert_eq!(codex.prompt, None);
    assert!(codex.folder.ends_with("/other"), "{codex:?}");
    assert!(codex.time.starts_with("2027-01-15 "), "{codex:?}");

    let elsewhere = &shown[1];
    assert_eq!(elsewhere.agent, "Claude Code");
    // A prompt is shown on one line.
    assert_eq!(
        elsewhere.title,
        "Write the release notes for the next version"
    );

    let in_repo = &shown[2];
    assert_eq!(in_repo.title, "Fix the settings screen");
    assert_eq!(in_repo.prompt.as_deref(), Some("設定の画面を直してほしい"));
    assert!(in_repo.folder.ends_with("/repo/sub"), "{in_repo:?}");
    assert_eq!(h.message(), None);
}

#[gpui::test]
fn the_command_palette_opens_the_list_and_escape_closes_it(cx: &mut TestAppContext) {
    let place = Place::new();
    place.three();
    let mut h = Harness::open(&place, cx);
    h.keys("cmd-k");
    h.cx.simulate_input("past conversations");
    h.keys("enter");
    assert!(h.is_open());
    h.wait_loaded();
    h.keys("escape");
    assert!(!h.is_open());
}

#[gpui::test]
fn what_is_typed_finds_conversations_by_title_and_content(cx: &mut TestAppContext) {
    let place = Place::new();
    place.three();
    let mut h = Harness::open(&place, cx);
    h.show();
    h.cx.simulate_input("SETTINGS");
    h.cx.run_until_parked();
    assert_eq!(h.ids(), [IN_REPO]);
    h.keys("backspace backspace backspace backspace backspace backspace backspace backspace");
    h.cx.simulate_input("余白");
    h.cx.run_until_parked();
    assert_eq!(h.ids(), [IN_REPO]);
    h.cx.simulate_input(" nothing-like-this");
    h.cx.run_until_parked();
    assert!(h.ids().is_empty());
    assert_eq!(h.message().as_deref(), Some("見つかりません"));
}

#[gpui::test]
fn the_list_narrows_to_the_repository_of_the_pane(cx: &mut TestAppContext) {
    let place = Place::new();
    place.three();
    let mut h = Harness::open(&place, cx);
    h.show();
    assert_eq!(h.only_this_repository(), Some(false));
    h.cx.dispatch_action(ToggleRepositoryFilter);
    h.cx.run_until_parked();
    assert_eq!(h.only_this_repository(), Some(true));
    assert_eq!(h.ids(), [IN_REPO]);
    h.cx.simulate_input("release");
    h.cx.run_until_parked();
    assert!(h.ids().is_empty());
    h.cx.dispatch_action(ToggleRepositoryFilter);
    h.cx.run_until_parked();
    assert_eq!(h.ids(), [ELSEWHERE]);
}

#[gpui::test]
fn choosing_a_conversation_takes_it_up_again_in_a_new_tab(cx: &mut TestAppContext) {
    let place = Place::new();
    place.three();
    let mut h = Harness::open(&place, cx);
    assert_eq!(h.tab_count(), 1);
    h.show();
    // The second row.
    h.keys("down enter");
    assert!(!h.is_open());
    assert_eq!(h.tab_count(), 2);
    h.wait_until("claude has run", |_| place.ran("claude").is_some());
    let expected = format!("{}\n--resume\n{ELSEWHERE}\n", place.folder("other"));
    h.wait_until("claude has written all", |_| {
        place.ran("claude").as_deref() == Some(expected.as_str())
    });

    h.show();
    h.keys("enter");
    let expected = format!("{}\nresume\n{CODEX}\n", place.folder("other"));
    h.wait_until("codex has run", |_| {
        place.ran("codex").as_deref() == Some(expected.as_str())
    });
    assert_eq!(h.tab_count(), 3);
}

#[gpui::test]
fn a_conversation_whose_folder_is_gone_is_not_taken_up(cx: &mut TestAppContext) {
    let place = Place::new();
    place.claude(
        ELSEWHERE,
        &[claude_user(&place.folder("gone"), "an old prompt")],
        1,
    );
    let mut h = Harness::open(&place, cx);
    h.show();
    h.keys("enter");
    assert!(h.is_open());
    assert_eq!(h.tab_count(), 1);
    let message = h.message().unwrap();
    assert!(message.contains("フォルダー"), "{message}");
}

#[gpui::test]
fn control_characters_of_a_transcript_are_not_shown(cx: &mut TestAppContext) {
    let place = Place::new();
    place.claude(
        IN_REPO,
        &[claude_user(
            &place.folder("repo"),
            "red \u{1b}[31mtext\u{7}\u{202e} here",
        )],
        1,
    );
    let mut h = Harness::open(&place, cx);
    h.show();
    let shown = h.shown();
    assert_eq!(shown[0].title, "red [31mtext here");
}

#[gpui::test]
fn without_transcripts_the_list_says_where_they_are_read_from(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut h = Harness::open(&place, cx);
    h.show();
    assert!(h.shown().is_empty());
    let message = h.message().unwrap();
    assert!(message.contains("Claude Code"), "{message}");
    assert!(message.contains("Codex"), "{message}");
}
