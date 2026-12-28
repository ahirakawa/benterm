//! Folding the output of a finished command, as the shell marks it with
//! OSC 133, by a key, the command palette and the mouse. The rows of the
//! terminal stay as they are: only the view leaves the output out, and
//! search, copy, copy mode and the moves between prompts still find the
//! lines folded away.

use std::time::{Duration, Instant};

use benterm_layout::PaneId;
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::theme::Theme;
use benterm_ui::{BentermWindow, PaneGrid, TerminalView, bind_keys, open_terminal_window};
use gpui::{
    ClipboardItem, Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext,
    VisualTestContext, WindowHandle, point, px,
};

const PROMPT: &str = r"\033]133;A\007";
const OUTPUT: &str = r"\033]133;C\007";
const END: &str = r"\033]133;D;0\007";
const FOLD: &str = "cmd-alt-o";

/// A command as zsh runs it with Benterm's integration, for `printf`.
fn command(name: &str, output: &[String]) -> String {
    let mut text = format!(r"{PROMPT}$ {name}\r\n{OUTPUT}");
    for line in output {
        text.push_str(line);
        text.push_str(r"\r\n");
    }
    text.push_str(END);
    text
}

fn output(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| (*line).to_owned()).collect()
}

/// `count` lines `name 0`, `name 1` and so on.
fn numbered(name: &str, count: usize) -> Vec<String> {
    (0..count).map(|index| format!("{name} {index}")).collect()
}

/// A program that prints `text`, then `READY` at a prompt, and then
/// `after` once a line is typed.
fn printing_then(text: &str, after: &str) -> PtyConfig {
    let script = format!("printf '{text}{PROMPT}$ READY'; read line; printf '{after}'; sleep 100");
    PtyConfig::command("/bin/sh", ["-c", script.as_str()])
}

fn printing(text: &str) -> PtyConfig {
    printing_then(text, "")
}

fn two_commands() -> PtyConfig {
    printing(&format!(
        "{}{}",
        command("one", &output(&["first"])),
        command("two", &output(&["second 1", "second 2"]))
    ))
}

struct Harness {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
}

impl Harness {
    fn open(pty: PtyConfig, cx: &mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let window = cx
            .update(|cx| open_terminal_window(pty, ConfigFeed::defaults(), cx))
            .unwrap();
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
        harness.draw();
        harness
    }

    fn grid(&mut self) -> Entity<PaneGrid> {
        self.window
            .update(&mut self.cx, |root, _, cx| root.grid(cx))
            .expect("the window is open")
    }

    fn terminal(&mut self) -> Entity<TerminalView> {
        let grid = self.grid();
        let pane: PaneId = grid.read_with(&self.cx, |grid, _| grid.focused());
        grid.read_with(&self.cx, |grid, _| grid.terminal(pane).cloned())
            .expect("the pane has a terminal")
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        self.cx.run_until_parked();
    }

    fn keys(&mut self, keystrokes: &str) {
        self.cx.simulate_keystrokes(keystrokes);
        self.draw();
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
            let shown = terminal.read_with(&self.cx, |view, _| view.text(None).contains(text));
            if shown {
                return;
            }
            assert!(Instant::now() < deadline, "{text:?} is not on screen");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The text of the rows on view, top to bottom, without the blank
    /// rows at the end.
    fn rows(&mut self) -> Vec<String> {
        self.draw();
        let terminal = self.terminal();
        let mut rows: Vec<String> = terminal.read_with(&self.cx, |view, _| {
            view.rows_on_view()
                .into_iter()
                .map(|row| row.trim_end().to_owned())
                .collect()
        });
        while rows.last().is_some_and(String::is_empty) {
            rows.pop();
        }
        rows
    }

    /// The text of the rows of the screen, without the blank rows at
    /// the end.
    fn screen_rows(&mut self) -> Vec<String> {
        let terminal = self.terminal();
        let mut rows: Vec<String> = terminal.read_with(&self.cx, |view, _| {
            view.screen()
                .rows
                .iter()
                .map(|row| row.text().trim_end().to_owned())
                .collect()
        });
        while rows.last().is_some_and(String::is_empty) {
            rows.pop();
        }
        rows
    }

    /// The row on view that is `text`.
    fn row_of(&mut self, text: &str) -> usize {
        let rows = self.rows();
        rows.iter()
            .position(|row| row == text)
            .unwrap_or_else(|| panic!("{text:?} is not on view: {rows:?}"))
    }

    /// What the labels of the folds on view say, and where they are.
    fn labels(&mut self) -> Vec<(String, gpui::Bounds<Pixels>)> {
        self.draw();
        let terminal = self.terminal();
        terminal.read_with(&self.cx, |view, _| view.fold_labels())
    }

    fn label_texts(&mut self) -> Vec<String> {
        self.labels().into_iter().map(|(text, _)| text).collect()
    }

    /// The text of the terminal itself, scrollback and screen.
    fn terminal_text(&mut self) -> String {
        let terminal = self.terminal();
        terminal.read_with(&self.cx, |view, _| view.text(Some(10_000)))
    }

    fn clipboard(&mut self) -> Option<String> {
        self.cx.read_from_clipboard().and_then(|item| item.text())
    }

    fn notice(&mut self) -> Option<String> {
        let terminal = self.terminal();
        terminal.read_with(&self.cx, |view, _| view.copy_notice().map(str::to_owned))
    }

    /// A point in the left half of `col` on the `row`th row of the pane on view.
    /// A drag from the very middle may start on the right side of the
    /// cell, which leaves the cell out, as the pane's place rounds.
    fn cell(&mut self, row: usize, col: usize) -> Point<Pixels> {
        self.draw();
        let grid = self.grid();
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

    /// The names of the menu a right click at `at` opens; it stays open.
    fn open_menu(&mut self, at: Point<Pixels>) -> Vec<String> {
        self.cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        self.cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        self.draw();
        let menu = self
            .window
            .read_with(&self.cx, |root, _| root.context_menu())
            .unwrap()
            .expect("the menu is open");
        menu.read_with(&self.cx, |menu, _| {
            menu.items().iter().map(|item| item.name.clone()).collect()
        })
    }

    /// Clicks the item named `name` of the menu a right click at `at`
    /// opens.
    fn choose_from_menu(&mut self, at: Point<Pixels>, name: &str) {
        let names = self.open_menu(at);
        let index = names
            .iter()
            .position(|item| item == name)
            .unwrap_or_else(|| panic!("the menu has no {name}: {names:?}"));
        let selector: &'static str = format!("context-menu-item-{index}").leak();
        let at = self.cx.debug_bounds(selector).expect("the item is drawn");
        self.cx.simulate_click(at.center(), Modifiers::none());
        self.draw();
    }

    fn send(&mut self, text: &str) {
        let terminal = self.terminal();
        terminal.read_with(&self.cx, |view, _| assert!(view.send_text(text)));
    }
}

#[gpui::test]
fn the_key_folds_the_output_of_the_last_command_and_opens_it_again(cx: &mut TestAppContext) {
    let mut h = Harness::open(two_commands(), cx);
    let text = h.terminal_text();
    let shown = h.rows();
    h.keys(FOLD);
    assert_eq!(h.rows(), ["$ one", "first", "$ two", "$ READY"]);
    assert_eq!(h.label_texts(), ["2 行をたたんでいます"]);
    // The label is on the row of the command.
    let (_, label) = h.labels().remove(0);
    let row = h.cell(2, 0);
    assert!(label.top() <= row.y && row.y <= label.bottom());
    assert_eq!(h.terminal_text(), text, "the terminal itself is the same");
    h.keys(FOLD);
    assert_eq!(h.rows(), shown);
    assert!(h.label_texts().is_empty());
}

#[gpui::test]
fn the_palette_folds_the_output(cx: &mut TestAppContext) {
    let mut h = Harness::open(two_commands(), cx);
    h.run_from_palette("Toggle Output Fold");
    assert_eq!(h.rows(), ["$ one", "first", "$ two", "$ READY"]);
    h.run_from_palette("Toggle Output Fold");
    assert!(h.rows().contains(&"second 2".to_owned()));
}

#[gpui::test]
fn the_menu_folds_the_command_clicked_and_its_label_opens_it(cx: &mut TestAppContext) {
    let mut h = Harness::open(two_commands(), cx);
    let row = h.row_of("first");
    let at = h.cell(row, 1);
    h.choose_from_menu(at, "Fold Output");
    assert_eq!(
        h.rows(),
        ["$ one", "$ two", "second 1", "second 2", "$ READY"]
    );
    assert_eq!(h.label_texts(), ["1 行をたたんでいます"]);
    // On the folded command the menu opens it.
    let at = h.cell(0, 1);
    let names = h.open_menu(at);
    assert!(names.contains(&"Unfold Output".to_owned()), "{names:?}");
    h.keys("escape");
    let (_, label) = h.labels().remove(0);
    h.cx.simulate_click(label.center(), Modifiers::none());
    h.draw();
    assert_eq!(h.row_of("first"), 1);
    assert!(h.label_texts().is_empty());
}

#[gpui::test]
fn a_command_still_running_is_not_folded(cx: &mut TestAppContext) {
    let running = format!(
        r"{}{PROMPT}$ run\r\n{OUTPUT}running 1\r\nrunning READY",
        command("one", &output(&["first"]))
    );
    let script = format!("printf '{running}'; sleep 100");
    let mut h = Harness::open(PtyConfig::command("/bin/sh", ["-c", script.as_str()]), cx);
    let shown = h.rows();
    let row = h.row_of("running 1");
    let at = h.cell(row, 1);
    h.choose_from_menu(at, "Fold Output");
    assert_eq!(h.rows(), shown);
    assert_eq!(
        h.notice().as_deref(),
        Some("動いている途中のコマンドは、たためません。")
    );
}

#[gpui::test]
fn nothing_is_folded_on_the_alternate_screen(cx: &mut TestAppContext) {
    let commands = format!(
        "{}{}",
        command("one", &output(&["first"])),
        command("two", &output(&["second 1", "second 2"]))
    );
    let mut h = Harness::open(printing_then(&commands, r"\033[?1049hFULL"), cx);
    h.keys(FOLD);
    assert_eq!(h.label_texts().len(), 1);
    h.send("\r");
    h.wait_for_text("FULL");
    // The fold is of the other screen.
    let screen = h.screen_rows();
    assert_eq!(screen.last().map(String::as_str), Some("FULL"));
    assert_eq!(h.rows(), screen);
    assert!(h.label_texts().is_empty());
    h.keys(FOLD);
    assert_eq!(
        h.notice().as_deref(),
        Some("全画面のプログラムが動いている間は、出力をたためません。")
    );
    assert_eq!(h.rows(), screen);
}

#[gpui::test]
fn the_search_finds_folded_output_and_opens_it(cx: &mut TestAppContext) {
    let mut h = Harness::open(two_commands(), cx);
    h.keys(FOLD);
    h.keys("cmd-f");
    h.cx.simulate_input("second 2");
    h.draw();
    let terminal = h.terminal();
    let count = terminal.read_with(&h.cx, |view, _| view.search_match_count());
    assert_eq!(count, 1);
    assert_eq!(
        h.rows(),
        ["$ one", "first", "$ two", "second 1", "second 2", "$ READY"]
    );
}

#[gpui::test]
fn copying_across_a_fold_copies_the_lines_folded_away(cx: &mut TestAppContext) {
    let mut h = Harness::open(two_commands(), cx);
    h.keys(FOLD);
    let from = h.cell(2, 0);
    let to = h.cell(3, 2);
    h.cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    h.cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    h.cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    h.keys("cmd-c");
    assert_eq!(
        h.clipboard().as_deref(),
        Some("$ two\nsecond 1\nsecond 2\n$ ")
    );
    // The output of the folded command is copied whole.
    h.keys("cmd-alt-c");
    assert_eq!(h.clipboard().as_deref(), Some("second 1\nsecond 2"));
}

#[gpui::test]
fn the_cursor_of_copy_mode_opens_the_fold_it_moves_into(cx: &mut TestAppContext) {
    let mut h = Harness::open(two_commands(), cx);
    h.keys(FOLD);
    h.keys("cmd-shift-c");
    h.keys("k");
    let terminal = h.terminal();
    let (cursor, line) = terminal.read_with(&h.cx, |view, _| {
        let cursor = view.copy_cursor().expect("in copy mode");
        let screen = view.screen();
        assert_eq!(screen.scrollback_len, 0);
        (cursor, screen.rows[cursor.line].text())
    });
    assert_eq!(line.trim_end(), "second 2");
    assert_eq!(h.row_of("second 2"), cursor.line);
    // `o` at the line of a folded command selects its output.
    h.keys("escape");
    h.keys(FOLD);
    h.keys("cmd-shift-c");
    let at = h.cell(2, 1);
    h.cx.simulate_click(at, Modifiers::none());
    h.keys("o y");
    assert_eq!(h.clipboard().as_deref(), Some("second 1\nsecond 2"));
}

#[gpui::test]
fn the_moves_between_prompts_go_past_a_fold(cx: &mut TestAppContext) {
    let commands = format!(
        "{}{}{}",
        command("one", &numbered("one", 100)),
        command("two", &numbered("two", 100)),
        command("three", &numbered("three", 100))
    );
    let mut h = Harness::open(printing(&commands), cx);
    h.keys("cmd-up");
    h.keys("cmd-up");
    assert_eq!(h.rows()[0], "$ two");
    // Scrolled back, the key folds the command at the top of the view.
    h.keys(FOLD);
    assert_eq!(h.rows()[..2], ["$ two", "$ three"]);
    assert_eq!(h.label_texts(), ["100 行をたたんでいます"]);
    h.keys("cmd-up");
    assert_eq!(h.rows()[0], "$ one");
    h.keys("cmd-down");
    assert_eq!(h.rows()[..2], ["$ two", "$ three"]);
    h.keys("cmd-down");
    assert_eq!(h.rows()[..2], ["$ three", "three 0"]);
}

#[gpui::test]
fn the_search_of_all_panes_opens_the_fold_of_the_line_it_goes_to(cx: &mut TestAppContext) {
    let mut h = Harness::open(two_commands(), cx);
    h.keys(FOLD);
    h.keys("cmd-shift-f");
    h.cx.simulate_input("second 2");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        h.cx.run_until_parked();
        let done = h
            .window
            .update(&mut h.cx, |root, _, cx| {
                let search = root.pane_search().expect("the search is open");
                let search = search.read(cx);
                search.query() == "second 2" && !search.is_searching()
            })
            .unwrap();
        if done {
            break;
        }
        assert!(Instant::now() < deadline, "the search does not end");
        std::thread::sleep(Duration::from_millis(5));
    }
    h.keys("enter");
    assert!(h.rows().contains(&"second 2".to_owned()), "{:?}", h.rows());
    assert!(h.label_texts().is_empty());
}
