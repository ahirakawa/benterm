//! Copy mode (Cmd-Shift-C): selecting and copying text with keys alone.

use std::time::{Duration, Instant};

use benterm_core::copy_mode::Position;
use benterm_layout::PaneId;
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::theme::Theme;
use benterm_ui::{BentermWindow, PaneGrid, TerminalView, bind_keys, open_terminal_window};
use gpui::{
    ClipboardItem, Entity, ExternalPaths, FileDropEvent, Keystroke, Modifiers, MouseButton, Pixels,
    Point, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase, VisualTestContext,
    WindowHandle, point, px, size,
};

const READY: &str = "ready ";

/// A program that prints `setup`, then the bytes it reads in hex.
fn hex_dump(setup: &str) -> PtyConfig {
    let script = format!(
        "stty raw -echo; printf '{setup}{READY}'; \
         exec perl -e '$| = 1; while (sysread(STDIN, $b, 1)) {{ printf \"%02x \", ord $b }}'"
    );
    PtyConfig::command("/bin/sh", ["-c", script.as_str()])
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x} ")).collect()
}

fn received(view: &TerminalView) -> Option<String> {
    let text: String = view.screen().rows.iter().map(|row| row.text()).collect();
    let (_, dump) = text.split_once(READY)?;
    Some(dump.trim_end().to_owned())
}

/// A program that prints `text` and then waits.
fn printing(text: &str) -> PtyConfig {
    let script = format!("printf '{text}'; sleep 100");
    PtyConfig::command("/bin/sh", ["-c", script.as_str()])
}

fn at(line: usize, col: u16) -> Position {
    Position { line, col }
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

    fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| window.draw(cx).clear(cx));
            if done(self) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting until {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_for_text(&mut self, text: &str) {
        let terminal = self.terminal();
        self.wait_until(&format!("{text:?} is on screen"), |h| {
            terminal.read_with(&h.cx, |view, _| {
                view.screen()
                    .rows
                    .iter()
                    .any(|row| row.text().contains(text))
            })
        });
    }

    fn expect_received(&mut self, bytes: &[u8]) {
        let wanted = hex(bytes).trim_end().to_owned();
        let terminal = self.terminal();
        self.wait_until(&format!("program received {wanted:?}"), |h| {
            let got = terminal.read_with(&h.cx, |view, _| received(view));
            got.as_deref() == Some(wanted.as_str())
        });
    }

    fn in_copy_mode(&mut self) -> bool {
        let terminal = self.terminal();
        terminal.read_with(&self.cx, |view, _| view.is_in_copy_mode())
    }

    fn copy_cursor(&mut self) -> Option<Position> {
        let terminal = self.terminal();
        terminal.read_with(&self.cx, |view, _| view.copy_cursor())
    }

    fn clipboard(&mut self) -> Option<String> {
        self.cx.read_from_clipboard().and_then(|item| item.text())
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        self.cx.run_until_parked();
    }

    /// The middle of `col` on the `row`th row of the pane on view.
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
                padding + cell.width * (col as f32 + 0.5),
                padding + cell.height * (row as f32 + 0.5),
            )
    }

    fn scroll(&mut self, at: Point<Pixels>, lines: f32) {
        self.cx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Lines(point(0., lines)),
            modifiers: Modifiers::none(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        self.draw();
    }

    fn visible_lines(&mut self) -> std::ops::Range<usize> {
        let terminal = self.terminal();
        terminal.read_with(&self.cx, |view, _| view.visible_lines())
    }

    /// The lines wholly on view.
    fn whole_lines(&mut self) -> std::ops::Range<usize> {
        let terminal = self.terminal();
        let rows = terminal.read_with(&self.cx, |view, _| usize::from(view.screen().size.rows));
        let first = self.visible_lines().start;
        first..first + rows
    }

    /// Clicks the item named `name` of the menu a right click at `at`
    /// opens.
    fn choose_from_menu(&mut self, at: Point<Pixels>, name: &str) {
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
        let names: Vec<String> = menu.read_with(&self.cx, |menu, _| {
            menu.items().iter().map(|item| item.name.clone()).collect()
        });
        let index = names
            .iter()
            .position(|item| item == name)
            .unwrap_or_else(|| panic!("the menu has no {name}: {names:?}"));
        let selector: &'static str = format!("context-menu-item-{index}").leak();
        let at = self.cx.debug_bounds(selector).expect("the item is drawn");
        self.cx.simulate_click(at.center(), Modifiers::none());
        self.draw();
    }

    /// Leaves copy mode, types `a`, and expects that the program got
    /// nothing else.
    fn expect_nothing_but_a(&mut self) {
        if self.in_copy_mode() {
            self.keys("escape");
        }
        assert!(!self.in_copy_mode());
        self.keys("a");
        self.expect_received(b"a");
    }
}

/// A program that prints `count` numbered lines, `line 00001` and on,
/// then `more` more each time it reads a byte.
fn numbered(count: usize, more: usize) -> PtyConfig {
    let script = format!(
        "stty raw -echo; n=0; \
         out() {{ awk -v from=$1 -v to=$2 'BEGIN {{ for (i = from; i <= to; i++) printf \"line %05d\\r\\n\", i }}'; }}; \
         out 1 {count}; n={count}; printf 'READY'; \
         while head -c 1 > /dev/null; do out $((n + 1)) $((n + {more})); n=$((n + {more})); printf 'MORE'; done"
    );
    PtyConfig::command("/bin/sh", ["-c", script.as_str()])
}

#[gpui::test]
fn keys_in_copy_mode_are_not_sent_and_escape_leaves_it(cx: &mut TestAppContext) {
    let mut h = Harness::open(hex_dump(""), cx);
    h.expect_received(b"");

    h.keys("cmd-shift-c");
    assert!(h.in_copy_mode());
    h.keys("h j k l left right up down w b e 0 $ v shift-v ctrl-v x q a 1 space tab backspace");
    assert!(h.in_copy_mode());
    h.keys("escape");
    assert!(!h.in_copy_mode());
    assert_eq!(h.copy_cursor(), None);

    h.keys("a");
    h.expect_received(b"a");
}

#[gpui::test]
fn copy_mode_starts_at_the_cursor_and_moves_with_keys(cx: &mut TestAppContext) {
    let mut h = Harness::open(printing("abc def\\r\\nghi jkl\\r\\nmn"), cx);
    h.wait_for_text("mn");

    h.keys("cmd-shift-c");
    assert_eq!(h.copy_cursor(), Some(at(2, 2)));
    h.keys("k k 0");
    assert_eq!(h.copy_cursor(), Some(at(0, 0)));
    h.keys("w");
    assert_eq!(h.copy_cursor(), Some(at(0, 4)));
    h.keys("j $");
    assert_eq!(h.copy_cursor(), Some(at(1, 6)));
    h.keys("b h");
    assert_eq!(h.copy_cursor(), Some(at(1, 3)));
}

#[gpui::test]
fn y_copies_the_characters_selected_and_leaves_copy_mode(cx: &mut TestAppContext) {
    let mut h = Harness::open(printing("abc def\\r\\nghi jkl\\r\\n"), cx);
    h.wait_for_text("jkl");

    h.keys("cmd-shift-c k k 0 w v e");
    let terminal = h.terminal();
    assert!(terminal.read_with(&h.cx, |view, _| view.has_selection()));
    h.keys("y");
    assert_eq!(h.clipboard().as_deref(), Some("def"));
    assert!(!h.in_copy_mode());
}

#[gpui::test]
fn enter_copies_whole_lines(cx: &mut TestAppContext) {
    let mut h = Harness::open(printing("abc def\\r\\nghi jkl\\r\\n"), cx);
    h.wait_for_text("jkl");

    h.keys("cmd-shift-c k k l shift-v j enter");
    assert_eq!(h.clipboard().as_deref(), Some("abc def\nghi jkl"));
    assert!(!h.in_copy_mode());
}

#[gpui::test]
fn cmd_c_copies_a_block(cx: &mut TestAppContext) {
    let mut h = Harness::open(printing("abc def\\r\\nghi jkl\\r\\n"), cx);
    h.wait_for_text("jkl");

    h.keys("cmd-shift-c k k 0 w ctrl-v j $");
    h.keys("cmd-c");
    assert_eq!(h.clipboard().as_deref(), Some("def\njkl"));
    assert!(!h.in_copy_mode());
}

#[gpui::test]
fn search_in_copy_mode_moves_the_cursor_to_matches(cx: &mut TestAppContext) {
    let mut h = Harness::open(
        printing("one foo\\r\\ntwo bar\\r\\nthree foo\\r\\nfour\\r\\n"),
        cx,
    );
    h.wait_for_text("four");
    let terminal = h.terminal();

    h.keys("cmd-shift-c /");
    assert!(terminal.read_with(&h.cx, |view, _| view.is_search_open()));
    h.keys("f o o enter");
    // The match nearest above the cursor, and the keys are the mode's
    // again.
    assert_eq!(h.copy_cursor(), Some(at(2, 6)));
    h.keys("shift-n");
    assert_eq!(h.copy_cursor(), Some(at(0, 4)));
    h.keys("n");
    assert_eq!(h.copy_cursor(), Some(at(2, 6)));
    h.keys("v e y");
    assert_eq!(h.clipboard().as_deref(), Some("foo"));
    assert!(!h.in_copy_mode());
}

#[gpui::test]
fn output_does_not_move_the_view_in_copy_mode(cx: &mut TestAppContext) {
    // Prints 100 lines, then 100 more once it reads a byte.
    let script = "\
        stty raw -echo; \
        i=1; while [ $i -le 100 ]; do printf 'first %03d\\r\\n' $i; i=$((i + 1)); done; \
        printf 'WAITING'; head -c 1 > /dev/null; printf '\\r\\n'; \
        i=1; while [ $i -le 100 ]; do printf 'second %03d\\r\\n' $i; i=$((i + 1)); done; \
        printf 'DONE'; sleep 100";
    let mut h = Harness::open(PtyConfig::command("/bin/sh", ["-c", script]), cx);
    h.wait_for_text("WAITING");
    let terminal = h.terminal();

    h.keys("cmd-shift-c k k");
    let lines = terminal.read_with(&h.cx, |view, _| view.visible_lines());
    let cursor = h.copy_cursor();

    terminal.read_with(&h.cx, |view, _| assert!(view.send_text("x")));
    h.wait_for_text("DONE");

    assert_eq!(
        terminal.read_with(&h.cx, |view, _| view.visible_lines()),
        lines
    );
    assert_eq!(h.copy_cursor(), cursor);
    assert!(h.in_copy_mode());

    // Leaving the mode goes back to following the output.
    h.keys("escape");
    assert!(!terminal.read_with(&h.cx, |view, _| view.is_scrolled_back()));
}

#[gpui::test]
fn no_key_reaches_the_program_in_copy_mode(cx: &mut TestAppContext) {
    let mut h = Harness::open(hex_dump(""), cx);
    h.expect_received(b"");
    h.cx.write_to_clipboard(ClipboardItem::new_string("pasted".to_owned()));

    h.keys("cmd-shift-c");
    h.keys("cmd-left cmd-right cmd-backspace cmd-v ctrl-c alt-a alt-x shift-a shift-x");
    assert!(h.in_copy_mode());
    h.expect_nothing_but_a();
}

#[gpui::test]
fn paste_from_the_menu_sends_nothing_in_copy_mode(cx: &mut TestAppContext) {
    let mut h = Harness::open(hex_dump(""), cx);
    h.expect_received(b"");
    h.cx.write_to_clipboard(ClipboardItem::new_string("pasted".to_owned()));

    h.keys("cmd-shift-c");
    let at = h.cell(0, 0);
    h.choose_from_menu(at, "Paste");
    h.expect_nothing_but_a();
}

#[gpui::test]
fn copy_from_the_menu_copies_and_leaves_copy_mode(cx: &mut TestAppContext) {
    let mut h = Harness::open(printing("abc def\\r\\n"), cx);
    h.wait_for_text("def");

    h.keys("cmd-shift-c k 0 v e");
    let at = h.cell(0, 0);
    h.choose_from_menu(at, "Copy");
    assert_eq!(h.clipboard().as_deref(), Some("abc"));
    assert!(!h.in_copy_mode());
}

#[gpui::test]
fn a_file_drop_sends_nothing_in_copy_mode(cx: &mut TestAppContext) {
    let mut h = Harness::open(hex_dump(""), cx);
    h.expect_received(b"");
    let position = h.cell(1, 1);
    let drop = |h: &mut Harness| {
        // After a key, a drop in a test is not taken until the pointer
        // has moved.
        h.cx.simulate_mouse_move(position, None, Modifiers::none());
        let paths = ExternalPaths(["/tmp/a.txt"].into_iter().map(Into::into).collect());
        h.cx.simulate_event(FileDropEvent::Entered { position, paths });
        h.cx.simulate_event(FileDropEvent::Submit { position });
        h.cx.run_until_parked();
    };

    h.keys("cmd-shift-c");
    drop(&mut h);
    h.keys("escape");
    // Out of the mode, the same drop types the path.
    drop(&mut h);
    h.expect_received(b"'/tmp/a.txt'");
}

#[gpui::test]
fn the_wheel_on_the_alternate_screen_sends_nothing_in_copy_mode(cx: &mut TestAppContext) {
    let mut h = Harness::open(hex_dump("\\033[?1049h"), cx);
    h.expect_received(b"");

    h.keys("cmd-shift-c");
    let at = h.cell(1, 1);
    h.scroll(at, 3.);
    h.scroll(at, -3.);
    h.expect_nothing_but_a();
}

#[gpui::test]
fn mouse_reports_are_not_sent_in_copy_mode(cx: &mut TestAppContext) {
    let mut h = Harness::open(hex_dump("\\033[?1003h\\033[?1006h"), cx);
    h.expect_received(b"");

    h.keys("cmd-shift-c");
    let (from, to) = (h.cell(0, 1), h.cell(0, 3));
    h.cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    h.cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    h.cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    h.cx.simulate_mouse_move(from, None, Modifiers::none());
    h.cx.simulate_mouse_down(from, MouseButton::Middle, Modifiers::none());
    h.cx.simulate_mouse_up(from, MouseButton::Middle, Modifiers::none());
    h.scroll(from, 2.);
    h.draw();
    h.expect_nothing_but_a();
}

#[gpui::test]
fn a_click_moves_the_cursor_and_a_drag_selects_in_copy_mode(cx: &mut TestAppContext) {
    let mut h = Harness::open(printing("abc def\\r\\nghi jkl\\r\\n"), cx);
    h.wait_for_text("jkl");

    h.keys("cmd-shift-c");
    let pointer = h.cell(1, 5);
    h.cx.simulate_click(pointer, Modifiers::none());
    h.draw();
    assert_eq!(h.copy_cursor(), Some(at(1, 5)));
    assert!(h.in_copy_mode());

    let (from, to) = (h.cell(0, 4), h.cell(1, 1));
    h.cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    h.cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    h.cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    h.draw();
    assert_eq!(h.copy_cursor(), Some(at(1, 1)));
    // The keys go on from what the pointer selected.
    h.keys("l y");
    assert_eq!(h.clipboard().as_deref(), Some("def\nghi"));
}

#[gpui::test]
fn a_selection_backward_and_a_block_to_the_left_take_both_ends(cx: &mut TestAppContext) {
    let mut h = Harness::open(printing("abc def\\r\\nghi jkl\\r\\n"), cx);
    h.wait_for_text("jkl");

    h.keys("cmd-shift-c k k $ v b y");
    assert_eq!(h.clipboard().as_deref(), Some("def"));
    h.keys("cmd-shift-c k k $ ctrl-v j h h y");
    assert_eq!(h.clipboard().as_deref(), Some("def\njkl"));
}

#[gpui::test]
fn wide_characters_and_empty_lines_are_copied_as_they_are(cx: &mut TestAppContext) {
    let mut h = Harness::open(printing("漢字テスト\\r\\n\\r\\nend\\r\\n"), cx);
    h.wait_for_text("end");

    h.keys("cmd-shift-c g l");
    assert_eq!(h.copy_cursor(), Some(at(0, 2)));
    h.keys("v j");
    assert_eq!(h.copy_cursor(), Some(at(1, 2)));
    h.keys("j $ y");
    assert_eq!(h.clipboard().as_deref(), Some("字テスト\n\nend"));
}

#[gpui::test]
fn enter_in_the_search_goes_to_the_match_on_view(cx: &mut TestAppContext) {
    let mut h = Harness::open(
        printing("one foo\\r\\ntwo bar\\r\\nthree foo\\r\\nfour\\r\\n"),
        cx,
    );
    h.wait_for_text("four");

    // The match nearest above the cursor is on view first; Cmd-G goes on
    // to the next, which wraps to the first.
    h.keys("cmd-shift-c / f o o cmd-g enter");
    assert_eq!(h.copy_cursor(), Some(at(0, 4)));
    h.keys("/ shift-enter enter");
    assert_eq!(h.copy_cursor(), Some(at(2, 6)));
}

#[gpui::test]
fn the_cursor_keeps_its_text_when_the_oldest_lines_are_dropped(cx: &mut TestAppContext) {
    // More lines than the scrollback keeps.
    let mut h = Harness::open(numbered(10_050, 100), cx);
    h.wait_for_text("READY");

    h.keys("cmd-shift-c k k k");
    let terminal = h.terminal();
    terminal.read_with(&h.cx, |view, _| assert!(view.send_text("x")));
    h.wait_for_text("MORE");
    h.keys("shift-v y");
    assert_eq!(h.clipboard().as_deref(), Some("line 10048"));
}

#[gpui::test]
fn a_change_of_height_keeps_the_cursor_on_its_text(cx: &mut TestAppContext) {
    let mut h = Harness::open(numbered(10_050, 100), cx);
    h.wait_for_text("READY");
    let window = h.cx.update(|window, _| window.bounds().size);

    h.keys("cmd-shift-c k k k");
    h.cx.simulate_resize(size(window.width, window.height - px(200.)));
    h.draw();
    assert!(h.in_copy_mode());
    h.keys("shift-v y");
    assert_eq!(h.clipboard().as_deref(), Some("line 10048"));

    h.keys("cmd-shift-c k k k k");
    h.cx.simulate_resize(window);
    h.draw();
    h.keys("shift-v y");
    assert_eq!(h.clipboard().as_deref(), Some("line 10047"));
}

#[gpui::test]
fn a_change_of_width_leaves_copy_mode(cx: &mut TestAppContext) {
    let mut h = Harness::open(printing("abc def\\r\\n"), cx);
    h.wait_for_text("def");
    let window = h.cx.update(|window, _| window.bounds().size);

    h.keys("cmd-shift-c k v");
    h.cx.simulate_resize(size(window.width - px(200.), window.height));
    h.draw();
    assert!(!h.in_copy_mode());
}

#[gpui::test]
fn switching_to_or_from_the_alternate_screen_leaves_copy_mode(cx: &mut TestAppContext) {
    let script = "\
        stty raw -echo; printf 'shell\\r\\n'; \
        head -c 1 > /dev/null; printf '\\033[?1049hALT'; \
        head -c 1 > /dev/null; printf '\\033[?1049lBACK'; \
        head -c 1 > /dev/null; printf '\\033[?1049h\\033[?1049l\\r\\nROUND'; sleep 100";
    let mut h = Harness::open(PtyConfig::command("/bin/sh", ["-c", script]), cx);
    h.wait_for_text("shell");
    let terminal = h.terminal();

    h.keys("cmd-shift-c k");
    terminal.read_with(&h.cx, |view, _| assert!(view.send_text("x")));
    h.wait_until("the alternate screen is shown", |h| {
        terminal.read_with(&h.cx, |view, _| view.screen().modes.alternate_screen)
    });
    assert!(!h.in_copy_mode());

    h.keys("cmd-shift-c");
    assert!(h.in_copy_mode());
    terminal.read_with(&h.cx, |view, _| assert!(view.send_text("x")));
    h.wait_for_text("BACK");
    assert!(!h.in_copy_mode());
    assert!(!terminal.read_with(&h.cx, |view, _| view.is_scrolled_back()));

    // Both switches reach the worker before the next frame. The selected
    // line is identical on the primary screen when it comes back.
    h.keys("cmd-shift-c 0 v l");
    terminal.read_with(&h.cx, |view, _| {
        assert!(view.has_selection());
        switch_before_view_sync(view, "ROUND");
    });
    h.wait_for_text("ROUND");
    assert_eq!(h.copy_cursor(), None);
    assert!(!terminal.read_with(&h.cx, |view, _| view.has_selection()));
}

/// Releases one stage of the script and waits for the worker while the UI
/// thread is still handling the same event.
fn switch_before_view_sync(view: &TerminalView, marker: &str) {
    assert!(view.send_text("x"));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !view.text(None).contains(marker) {
        assert!(Instant::now() < deadline, "worker did not print {marker}");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        !view
            .screen()
            .rows
            .iter()
            .any(|row| row.text().contains(marker))
    );
}

#[gpui::test]
fn a_key_before_the_screen_switch_is_drawn_reaches_the_program(cx: &mut TestAppContext) {
    let script = r#"stty raw -echo; printf shell
        switch() { head -c 1 >/dev/null; printf '%b' "$1"; head -c 1; }
        switch '\033[?1049hALT'
        switch '\033[?1049lBACK'
        switch '\033[?2026h\033[?1049hHELD'
        printf '\033[?2026l'; sleep 100"#;
    let mut h = Harness::open(PtyConfig::command("/bin/sh", ["-c", script]), cx);
    h.wait_for_text("shell");
    let terminal = h.terminal();
    for marker in ["ALT", "BACK", "HELD"] {
        h.keys("cmd-shift-c 0 v l");
        h.draw();
        h.cx.update(|window, cx| {
            let view = terminal.read(cx);
            assert!(view.has_selection());
            switch_before_view_sync(view, marker);
            window.dispatch_keystroke(Keystroke::parse("h").unwrap(), cx);
            let view = terminal.read(cx);
            assert_eq!(view.copy_cursor(), None);
            assert!(!view.has_selection());
        });
        h.wait_for_text(&format!("{marker}h"));
    }
}

/// Two prompts the shell marked, on lines 0 and 100, each with more
/// output than the screen holds.
fn two_prompts() -> PtyConfig {
    let prompt = r"\033]133;A\007$ ";
    let output = r"\r\n".repeat(100);
    printing(&format!("{prompt}one{output}{prompt}two{output}END"))
}

#[gpui::test]
fn cmd_up_and_down_move_the_cursor_to_the_prompts(cx: &mut TestAppContext) {
    let mut h = Harness::open(two_prompts(), cx);
    h.wait_for_text("END");

    h.keys("cmd-shift-c cmd-up");
    assert_eq!(h.copy_cursor(), Some(at(100, 0)));
    h.keys("cmd-up");
    assert_eq!(h.copy_cursor(), Some(at(0, 0)));
    assert!(h.visible_lines().contains(&0));
    h.keys("cmd-down");
    assert_eq!(h.copy_cursor(), Some(at(100, 0)));
}

#[gpui::test]
fn a_key_after_the_wheel_moves_from_the_view(cx: &mut TestAppContext) {
    let mut h = Harness::open(numbered(200, 1), cx);
    h.wait_for_text("READY");

    h.keys("cmd-shift-c");
    let pointer = h.cell(1, 1);
    h.scroll(pointer, 50.);
    let view = h.whole_lines();
    assert!(!view.contains(&h.copy_cursor().unwrap().line));
    // The cursor below the view comes to its last line, and goes up one.
    h.keys("k");
    assert_eq!(h.whole_lines(), view);
    assert_eq!(h.copy_cursor(), Some(at(view.end - 2, 5)));
}

#[gpui::test]
fn copy_mode_lists_its_keys_at_the_bottom_of_the_pane(cx: &mut TestAppContext) {
    let mut h = Harness::open(printing("abc"), cx);
    h.wait_for_text("abc");
    h.draw();
    assert!(h.cx.debug_bounds("terminal-copy-mode-keys").is_none());

    h.keys("cmd-shift-c");
    h.draw();
    let keys =
        h.cx.debug_bounds("terminal-copy-mode-keys")
            .expect("the keys are listed in copy mode");
    let label =
        h.cx.debug_bounds("terminal-copy-mode")
            .expect("the label is shown in copy mode");
    // The list is in the row of the label, left of it.
    assert!(keys.right() <= label.left(), "{keys:?} {label:?}");
    assert!(keys.bottom() >= label.top() && keys.top() <= label.bottom());

    h.keys("escape");
    h.draw();
    assert!(h.cx.debug_bounds("terminal-copy-mode-keys").is_none());
}
