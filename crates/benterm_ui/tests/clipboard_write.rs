//! A program writes to the clipboard with OSC 52: the pane asks first,
//! or writes at once, as `terminal.clipboard_write` says.

use std::time::{Duration, Instant};

use benterm_core::clipboard::Answer;
use benterm_layout::PaneId;
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{
    BentermWindow, PaneGrid, SplitRight, TerminalView, bind_keys, open_terminal_window,
};
use gpui::{ClipboardItem, Entity, TestAppContext, VisualTestContext, WindowHandle};

/// `printf` for OSC 52 with "secret\ttext", as base64.
const WRITE: &str = r"\033]52;c;c2VjcmV0CXRleHQ=\007";

/// A program that waits for a line, then writes to the clipboard and
/// prints `DONE`, and waits again.
fn writing_after_a_line() -> PtyConfig {
    let script = format!("printf READY; read line; printf '{WRITE}DONE'; sleep 100");
    PtyConfig::command("/bin/sh", ["-c", script.as_str()])
}

struct Harness {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
}

impl Harness {
    fn open(config: &str, cx: &mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let feed = ConfigFeed::new(benterm_config::load(config));
        let window = cx
            .update(|cx| open_terminal_window(writing_after_a_line(), feed, cx))
            .unwrap();
        let mut harness = Self {
            window,
            cx: VisualTestContext::from_window(window.into(), cx),
        };
        harness.cx.update(|window, _| window.activate_window());
        harness.cx.run_until_parked();
        let first = harness.focused();
        harness.wait_for_text(&first, "READY");
        harness
            .cx
            .write_to_clipboard(ClipboardItem::new_string("before".into()));
        harness
    }

    fn grid(&mut self) -> Entity<PaneGrid> {
        self.window
            .update(&mut self.cx, |root, _, cx| root.grid(cx))
            .expect("the window is open")
    }

    fn focused(&mut self) -> Entity<TerminalView> {
        let grid = self.grid();
        let pane: PaneId = grid.read_with(&self.cx, |grid, _| grid.focused());
        grid.read_with(&self.cx, |grid, _| grid.terminal(pane).cloned())
            .expect("the pane has a terminal")
    }

    fn keys(&mut self, keystrokes: &str) {
        self.cx.simulate_keystrokes(keystrokes);
        self.cx.run_until_parked();
    }

    /// Splits the pane; the new pane takes the focus.
    fn split(&mut self) {
        self.cx.dispatch_action(SplitRight);
        self.cx.run_until_parked();
    }

    /// Has the program in `terminal` write to the clipboard.
    fn write_from(&mut self, terminal: &Entity<TerminalView>) {
        assert!(terminal.read_with(&self.cx, |view, _| view.send_text("\n")));
        self.wait_for_text(terminal, "DONE");
    }

    fn wait_for_text(&mut self, terminal: &Entity<TerminalView>, text: &str) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.cx.run_until_parked();
            let shown = terminal.read_with(&self.cx, |view, _| {
                view.screen()
                    .rows
                    .iter()
                    .any(|row| row.text().contains(text))
            });
            if shown {
                return;
            }
            assert!(Instant::now() < deadline, "{text:?} is not on screen");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn clipboard(&mut self) -> Option<String> {
        self.cx.read_from_clipboard().and_then(|item| item.text())
    }

    fn prompt(&mut self, terminal: &Entity<TerminalView>) -> Option<String> {
        terminal.read_with(&self.cx, |view, _| {
            view.clipboard_prompt()
                .map(|pending| pending.preview.clone())
        })
    }

    fn answer(&mut self, terminal: &Entity<TerminalView>, answer: Answer) {
        terminal.update(&mut self.cx, |view, cx| view.answer_clipboard(answer, cx));
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn ask_shows_the_start_and_writes_only_when_allowed(cx: &mut TestAppContext) {
    let mut h = Harness::open("", cx);
    let terminal = h.focused();
    h.write_from(&terminal);
    assert_eq!(h.prompt(&terminal).as_deref(), Some("secret text"));
    assert!(h.cx.debug_bounds("terminal-clipboard-prompt").is_some());
    // Nothing is written while the pane asks.
    assert_eq!(h.clipboard().as_deref(), Some("before"));

    h.answer(&terminal, Answer::Allow);
    assert_eq!(h.clipboard().as_deref(), Some("secret\ttext"));
    assert_eq!(h.prompt(&terminal), None);
    assert!(h.cx.debug_bounds("terminal-clipboard-prompt").is_none());
}

#[gpui::test]
fn ask_writes_nothing_when_denied(cx: &mut TestAppContext) {
    let mut h = Harness::open("", cx);
    let terminal = h.focused();
    h.write_from(&terminal);
    h.answer(&terminal, Answer::Deny);
    assert_eq!(h.prompt(&terminal), None);
    assert_eq!(h.clipboard().as_deref(), Some("before"));
}

#[gpui::test]
fn the_prompt_leaves_the_keys_to_the_program(cx: &mut TestAppContext) {
    let mut h = Harness::open("", cx);
    let terminal = h.focused();
    h.write_from(&terminal);
    h.keys("x");
    // The key went on to the program, and the pane still asks.
    assert_eq!(h.prompt(&terminal).as_deref(), Some("secret text"));
    assert_eq!(h.clipboard().as_deref(), Some("before"));
}

#[gpui::test]
fn allow_writes_at_once(cx: &mut TestAppContext) {
    let mut h = Harness::open("[terminal]\nclipboard_write = \"allow\"\n", cx);
    let terminal = h.focused();
    h.write_from(&terminal);
    assert_eq!(h.prompt(&terminal), None);
    assert_eq!(h.clipboard().as_deref(), Some("secret\ttext"));
}

#[gpui::test]
fn deny_writes_nothing_and_does_not_ask(cx: &mut TestAppContext) {
    let mut h = Harness::open("[terminal]\nclipboard_write = \"deny\"\n", cx);
    let terminal = h.focused();
    h.write_from(&terminal);
    assert_eq!(h.prompt(&terminal), None);
    assert_eq!(h.clipboard().as_deref(), Some("before"));
}

#[gpui::test]
fn a_pane_without_the_focus_writes_nothing_even_with_allow(cx: &mut TestAppContext) {
    let mut h = Harness::open("[terminal]\nclipboard_write = \"allow\"\n", cx);
    let first = h.focused();
    // The new pane takes the focus.
    h.split();
    let second = h.focused();
    assert_ne!(first.entity_id(), second.entity_id());

    h.write_from(&first);
    assert_eq!(h.prompt(&first), None);
    assert_eq!(h.clipboard().as_deref(), Some("before"));
}

#[gpui::test]
fn a_pane_without_the_focus_does_not_ask(cx: &mut TestAppContext) {
    let mut h = Harness::open("", cx);
    let first = h.focused();
    h.split();
    h.write_from(&first);
    assert_eq!(h.prompt(&first), None);
    assert_eq!(h.clipboard().as_deref(), Some("before"));
}
