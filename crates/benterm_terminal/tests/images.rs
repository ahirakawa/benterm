//! The images a program shows with the kitty graphics protocol, as the
//! copy of the screen has them for drawing.

use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use benterm_core::{GridSize, Placement};
use benterm_terminal::{PtyConfig, Screen, Terminal, TerminalConfig};

const TIMEOUT: Duration = Duration::from_secs(10);

/// An image of one red pixel, placed at the cursor: `AQID` is the
/// pixel 1, 2, 3 in base64.
const IMAGE: &str = "\\033_Ga=T,q=2,f=24,s=1,v=1;AQID\\033\\\\";

struct Harness {
    terminal: Terminal,
    wakes: Receiver<()>,
    screen: Screen,
}

/// A terminal of 6 rows and 40 columns whose cells are 10 by 20 pixels,
/// running `script`.
fn sh(script: &str) -> Harness {
    let harness = sh_without_cells(script);
    harness.terminal.set_cell_pixels(10, 20);
    harness
}

fn sh_without_cells(script: &str) -> Harness {
    let (wake_tx, wakes) = mpsc::channel();
    let config = TerminalConfig {
        pty: PtyConfig::command("/bin/sh", ["-c", script]),
        size: GridSize::new(6, 40),
        scrollback_limit: 100,
        colors: None,
        log: None,
    };
    let waker = move || {
        let _ = wake_tx.send(());
    };
    // The output is held back until the size of a cell is told.
    let terminal = Terminal::spawn_held(config, waker).unwrap();
    Harness {
        terminal,
        wakes,
        screen: Screen::default(),
    }
}

impl Harness {
    fn start(&self) {
        self.terminal.release(Vec::new());
    }

    fn wait_until(&mut self, what: &str, done: impl Fn(&Screen) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.terminal.sync(&mut self.screen);
            if done(&self.screen) {
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if self.wakes.recv_timeout(left).is_err() {
                panic!("{what}: not before the timeout; screen: {:?}", self.screen);
            }
        }
    }

    fn only(&self) -> Placement {
        let placements = &self.screen.placements;
        assert_eq!(placements.len(), 1, "{placements:?}");
        placements[0].clone()
    }

    /// The row of the screen the top of `placement` is on.
    fn row_of(&self, placement: &Placement) -> i64 {
        placement.line as i64 - self.screen.images_top_line as i64
    }
}

fn shows(text: &'static str) -> impl Fn(&Screen) -> bool {
    move |screen| screen.rows.iter().any(|row| row.text().contains(text))
}

#[test]
fn a_placed_image_reaches_the_copy_of_the_screen_with_its_pixels() {
    let mut harness = sh(&format!("printf '\\n\\nab{IMAGE}'; sleep 100"));
    harness.start();
    harness.wait_until("the image", |screen| !screen.placements.is_empty());

    let placement = harness.only();
    assert_eq!(harness.row_of(&placement), 2);
    assert_eq!(placement.col, 2);
    let image = harness.screen.images.get(&placement.image).unwrap();
    assert_eq!((image.width, image.height), (1, 1));
    assert_eq!(&image.pixels[..], [1, 2, 3, 255]);
    assert_eq!(harness.terminal.cell_pixels(), Some((10, 20)));
}

#[test]
fn without_the_size_of_a_cell_the_image_is_dropped() {
    let mut harness = sh_without_cells(&format!("printf '{IMAGE}done'; sleep 100"));
    harness.start();
    harness.wait_until("the text", shows("done"));
    assert!(harness.screen.placements.is_empty());
    assert!(harness.screen.images.is_empty());
    assert_eq!(harness.terminal.cell_pixels(), None);
}

#[test]
fn the_image_goes_up_with_the_lines_and_is_dropped_off_the_top() {
    // On the alternate screen, where the rows that leave it are gone.
    let script = format!(
        "stty -echo; printf '\\033[?1049h\\033[3;1H{IMAGE}'; read x; \
         printf '\\033[6;1H\\n'; read x; printf '\\n\\n\\n'; sleep 100"
    );
    let mut harness = sh(&script);
    harness.start();
    harness.wait_until("the image", |screen| !screen.placements.is_empty());
    assert_eq!(harness.row_of(&harness.only()), 2);

    harness.terminal.write(b"\n".to_vec()).unwrap();
    harness.wait_until("a line", |screen| {
        let row = |placement: &Placement| placement.line as i64 - screen.images_top_line as i64;
        screen.placements.len() == 1 && row(&screen.placements[0]) == 1
    });

    harness.terminal.write(b"\n".to_vec()).unwrap();
    harness.wait_until("the image gone", |screen| {
        screen.placements.is_empty() && screen.images.is_empty()
    });
}

#[test]
fn erasing_the_screen_drops_the_image() {
    let script =
        format!("stty -echo; printf '{IMAGE}'; read x; printf '\\033[2Jerased'; sleep 100");
    let mut harness = sh(&script);
    harness.start();
    harness.wait_until("the image", |screen| !screen.placements.is_empty());
    harness.terminal.write(b"\n".to_vec()).unwrap();
    harness.wait_until("the erase", shows("erased"));
    assert!(harness.screen.placements.is_empty());
    assert!(harness.screen.images.is_empty());
}

#[test]
fn a_reset_drops_the_image() {
    let script = format!("stty -echo; printf '{IMAGE}'; read x; printf '\\033creset'; sleep 100");
    let mut harness = sh(&script);
    harness.start();
    harness.wait_until("the image", |screen| !screen.placements.is_empty());
    harness.terminal.write(b"\n".to_vec()).unwrap();
    harness.wait_until("the reset", shows("reset"));
    assert!(harness.screen.placements.is_empty());
    assert!(harness.screen.images.is_empty());
}

#[test]
fn a_smaller_screen_keeps_the_image_on_the_row_of_its_text() {
    let script = format!("stty -echo; printf '\\n\\n\\n\\nab{IMAGE}'; sleep 100");
    let mut harness = sh(&script);
    harness.start();
    harness.wait_until("the image", |screen| !screen.placements.is_empty());
    assert_eq!(harness.row_of(&harness.only()), 4);

    // The rows above the cursor go into the scrollback, and the image
    // goes with its row.
    harness.terminal.resize(GridSize::new(3, 40), (400, 60));
    harness.wait_until("the size", |screen| screen.size.rows == 3);
    let row = harness.row_of(&harness.only());
    assert_eq!(row, i64::from(harness.screen.cursor.row));
    assert!(harness.screen.rows[row as usize].text().starts_with("ab"));
}
