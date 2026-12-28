//! Images a program shows with the kitty graphics protocol, drawn on the
//! cells they were placed at, and the settings that turn them off.

use std::time::{Duration, Instant};

use benterm_config::{ConfigEvent, parse};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::theme::Theme;
use benterm_ui::{BentermWindow, PaneGrid, TerminalView, bind_keys, open_terminal_window};
use gpui::{
    Bounds, Entity, Pixels, TestAppContext, VisualTestContext, WindowHandle, point, px, size,
};

/// One pixel, stretched over two columns and one row. `AQID` is the
/// pixel 1, 2, 3 in base64.
const IMAGE: &str = r"\033_Ga=T,q=2,f=24,s=1,v=1,c=2,r=1;AQID\033\\";

/// How many lines of the screen and the scrollback above it are looked
/// in for what a program printed.
const SCROLLBACK_LOOKED_AT: usize = 200;

struct Harness {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
}

impl Harness {
    /// A window whose pane runs `script` with the settings `config`.
    fn open(script: &str, config: &str, cx: &mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let feed = ConfigFeed::new(parse(config).unwrap());
        let pty = PtyConfig::command("/bin/sh", ["-c", script]);
        let window = cx.update(|cx| open_terminal_window(pty, feed, cx)).unwrap();
        let mut harness = Self {
            window,
            cx: VisualTestContext::from_window(window.into(), cx),
        };
        harness.cx.update(|window, _| window.activate_window());
        harness.wait_for_text("READY");
        harness
    }

    fn grid(&mut self) -> Entity<PaneGrid> {
        self.window
            .update(&mut self.cx, |root, _, cx| root.grid(cx))
            .unwrap()
    }

    fn terminal(&mut self) -> Entity<TerminalView> {
        let grid = self.grid();
        let pane = grid.read_with(&self.cx, |grid, _| grid.focused());
        grid.read_with(&self.cx, |grid, _| grid.terminal(pane).cloned())
            .unwrap()
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        self.cx.run_until_parked();
    }

    /// Waits until the program has printed `text`, on the screen or in
    /// the scrollback. The program prints before its pane has a size, on
    /// the 24 rows a terminal starts with; a pane of fewer rows takes the
    /// top rows of those into the scrollback when the cursor is on the
    /// last one.
    fn wait_for_text(&mut self, text: &str) {
        let terminal = self.terminal();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.draw();
            let shown = terminal.read_with(&self.cx, |view, _| {
                view.text(Some(SCROLLBACK_LOOKED_AT)).contains(text)
            });
            if shown {
                return;
            }
            assert!(Instant::now() < deadline, "{text:?} is not printed");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn type_line(&mut self) {
        let terminal = self.terminal();
        terminal.read_with(&self.cx, |view, _| assert!(view.send_text("\n")));
    }

    /// The images drawn in the last frame: where the part of the image
    /// goes, and the part of that drawn.
    fn drawn(&mut self) -> Vec<(Bounds<Pixels>, Bounds<Pixels>)> {
        self.draw();
        let terminal = self.terminal();
        terminal.read_with(&self.cx, |view, _| view.drawn_images())
    }

    /// The cells from `col` on the `row`th row of the pane on view, `cols`
    /// wide and `rows` high.
    fn cells(&mut self, row: usize, col: usize, rows: usize, cols: usize) -> Bounds<Pixels> {
        let grid = self.grid();
        let pane = grid.read_with(&self.cx, |grid, _| grid.pane_bounds()[0].1);
        let cell = self
            .terminal()
            .read_with(&self.cx, |view, _| view.cell_size());
        let padding = px(Theme::default().terminal.padding);
        Bounds::new(
            pane.origin
                + point(
                    padding + cell.width * col as f32,
                    padding + cell.height * row as f32,
                ),
            size(cell.width * cols as f32, cell.height * rows as f32),
        )
    }

    fn cell_pixels(&mut self) -> Option<(u32, u32)> {
        let terminal = self.terminal();
        terminal.read_with(&self.cx, |view, _| view.cell_pixels())
    }

    fn save(&mut self, text: &str) {
        let event = ConfigEvent::Applied(parse(text).unwrap());
        self.window
            .update(&mut self.cx, |root, _, cx| root.apply_config(event, cx))
            .unwrap();
        self.draw();
    }
}

fn near(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let close = |a: Pixels, b: Pixels| (f32::from(a) - f32::from(b)).abs() < 0.01;
    close(a.origin.x, b.origin.x)
        && close(a.origin.y, b.origin.y)
        && close(a.size.width, b.size.width)
        && close(a.size.height, b.size.height)
}

#[gpui::test]
fn an_image_is_drawn_on_the_cells_it_was_placed_at(cx: &mut TestAppContext) {
    let script = format!("printf '\\r\\n\\r\\nab{IMAGE}READY'; sleep 100");
    let mut harness = Harness::open(&script, "", cx);
    let drawn = harness.drawn();
    assert_eq!(drawn.len(), 1, "{drawn:?}");
    let cells = harness.cells(2, 2, 1, 2);
    assert!(near(drawn[0].0, cells), "{drawn:?} is not on {cells:?}");
    assert!(near(drawn[0].1, cells), "{drawn:?} is not on {cells:?}");
}

#[gpui::test]
fn an_image_scrolled_back_to_is_drawn_on_the_row_of_its_line(cx: &mut TestAppContext) {
    let script = format!(
        "stty -echo; printf 'ab{IMAGE}READY'; read x; \
         i=0; while [ $i -lt 60 ]; do printf '\\r\\nline %s' $i; i=$((i+1)); done; \
         printf '\\r\\nDONE'; sleep 100"
    );
    let mut harness = Harness::open(&script, "", cx);
    harness.type_line();
    harness.wait_for_text("DONE");
    // The line of the image is in the scrollback now.
    assert_eq!(harness.drawn(), Vec::new());

    let terminal = harness.terminal();
    let line = terminal.read_with(&harness.cx, |view, _| view.screen().placements[0].line);
    terminal.update(&mut harness.cx, |view, cx| view.show_line(line, cx));
    let rows = terminal.read_with(&harness.cx, |view, _| view.rows_on_view());
    let row = rows.iter().position(|row| row.starts_with("ab")).unwrap();
    let drawn = harness.drawn();
    assert_eq!(drawn.len(), 1, "{drawn:?}");
    let cells = harness.cells(row, 2, 1, 2);
    assert!(near(drawn[0].0, cells), "{drawn:?} is not on {cells:?}");
}

#[gpui::test]
fn an_image_is_drawn_only_inside_the_terminal(cx: &mut TestAppContext) {
    // Far wider and taller than the screen, from its last row.
    let image = r"\033_Ga=T,q=2,f=24,s=1,v=1,c=1000,r=50,C=1;AQID\033\\";
    let script = format!("printf 'READY\\033[999;1H{image}'; sleep 100");
    let mut harness = Harness::open(&script, "", cx);
    let size = harness
        .terminal()
        .read_with(&harness.cx, |view, _| view.screen().size);
    let area = harness.cells(0, 0, usize::from(size.rows), usize::from(size.cols));
    let drawn = harness.drawn();
    assert_eq!(drawn.len(), 1, "{drawn:?}");
    let (whole, part) = drawn[0];
    assert!(whole.size.width > area.size.width);
    assert!(
        near(part.intersect(&area), part),
        "{part:?} is outside {area:?}"
    );
    assert!(
        near(part, whole.intersect(&area)),
        "{part:?} is not all of {whole:?} inside"
    );
}

#[gpui::test]
fn a_new_size_of_text_tells_the_terminal_the_new_size_of_a_cell(cx: &mut TestAppContext) {
    let mut harness = Harness::open("printf READY; sleep 100", "", cx);
    let before = harness.cell_pixels().expect("images are on");
    harness.cx.simulate_keystrokes("cmd-=");
    harness.draw();
    let after = harness.cell_pixels().expect("images are on");
    assert!(after.1 > before.1, "{before:?} then {after:?}");
}

#[gpui::test]
fn turned_off_in_the_settings_images_are_dropped_as_before(cx: &mut TestAppContext) {
    let script = format!("printf '{IMAGE}READY'; sleep 100");
    let mut harness = Harness::open(&script, "[terminal]\nimages = false\n", cx);
    assert_eq!(harness.cell_pixels(), None);
    assert_eq!(harness.drawn(), Vec::new());
    let terminal = harness.terminal();
    terminal.read_with(&harness.cx, |view, _| {
        assert!(view.screen().placements.is_empty());
        // The sequence left nothing on the screen.
        assert!(view.text(None).trim_start().starts_with("READY"));
    });
}

#[gpui::test]
fn turning_images_off_takes_the_drawn_ones_away(cx: &mut TestAppContext) {
    let script = format!("printf '{IMAGE}READY'; sleep 100");
    let mut harness = Harness::open(&script, "", cx);
    assert_eq!(harness.drawn().len(), 1);
    harness.save("[terminal]\nimages = false\n");
    assert_eq!(harness.cell_pixels(), None);
    assert_eq!(harness.drawn(), Vec::new());
}
