//! A program on the PTY tells how far it is with OSC 9;4, and the
//! terminal keeps it until the program takes it back, a prompt starts, a
//! command ends or the program ends.

use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use benterm_core::{GridSize, Progress, ProgressKind};
use benterm_terminal::{PtyConfig, Screen, Terminal, TerminalConfig};

const TIMEOUT: Duration = Duration::from_secs(10);

struct Harness {
    terminal: Terminal,
    wakes: Receiver<()>,
    screen: Screen,
}

fn sh(script: &str) -> Harness {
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
    Harness {
        terminal: Terminal::spawn(config, waker).unwrap(),
        wakes,
        screen: Screen::default(),
    }
}

impl Harness {
    fn wait_until(&mut self, what: &str, done: impl Fn(&Screen) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.terminal.sync(&mut self.screen);
            if done(&self.screen) {
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(self.wakes.recv_timeout(left).is_ok(), "no {what}");
        }
    }

    fn wait_for(&mut self, marker: &str) {
        self.wait_until(marker, |screen| {
            screen.rows.iter().any(|row| row.text().contains(marker))
        });
    }
}

/// A script that prints `sequences` with printf, then "ok", and stays.
fn script(sequences: &str) -> String {
    format!("printf '{sequences}'; printf ok; sleep 30")
}

fn normal(percent: u8) -> Option<Progress> {
    Some(Progress {
        kind: ProgressKind::Normal,
        percent: Some(percent),
    })
}

#[test]
fn the_terminal_keeps_the_last_progress() {
    let mut h = sh(&script(r"\033]9;4;1;10\007\033]9;4;1;42\007"));
    h.wait_for("ok");
    assert_eq!(h.terminal.osc_progress(), normal(42));
}

#[test]
fn an_error_without_a_percent_keeps_the_percent_before() {
    let mut h = sh(&script(r"\033]9;4;1;30\007\033]9;4;2\007"));
    h.wait_for("ok");
    assert_eq!(
        h.terminal.osc_progress(),
        Some(Progress {
            kind: ProgressKind::Error,
            percent: Some(30),
        })
    );
}

#[test]
fn state_0_takes_the_progress_away() {
    let mut h = sh(&script(r"\033]9;4;1;42\007\033]9;4;0\007"));
    h.wait_for("ok");
    assert_eq!(h.terminal.osc_progress(), None);
}

#[test]
fn a_prompt_takes_the_progress_away() {
    let mut h = sh(&script(r"\033]9;4;1;42\007\033]133;A\007"));
    h.wait_for("ok");
    assert_eq!(h.terminal.osc_progress(), None);
}

#[test]
fn the_end_of_a_command_takes_the_progress_away() {
    let mut h = sh(&script(r"\033]9;4;3\007\033]133;D;0\007"));
    h.wait_for("ok");
    assert_eq!(h.terminal.osc_progress(), None);
}

#[test]
fn the_end_of_the_program_takes_the_progress_away() {
    let mut h = sh(r"printf '\033]9;4;1;42\007'");
    h.wait_until("exit", |screen| screen.exit.is_some());
    assert_eq!(h.terminal.osc_progress(), None);
}

#[test]
fn a_progress_is_no_notification() {
    let mut h = sh(&script(r"\033]9;4;1;42\007\033]9;4;3\007\033]9;4;0\007"));
    h.wait_for("ok");
    let (notifications, _) = h.terminal.take_notifications_and_clipboard_write();
    assert!(notifications.is_empty(), "{notifications:?}");
}
