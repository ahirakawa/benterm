//! Copying part of an agent's answer copies the answer as the agent
//! wrote it, without the line breaks and the indentation the agent
//! wrapped it with on the screen.
//!
//! The agent is a script named `claude` early on the shell's PATH that
//! prints a made-up Claude Code screen; the test reports its hook to the
//! pane itself and writes the conversation's transcript.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use benterm_agent::{AgentState, HookEvent};
use benterm_terminal::PtyConfig;
use benterm_ui::answer_copy::TranscriptRoots;
use benterm_ui::session::open_session_window;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::theme::Theme;
use benterm_ui::{BentermWindow, SpawnTerminal, StartedTerminal, TerminalView, bind_keys};
use gpui::{
    ClipboardItem, Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext,
    VisualTestContext, WindowHandle, point, px,
};

const TIMEOUT: Duration = Duration::from_secs(10);
const PROMPT: &str = "$ ";
const UNTOUCHED: &str = "<nothing copied>";
const CONVERSATION: &str = "0b1c-copy";

/// A made-up Claude Code screen with an answer of two paragraphs, the
/// first wrapped at the pane's width and indented.
const CLAUDE_SCREEN: &[&str] = &[
    "* Welcome to Claude Code",
    "",
    "> tell me",
    "",
    "⏺ The copy now looks the selection up in the",
    "  transcript and copies the original text.",
    "",
    "  Second paragraph here.",
    "",
    "❯ ",
    "  ? for shortcuts",
];

/// The answer as the transcript records it.
const ANSWER: &str = "The copy now looks the selection up in the transcript and copies the original text.\n\nSecond paragraph here.";

struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::create_dir(root.join("bin")).unwrap();
        let screen = CLAUDE_SCREEN.join("\\r\\n");
        let path = root.join("bin").join("claude");
        let script =
            format!("#!/bin/sh\nstty -echo\nprintf '\\033[H\\033[2J{screen}'\nsleep 100\n");
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        Self { _dir: dir, root }
    }

    /// Where Claude Code's settings are, with the transcript of the
    /// conversation in a project's folder.
    fn claude_root(&self) -> PathBuf {
        self.root.join("claude-config")
    }

    fn write_transcript(&self) {
        let project = self.claude_root().join("projects").join("-a-project");
        fs::create_dir_all(&project).unwrap();
        let lines = [
            serde_json::json!({
                "type": "user", "uuid": "u1", "promptId": "p1",
                "message": {"role": "user", "content": "tell me"},
            }),
            serde_json::json!({
                "type": "assistant", "uuid": "a1",
                "message": {"role": "assistant", "content": [{"type": "text", "text": ANSWER}]},
            }),
        ];
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        fs::write(project.join(format!("{CONVERSATION}.jsonl")), text).unwrap();
    }
}

fn shells(root: &Path) -> SpawnTerminal {
    let root = root.to_path_buf();
    let path = format!(
        "{}:{}",
        root.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    Rc::new(move |_, theme, _, size| {
        let mut pty = PtyConfig::command("/bin/sh", ["-i"]);
        pty.cwd = Some(root.clone());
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

struct App {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
}

impl App {
    fn open(place: &Place, cx: &mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let file = place.root.join("state").join("session.json");
        let window = cx
            .update(|cx| {
                open_session_window(shells(&place.root), ConfigFeed::defaults(), Some(&file), cx)
            })
            .unwrap();
        let mut app = Self {
            window,
            cx: VisualTestContext::from_window(window.into(), cx),
        };
        app.cx.update(|window, _| window.activate_window());
        let roots = TranscriptRoots {
            claude: Some(place.claude_root()),
            codex: Some(place.root.join("codex-home")),
        };
        let terminal = app.terminal();
        terminal.update(&mut app.cx, |view, _| view.set_transcript_roots(roots));
        app.wait_until("the shell prompts", |app| app.text().contains("$"));
        app
    }

    fn terminal(&mut self) -> Entity<TerminalView> {
        self.window
            .read_with(&self.cx, |root, cx| root.terminal(cx))
            .unwrap()
    }

    fn text(&mut self) -> String {
        let terminal = self.terminal();
        terminal.read_with(&self.cx, |view, _| view.text(None))
    }

    fn pass_time(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        std::thread::sleep(Duration::from_millis(25));
        self.cx.executor().advance_clock(Duration::from_millis(25));
        self.cx.run_until_parked();
    }

    fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.pass_time();
        }
    }

    fn type_line(&mut self, line: &str) {
        let terminal = self.terminal();
        let typed = terminal.read_with(&self.cx, |view, _| view.send_text(&format!("{line}\r")));
        assert!(typed);
    }

    fn hook(&mut self, name: &str) {
        let event = HookEvent::new("claude", name).with_session(CONVERSATION);
        let terminal = self.terminal();
        terminal.update(&mut self.cx, |view, cx| view.report_hook(&event, cx));
    }

    /// A point in the left half of `col` on the `row`th row of the pane.
    /// A drag from the very middle may start on the right side of the
    /// cell, which leaves the cell out, as the pane's place rounds.
    fn cell(&mut self, row: usize, col: usize) -> Point<Pixels> {
        self.pass_time();
        let grid = self
            .window
            .update(&mut self.cx, |root, _, cx| root.grid(cx))
            .unwrap();
        let pane = grid.read_with(&self.cx, |grid, _| grid.pane_bounds()[0].1);
        let cell = self
            .terminal()
            .read_with(&self.cx, |view, _| view.cell_size());
        let padding = px(Theme::default().terminal.padding);
        pane.origin
            + point(
                padding + cell.width * (col as f32 + 0.25),
                padding + cell.height * (row as f32 + 0.5),
            )
    }

    fn drag(&mut self, from: (usize, usize), to: (usize, usize)) {
        let (from, to) = (self.cell(from.0, from.1), self.cell(to.0, to.1));
        let none = Modifiers::none();
        self.cx.simulate_mouse_down(from, MouseButton::Left, none);
        self.cx
            .simulate_mouse_move(to, Some(MouseButton::Left), none);
        self.cx.simulate_mouse_up(to, MouseButton::Left, none);
    }

    /// Presses `keys` and returns what is on the clipboard then.
    fn copy_with(&mut self, keys: &str) -> String {
        self.cx
            .write_to_clipboard(ClipboardItem::new_string(UNTOUCHED.into()));
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
        self.cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default()
    }
}

#[gpui::test]
fn cmd_c_copies_an_answer_as_the_agent_wrote_it(cx: &mut TestAppContext) {
    let place = Place::new();
    place.write_transcript();
    let mut app = App::open(&place, cx);
    app.type_line("claude");
    let terminal = app.terminal();
    app.wait_until("the agent's screen", |app| {
        let status = terminal.read_with(&app.cx, |view, _| view.agent_status());
        status.agent == Some("claude")
            && matches!(status.state, AgentState::Done | AgentState::Waiting(_))
    });
    let shown = "⏺ The copy now looks the selection up in the\n  transcript and copies the original text.\n\n  Second paragraph here.";

    // Until a hook names the conversation, the transcript is unknown and
    // the copy is the screen's.
    app.drag((4, 0), (7, 30));
    assert_eq!(app.copy_with("cmd-c"), shown);

    app.hook("UserPromptSubmit");
    app.hook("Stop");
    // Across the paragraphs, the break between them stays.
    app.drag((4, 0), (7, 30));
    assert_eq!(app.copy_with("cmd-c"), ANSWER);
    // One paragraph is one line.
    app.drag((4, 0), (5, 50));
    assert_eq!(
        app.copy_with("cmd-c"),
        "The copy now looks the selection up in the transcript and copies the original text."
    );

    // Copy mode copies through the same selection: from the cursor at
    // the footer, up to the answer, two whole lines, and Enter.
    let copied = app.copy_with("escape cmd-shift-c k k k k k k shift-v j enter");
    assert_eq!(
        copied,
        "The copy now looks the selection up in the transcript and copies the original text."
    );
}

#[gpui::test]
fn a_shell_copies_what_it_shows(cx: &mut TestAppContext) {
    let place = Place::new();
    place.write_transcript();
    let mut app = App::open(&place, cx);
    app.type_line("clear; printf 'The copy now looks the selection up in the\\n  transcript and copies the original text.\\n'");
    app.wait_until("the text", |app| app.text().contains("original text."));
    app.drag((0, 0), (1, 50));
    assert_eq!(
        app.copy_with("cmd-c"),
        "The copy now looks the selection up in the\n  transcript and copies the original text."
    );
}
