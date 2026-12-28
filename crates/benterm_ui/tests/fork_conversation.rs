//! Forking a conversation: from a row of the list of past conversations,
//! and from a pane whose agent's hooks named its conversation, by the
//! pane's menu and by the command palette. A fork opens a new tab in the
//! conversation's folder and types the agent's fork command there, and
//! leaves the transcript of the conversation as it was.
//!
//! The agents here are scripts named `claude` and `codex` early on the
//! shells' PATH, which write where they ran and with what.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use benterm_agent::HookEvent;
use benterm_terminal::PtyConfig;
use benterm_ui::answer_copy::TranscriptRoots;
use benterm_ui::session::open_session_window;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{
    BentermWindow, ForkConversation, ShowPastConversations, ShownConversation, SpawnTerminal,
    StartedTerminal, bind_keys,
};
use gpui::{
    Bounds, Modifiers, MouseButton, Pixels, TestAppContext, VisualTestContext, WindowHandle,
};
use serde_json::{Value, json};

const PROMPT: &str = "benterm-test$ ";

const CLAUDE: &str = "0b1c2d3e-0000-4000-8000-00000000000a";
const CODEX: &str = "0b1c2d3e-0000-4000-8000-00000000000c";

/// A temporary folder with `repo`, a git checkout the pane starts in,
/// `other` for conversations elsewhere, `bin` for the agents, and the
/// made-up transcripts.
struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for name in ["repo/.git", "other", "bin"] {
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

    fn folder(&self, name: &str) -> String {
        self.path(name).to_str().unwrap().to_owned()
    }

    fn roots(&self) -> TranscriptRoots {
        TranscriptRoots {
            claude: Some(self.path("claude")),
            codex: Some(self.path("codex")),
        }
    }

    /// Writes a transcript of Claude Code named `id`, and returns its path.
    fn claude(&self, id: &str, folder: &str, at: u64) -> PathBuf {
        let path = self
            .path("claude/projects/-made-up")
            .join(format!("{id}.jsonl"));
        let line = json!({"type": "user", "cwd": folder,
            "message": {"role": "user", "content": "Write the release notes"}});
        write(&path, &[line], at);
        path
    }

    fn codex(&self, id: &str, folder: &str, at: u64) -> PathBuf {
        let path = self
            .path("codex/sessions/2026/12/20")
            .join(format!("rollout-2026-12-20T10-00-00-{id}.jsonl"));
        write(
            &path,
            &[
                json!({"type": "session_meta", "payload": {"id": id, "cwd": folder}}),
                json!({"type": "response_item", "payload": {"type": "message", "role": "user",
                    "content": [{"type": "input_text", "text": "Add a flag for the dry run"}]}}),
            ],
            at,
        );
        path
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

/// The content and the time of change of the file at `path`.
fn state_of(path: &Path) -> (Vec<u8>, SystemTime) {
    let content = fs::read(path).unwrap();
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    (content, modified)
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

    fn draw(&mut self) {
        self.cx.run_until_parked();
        let _ = self
            .window
            .update(&mut self.cx, |_, window, _| window.refresh());
        self.cx.run_until_parked();
    }

    fn bounds_of(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        self.draw();
        let selector: &'static str = selector.to_owned().leak();
        self.cx.debug_bounds(selector)
    }

    fn click(&mut self, selector: &str, button: MouseButton) {
        let at = self
            .bounds_of(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"))
            .center();
        self.cx.simulate_mouse_down(at, button, Modifiers::none());
        self.cx.simulate_mouse_up(at, button, Modifiers::none());
        self.draw();
    }

    /// Opens the list and waits until the transcripts are read.
    fn show(&mut self) {
        self.cx.dispatch_action(ShowPastConversations);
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

    fn tab_count(&mut self) -> usize {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.tabs().read(cx).tabs().len()
            })
            .unwrap()
    }

    fn pane(&mut self) -> u64 {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.grid(cx).read(cx).focused().get()
            })
            .unwrap()
    }

    /// Reports a hook event of `agent`'s session `session` to the focused
    /// pane, as the agent's hooks do.
    fn hook(&mut self, agent: &str, session: &str, name: &str) {
        let event = HookEvent::new(agent, name).with_session(session);
        self.window
            .update(&mut self.cx, |root, _, cx| {
                let view = root.terminal(cx);
                view.update(cx, |view, cx| view.report_hook(&event, cx));
            })
            .unwrap();
        self.cx.run_until_parked();
    }

    /// The names of the items of the menu of the header of the focused
    /// pane, which a right click on it opens and Escape closes again.
    fn header_menu(&mut self) -> Vec<String> {
        let pane = self.pane();
        self.click(&format!("pane-header-{pane}"), MouseButton::Right);
        let names = self.menu_names();
        self.keys("escape");
        names
    }

    fn menu_names(&mut self) -> Vec<String> {
        let menu = self
            .window
            .update(&mut self.cx, |root, _, _| root.context_menu())
            .unwrap()
            .expect("the menu is open");
        menu.read_with(&self.cx, |menu, _| {
            menu.items().iter().map(|item| item.name.clone()).collect()
        })
    }

    /// The names of the commands the palette lists for `query`. The
    /// palette is closed again.
    fn palette(&mut self, query: &str) -> Vec<String> {
        self.keys("cmd-k");
        self.cx.simulate_input(query);
        self.cx.run_until_parked();
        let names = self
            .window
            .update(&mut self.cx, |root, _, cx| {
                let palette = root.command_palette().expect("the palette is open");
                palette
                    .read(cx)
                    .shown(cx)
                    .into_iter()
                    .map(|command| command.name)
                    .collect()
            })
            .unwrap();
        self.keys("escape");
        names
    }

    fn fork_notice(&mut self) -> Option<String> {
        self.window
            .update(&mut self.cx, |root, _, _| root.shown_fork_notice())
            .unwrap()
    }
}

const FORK: &str = "Fork Conversation";

#[gpui::test]
fn a_claude_conversation_forked_from_the_list_types_its_fork_command_in_a_new_tab(
    cx: &mut TestAppContext,
) {
    let place = Place::new();
    let transcript = place.claude(CLAUDE, &place.folder("other"), 10);
    let before = state_of(&transcript);
    let mut h = Harness::open(&place, cx);
    h.show();
    assert!(h.shown()[0].fork, "{:?}", h.shown());
    h.keys("cmd-enter");
    assert!(h.past_conversations_closed());
    assert_eq!(h.tab_count(), 2);
    let expected = format!(
        "{}\n--resume\n{CLAUDE}\n--fork-session\n",
        place.folder("other")
    );
    h.wait_until("claude has written all", |_| {
        place.ran("claude").as_deref() == Some(expected.as_str())
    });
    assert_eq!(state_of(&transcript), before);
    // No pane has the conversation, so no two agents write the same files.
    assert_eq!(h.fork_notice(), None);
}

#[gpui::test]
fn a_codex_conversation_forked_by_the_button_of_its_row_types_codex_fork(cx: &mut TestAppContext) {
    let place = Place::new();
    let transcript = place.codex(CODEX, &place.folder("other"), 10);
    let before = state_of(&transcript);
    let mut h = Harness::open(&place, cx);
    h.show();
    h.click("past-conversation-fork-0", MouseButton::Left);
    assert_eq!(h.tab_count(), 2);
    let expected = format!("{}\nfork\n{CODEX}\n", place.folder("other"));
    h.wait_until("codex has written all", |_| {
        place.ran("codex").as_deref() == Some(expected.as_str())
    });
    assert_eq!(state_of(&transcript), before);
}

#[gpui::test]
fn a_record_whose_id_has_a_space_or_a_semicolon_gives_no_fork(cx: &mut TestAppContext) {
    let place = Place::new();
    let other = place.folder("other");
    place.claude("abc def", &other, 10);
    place.claude("abc;touch made", &other, 20);
    let mut h = Harness::open(&place, cx);
    h.show();
    assert!(h.shown().is_empty(), "{:?}", h.shown());
    h.cx.dispatch_action(ForkConversation);
    h.cx.run_until_parked();
    assert_eq!(h.tab_count(), 1);

    // Nor from a hook that names such a conversation.
    h.keys("escape");
    h.hook("claude", "abc;touch made", "SessionStart");
    assert!(!h.header_menu().contains(&FORK.to_owned()));
    assert!(
        !h.palette("fork conversation")
            .contains(&format!("Past Conversations: {FORK}"))
    );
    h.cx.dispatch_action(ForkConversation);
    h.cx.run_until_parked();
    assert_eq!(h.tab_count(), 1);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(place.ran("claude"), None);
    assert!(!place.path("other/made").exists());
}

#[gpui::test]
fn the_conversation_of_a_pane_forks_from_the_menu_of_its_header(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut h = Harness::open(&place, cx);
    assert!(!h.header_menu().contains(&FORK.to_owned()));
    h.hook("claude", CLAUDE, "SessionStart");
    let pane = h.pane();
    h.click(&format!("pane-header-{pane}"), MouseButton::Right);
    let names = h.menu_names();
    let index = names
        .iter()
        .position(|name| name == FORK)
        .unwrap_or_else(|| panic!("no {FORK} in {names:?}"));
    h.click(&format!("context-menu-item-{index}"), MouseButton::Left);
    assert_eq!(h.tab_count(), 2);
    let expected = format!(
        "{}\n--resume\n{CLAUDE}\n--fork-session\n",
        place.folder("repo")
    );
    h.wait_until("claude has written all", |_| {
        place.ran("claude").as_deref() == Some(expected.as_str())
    });
    // The fork works in the same checkout as the pane it came from.
    let notice = h.fork_notice().expect("the bar tells of the same worktree");
    assert!(notice.contains("worktree"), "{notice}");
    assert!(!notice.contains('\n'), "{notice}");
}

#[gpui::test]
fn the_conversation_of_a_pane_forks_from_the_command_palette(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut h = Harness::open(&place, cx);
    h.hook("codex", CODEX, "SessionStart");
    let command = format!("Past Conversations: {FORK}");
    assert!(h.palette("fork conversation").contains(&command));
    h.keys("cmd-k");
    h.cx.simulate_input("fork conversation");
    h.keys("enter");
    assert_eq!(h.tab_count(), 2);
    let expected = format!("{}\nfork\n{CODEX}\n", place.folder("repo"));
    h.wait_until("codex has written all", |_| {
        place.ran("codex").as_deref() == Some(expected.as_str())
    });
}

#[gpui::test]
fn an_antigravity_conversation_gives_no_fork(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut h = Harness::open(&place, cx);
    h.hook("antigravity", CODEX, "SessionStart");
    let has_conversation = h
        .window
        .update(&mut h.cx, |root, _, cx| {
            root.terminal(cx).read(cx).conversation().is_some()
        })
        .unwrap();
    assert!(has_conversation, "the hook named the conversation");
    assert!(!h.header_menu().contains(&FORK.to_owned()));
    assert!(
        !h.palette("fork conversation")
            .contains(&format!("Past Conversations: {FORK}"))
    );
    h.cx.dispatch_action(ForkConversation);
    h.cx.run_until_parked();
    assert_eq!(h.tab_count(), 1);
}

impl Harness {
    fn past_conversations_closed(&mut self) -> bool {
        self.window
            .update(&mut self.cx, |root, _, _| {
                root.past_conversations().is_none()
            })
            .unwrap()
    }
}
