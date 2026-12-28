//! The bars over a pane: the search bar, the bar that asks before a
//! write to the clipboard, the notice about a copy and the address of a
//! link. Shown together, they do not overlap, and the keys go to the
//! field of the search bar.

use std::time::{Duration, Instant};

use benterm_layout::PaneId;
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::theme::Theme;
use benterm_ui::{BentermWindow, PaneGrid, TerminalView, bind_keys, open_terminal_window};
use gpui::{
    Bounds, ClipboardItem, Entity, Modifiers, Pixels, Point, TestAppContext, VisualTestContext,
    WindowHandle, point, px,
};

/// `printf` for OSC 52 with "secret", as base64.
const WRITE: &str = r"\033]52;c;c2VjcmV0\007";

/// A program without the marks of a shell, so that copying the output
/// of a command gives a notice. It prints a link and waits for a line,
/// then writes to the clipboard and prints `DONE`, and waits again.
fn program() -> PtyConfig {
    let script = format!(
        "printf 'https://example.com/a\\r\\nREADY'; read line; printf '{WRITE}DONE'; sleep 100"
    );
    PtyConfig::command("/bin/sh", ["-c", script.as_str()])
}

const SEARCH: &str = "terminal-search";
const PROMPT: &str = "terminal-clipboard-prompt";
const NOTICE: &str = "terminal-copy-notice";
const LINK: &str = "terminal-link-target";

struct Harness {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
}

impl Harness {
    fn open(cx: &mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let window = cx
            .update(|cx| open_terminal_window(program(), ConfigFeed::defaults(), cx))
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

    fn keys(&mut self, keystrokes: &str) {
        self.cx.simulate_keystrokes(keystrokes);
        self.cx.run_until_parked();
    }

    fn screen_text(&mut self) -> String {
        self.terminal().read_with(&self.cx, |view, _| {
            view.screen()
                .rows
                .iter()
                .map(|row| row.text())
                .collect::<Vec<_>>()
                .join("\n")
        })
    }

    fn wait_for_text(&mut self, text: &str) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.cx.run_until_parked();
            if self.screen_text().contains(text) {
                return;
            }
            assert!(Instant::now() < deadline, "{text:?} is not on screen");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Has the program write to the clipboard; the pane asks first.
    fn write_to_clipboard(&mut self) {
        let terminal = self.terminal();
        assert!(terminal.read_with(&self.cx, |view, _| view.send_text("\n")));
        self.wait_for_text("DONE");
        assert!(self.prompt_is_shown());
    }

    fn prompt_is_shown(&mut self) -> bool {
        self.terminal()
            .read_with(&self.cx, |view, _| view.clipboard_prompt().is_some())
    }

    fn open_search(&mut self) {
        self.keys("cmd-f");
        assert!(
            self.terminal()
                .read_with(&self.cx, |view, _| view.is_search_open())
        );
    }

    /// Copies the output of the last command, which the program has not
    /// marked, so the pane gives a notice instead.
    fn give_notice(&mut self) {
        self.keys("cmd-alt-c");
        assert!(self.notice().is_some());
    }

    fn notice(&mut self) -> Option<String> {
        self.terminal()
            .read_with(&self.cx, |view, _| view.copy_notice().map(str::to_owned))
    }

    /// Holds command over the link, which shows where it goes.
    fn show_link_target(&mut self) {
        let at = self.cell(0, 8);
        self.cx.simulate_mouse_move(at, None, command());
        self.cx.run_until_parked();
        assert!(
            self.terminal()
                .read_with(&self.cx, |view, _| view.link_target().is_some())
        );
    }

    fn cell(&mut self, row: usize, col: usize) -> Point<Pixels> {
        let grid = self.grid();
        let pane = grid.read_with(&self.cx, |grid, _| grid.focused());
        let bounds = grid.read_with(&self.cx, |grid, _| {
            grid.pane_bounds()
                .into_iter()
                .find(|(id, _)| *id == pane)
                .unwrap()
                .1
        });
        let cell = self
            .terminal()
            .read_with(&self.cx, |view, _| view.cell_size());
        let padding = px(Theme::default().terminal.padding);
        bounds.origin
            + point(
                padding + cell.width * (col as f32 + 0.5),
                padding + cell.height * (row as f32 + 0.5),
            )
    }

    fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
        let _ = self
            .window
            .update(&mut self.cx, |_, window, _| window.refresh());
        self.cx.run_until_parked();
        self.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is not drawn"))
    }

    /// Asserts that no two of the bars named by `selectors` overlap.
    fn assert_apart(&mut self, selectors: &[&'static str]) {
        let drawn: Vec<_> = selectors.iter().map(|s| (*s, self.bounds(s))).collect();
        for (i, (a, first)) in drawn.iter().enumerate() {
            for (b, second) in &drawn[i + 1..] {
                assert!(
                    !first.intersects(second),
                    "{a} {first:?} overlaps {b} {second:?}"
                );
            }
        }
    }
}

fn command() -> Modifiers {
    Modifiers {
        platform: true,
        ..Modifiers::none()
    }
}

#[gpui::test]
fn the_clipboard_prompt_goes_under_the_search_bar(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx);
    h.open_search();
    let search_before = h.bounds(SEARCH);

    h.write_to_clipboard();
    h.assert_apart(&[SEARCH, PROMPT]);
    // The search bar stays where it was, and the prompt is under it.
    assert_eq!(h.bounds(SEARCH), search_before);
    assert!(h.bounds(PROMPT).top() >= search_before.bottom());
}

#[gpui::test]
fn opening_the_search_while_the_pane_asks_does_not_overlap_the_prompt(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx);
    h.write_to_clipboard();
    h.open_search();
    h.assert_apart(&[SEARCH, PROMPT]);
}

#[gpui::test]
fn the_notice_and_the_link_target_do_not_overlap(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx);
    h.give_notice();
    h.show_link_target();
    h.assert_apart(&[NOTICE, LINK]);
}

#[gpui::test]
fn all_the_bars_together_do_not_overlap(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx);
    h.open_search();
    h.write_to_clipboard();
    h.give_notice();
    h.show_link_target();
    h.assert_apart(&[SEARCH, PROMPT, NOTICE, LINK]);
}

#[gpui::test]
fn keys_go_to_the_search_field_while_the_pane_asks(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx);
    h.open_search();
    h.write_to_clipboard();
    h.give_notice();

    h.keys("z q");
    let query = h
        .terminal()
        .read_with(&h.cx, |view, cx| view.search_query(cx));
    assert_eq!(query.as_deref(), Some("zq"));
    // The program did not get them, the pane still asks, and the notice
    // went at the key.
    assert!(!h.screen_text().contains("zq"));
    assert!(h.prompt_is_shown());
    assert_eq!(
        h.cx.read_from_clipboard().and_then(|i| i.text()).as_deref(),
        Some("before")
    );
    assert_eq!(h.notice(), None);

    // Escape closes the search, and the keys go to the program again;
    // the pane still asks.
    h.keys("escape");
    assert!(
        !h.terminal()
            .read_with(&h.cx, |view, _| view.is_search_open())
    );
    assert!(h.prompt_is_shown());
}
