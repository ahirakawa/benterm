//! Copying the output of one command, as the shell marks it with OSC 133:
//! the last command, the one the view was moved to between prompts, and
//! the one at the cursor of copy mode.

#[path = "common/old_look.rs"]
mod old_look;
use old_look::old_look;

use std::time::{Duration, Instant};

use benterm_layout::PaneId;
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, PaneGrid, TerminalView, bind_keys, open_terminal_window};
use gpui::{ClipboardItem, Entity, TestAppContext, VisualTestContext, WindowHandle};

const PROMPT: &str = r"\033]133;A\007";
const OUTPUT: &str = r"\033]133;C\007";
const END: &str = r"\033]133;D;0\007";

/// A command as zsh runs it with Benterm's integration, for `printf`.
fn command(name: &str, output: &[&str]) -> String {
    let mut text = format!(r"{PROMPT}$ {name}\r\n{OUTPUT}");
    for line in output {
        text.push_str(line);
        text.push_str(r"\r\n");
    }
    text.push_str(END);
    text
}

/// A program that prints `text`, then `READY` at a prompt, and waits.
fn printing(text: &str) -> PtyConfig {
    let script = format!("printf '{text}{PROMPT}$ READY'; sleep 100");
    PtyConfig::command("/bin/sh", ["-c", script.as_str()])
}

struct Harness {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
}

impl Harness {
    fn open(pty: PtyConfig, cx: &mut TestAppContext) -> Self {
        Self::open_with(pty, ConfigFeed::defaults(), cx)
    }

    fn open_with(pty: PtyConfig, feed: ConfigFeed, cx: &mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let window = cx.update(|cx| open_terminal_window(pty, feed, cx)).unwrap();
        let mut harness = Self {
            window,
            cx: VisualTestContext::from_window(window.into(), cx),
        };
        harness.cx.update(|window, _| window.activate_window());
        harness.cx.run_until_parked();
        harness.wait_for_text("READY");
        harness
            .cx
            .write_to_clipboard(ClipboardItem::new_string("before".into()));
        harness
    }

    fn terminal(&mut self) -> Entity<TerminalView> {
        let grid: Entity<PaneGrid> = self
            .window
            .update(&mut self.cx, |root, _, cx| root.grid(cx))
            .expect("the window is open");
        let pane: PaneId = grid.read_with(&self.cx, |grid, _| grid.focused());
        grid.read_with(&self.cx, |grid, _| grid.terminal(pane).cloned())
            .expect("the pane has a terminal")
    }

    fn keys(&mut self, keystrokes: &str) {
        self.cx.simulate_keystrokes(keystrokes);
        self.cx.run_until_parked();
    }

    fn run_from_palette(&mut self, name: &str) {
        self.keys("cmd-k");
        self.cx.simulate_input(name);
        self.keys("enter");
    }

    fn wait_for_text(&mut self, text: &str) {
        let terminal = self.terminal();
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

    fn notice(&mut self) -> Option<String> {
        let terminal = self.terminal();
        terminal.read_with(&self.cx, |view, _| view.copy_notice().map(str::to_owned))
    }
}

fn two_commands() -> PtyConfig {
    printing(&format!(
        "{}{}",
        command("one", &["first"]),
        command("two", &["second 1", "second 2"])
    ))
}

#[gpui::test]
fn a_key_copies_the_output_of_the_last_command(cx: &mut TestAppContext) {
    let mut h = Harness::open(two_commands(), cx);
    h.keys("cmd-alt-c");
    assert_eq!(h.clipboard().as_deref(), Some("second 1\nsecond 2"));
    assert_eq!(h.notice(), None);
}

#[gpui::test]
fn the_palette_copies_the_output_and_the_command_and_its_output(cx: &mut TestAppContext) {
    let mut h = Harness::open(two_commands(), cx);
    h.run_from_palette("copy command output");
    assert_eq!(h.clipboard().as_deref(), Some("second 1\nsecond 2"));
    h.run_from_palette("copy command and output");
    assert_eq!(h.clipboard().as_deref(), Some("$ two\nsecond 1\nsecond 2"));
}

#[gpui::test]
fn after_moving_to_a_prompt_its_command_is_copied(cx: &mut TestAppContext) {
    // More output than the screen holds, so that the view can move.
    let many: Vec<String> = (1..=100).map(|n| format!("a{n}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let mut h = Harness::open(
        printing(&format!(
            "{}{}",
            command("one", &many),
            command("two", &["b1"])
        )),
        cx,
    );
    h.keys("cmd-up");
    h.keys("cmd-alt-c");
    assert_eq!(h.clipboard(), Some(many.join("\n")));
    h.keys("cmd-alt-shift-c");
    assert_eq!(h.clipboard(), Some(format!("$ one\n{}", many.join("\n"))));
}

#[gpui::test]
fn a_line_that_wrapped_is_copied_as_one_line(cx: &mut TestAppContext) {
    let long = "z".repeat(400);
    // On the window of before: the line is printed before the pane has
    // its width, and the marks of the commands stay on their rows when
    // the line takes fewer rows in a wider pane.
    let feed = ConfigFeed::new(benterm_config::parse(&old_look("")).unwrap());
    let mut h = Harness::open_with(printing(&command("long", &[&long, "end"])), feed, cx);
    h.keys("cmd-alt-c");
    assert_eq!(h.clipboard(), Some(format!("{long}\nend")));
}

#[gpui::test]
fn a_shell_without_the_marks_is_told_of_in_the_bar(cx: &mut TestAppContext) {
    let script = r"printf '$ a\r\n1\r\n$ READY'; sleep 100";
    let mut h = Harness::open(PtyConfig::command("/bin/sh", ["-c", script]), cx);
    h.keys("cmd-alt-c");
    assert_eq!(h.clipboard().as_deref(), Some("before"));
    let notice = h.notice().expect("the bar tells why");
    assert!(notice.contains("印"), "{notice}");
    // The next key takes the bar away.
    h.keys("cmd-up");
    assert_eq!(h.notice(), None);
}

#[gpui::test]
fn the_prompt_alone_has_no_command_to_copy(cx: &mut TestAppContext) {
    let mut h = Harness::open(printing(""), cx);
    h.keys("cmd-alt-c");
    assert_eq!(h.clipboard().as_deref(), Some("before"));
    assert!(h.notice().is_some());
}

#[gpui::test]
fn output_partly_dropped_from_the_scrollback_is_copied_as_far_as_kept(cx: &mut TestAppContext) {
    // More lines than the scrollback holds.
    let script = format!(
        r"printf '{PROMPT}$ seq\r\n{OUTPUT}'; seq 1 10200; printf '{END}{PROMPT}$ READY'; sleep 100"
    );
    let mut h = Harness::open(PtyConfig::command("/bin/sh", ["-c", script.as_str()]), cx);
    h.keys("cmd-alt-c");
    let copied = h.clipboard().unwrap();
    let numbers: Vec<&str> = copied.lines().collect();
    assert_eq!(numbers.last(), Some(&"10200"));
    assert_ne!(numbers.first(), Some(&"1"));
    let notice = h.notice().expect("the bar tells that a part is missing");
    assert!(notice.contains("スクロールバック"), "{notice}");
}

#[gpui::test]
fn copy_mode_selects_the_output_of_the_command_at_its_cursor(cx: &mut TestAppContext) {
    let mut h = Harness::open(two_commands(), cx);
    h.keys("cmd-shift-c cmd-up cmd-up o y");
    assert_eq!(h.clipboard().as_deref(), Some("first"));
}
