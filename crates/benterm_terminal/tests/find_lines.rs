//! Searching a terminal from another thread, as the search of all panes
//! does: the UI must not wait for the terminal's state for as long as the
//! search takes, and the time it takes for many long scrollbacks is
//! measured.

use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use benterm_core::GridSize;
use benterm_terminal::{PtyConfig, Screen, Terminal, TerminalConfig};

const TIMEOUT: Duration = Duration::from_secs(120);

/// Starts a terminal of 50 rows of 200 columns that keeps 10,000 rows
/// above its screen and prints `lines` lines, every 100th with `needle`,
/// then `done`.
fn printing(lines: usize) -> (Terminal, Receiver<()>) {
    let script = format!(
        r#"awk 'BEGIN {{ for (i = 0; i < {lines}; i++) {{ if (i % 100 == 0) printf "line %d needle and some more words to make it longer\r\n", i; else printf "line %d with some words on it that are not what is looked for\r\n", i }} printf "done" }}'; sleep 100"#
    );
    let config = TerminalConfig {
        pty: PtyConfig::command("/bin/sh", ["-c", script.as_str()]),
        size: GridSize::new(50, 200),
        scrollback_limit: 10_000,
        colors: None,
        log: None,
    };
    let (wake_tx, wakes) = mpsc::channel();
    let terminal = Terminal::spawn(config, move || {
        let _ = wake_tx.send(());
    })
    .unwrap();
    (terminal, wakes)
}

fn wait_done(terminal: &Terminal, wakes: &Receiver<()>) {
    let started = Instant::now();
    let mut screen = Screen::default();
    loop {
        terminal.sync(&mut screen);
        if screen.rows.iter().any(|row| row.text().starts_with("done")) {
            return;
        }
        assert!(started.elapsed() < TIMEOUT, "the output was not read");
        let _ = wakes.recv_timeout(Duration::from_millis(10));
    }
}

#[test]
fn the_ui_gets_the_lock_while_another_thread_searches_the_scrollback() {
    let (terminal, wakes) = printing(10_000);
    wait_done(&terminal, &wakes);

    let reader = terminal.reader();
    let search = thread::spawn(move || {
        let started = Instant::now();
        let mut found = 0;
        // Several times over, so that the UI asks while it searches.
        for _ in 0..5 {
            found = reader.find_lines("needle", false, 1000, &|| false).total;
        }
        (found, started.elapsed())
    });
    let mut screen = Screen::default();
    let mut longest = Duration::ZERO;
    while !search.is_finished() {
        let asked = Instant::now();
        terminal.sync_if_ready(&mut screen, true);
        longest = longest.max(asked.elapsed());
        thread::sleep(Duration::from_millis(1));
    }
    let (found, total) = search.join().unwrap();
    assert_eq!(found, 100);
    // One hold of the lock copies a few hundred rows. The bound is loose,
    // for a slow machine and an unoptimized build.
    assert!(
        longest < Duration::from_millis(200).min(total / 4),
        "the UI waited {longest:?} of the {total:?} the searches took"
    );
}

/// Measures the search of 20 terminals of 10,000 rows of scrollback each,
/// as the search of all panes searches them one after another on a thread
/// of its own. Run with `cargo test --release -p benterm_terminal --test
/// find_lines -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, not a check"]
fn measure_the_search_of_many_long_scrollbacks() {
    const TERMINALS: usize = 20;
    let terminals: Vec<_> = (0..TERMINALS).map(|_| printing(10_000)).collect();
    for (terminal, wakes) in &terminals {
        wait_done(terminal, wakes);
    }
    let readers: Vec<_> = terminals
        .iter()
        .map(|(terminal, _)| terminal.reader())
        .collect();
    for query in ["needle", "line 99", "e", "no-such-text"] {
        let mut times = Vec::new();
        let mut found = 0;
        let mut longest_wait = Duration::ZERO;
        for _ in 0..5 {
            let readers = readers.clone();
            let query = query.to_owned();
            let search = thread::spawn(move || {
                let started = Instant::now();
                let found = readers
                    .iter()
                    .map(|reader| reader.find_lines(&query, false, 1000, &|| false).total)
                    .sum::<usize>();
                (found, started.elapsed())
            });
            // The UI draws the first terminal meanwhile.
            let mut screen = Screen::default();
            while !search.is_finished() {
                let asked = Instant::now();
                terminals[0].0.sync_if_ready(&mut screen, true);
                longest_wait = longest_wait.max(asked.elapsed());
                thread::sleep(Duration::from_millis(1));
            }
            let (total, took) = search.join().unwrap();
            found = total;
            times.push(took);
        }
        times.sort();
        println!(
            "{query:?}: {found} lines in {TERMINALS} terminals of 10,000 rows; \
             median {:?}, slowest {:?}; the UI waited at most {longest_wait:?}",
            times[times.len() / 2],
            times[times.len() - 1]
        );
    }
}
