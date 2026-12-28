//! OpenCode and Pi tell their state with OSC 7501 alone: they send no
//! hook Benterm reads, and their screens are not read. The program in
//! front names the agent, and only what the program tells is its state.
//!
//! A program of the same name that tells nothing has no state, however
//! its screen looks. OpenCode tells `idle` once nothing is working or
//! waiting, also right after a turn when it is not set to tell that the
//! turn is done; that is no sign the turn ended well, so it is no state.

use benterm_agent::{AgentState, Detector, WaitReason, builtin};
use benterm_core::{BlockKind, ProgramRecord, ProgramState, ProgramStatus};

mod common;

use common::screen_of;

const PERMISSION: AgentState = AgentState::Waiting(WaitReason::Permission);
const QUESTION: AgentState = AgentState::Waiting(WaitReason::Question);

fn status(state: ProgramState, kind: Option<BlockKind>, app: &str) -> ProgramStatus {
    ProgramStatus {
        state,
        id: None,
        kind,
        progress: None,
        app: Some(app.to_owned()),
        title: None,
        msg: None,
    }
}

/// A detector with `command` in front.
struct Pane {
    detector: Detector,
    serial: u64,
    work: u64,
    working: bool,
    app: &'static str,
}

impl Pane {
    fn with(command: &str, app: &'static str) -> Self {
        let mut detector = Detector::new(builtin());
        detector.observe_front_process(100, &[command.to_owned()]);
        Self {
            detector,
            serial: 0,
            work: 0,
            working: false,
            app,
        }
    }

    fn tell(&mut self, state: ProgramState, kind: Option<BlockKind>) {
        let began = state == ProgramState::Working && !self.working;
        self.working = state == ProgramState::Working;
        self.serial += 1;
        self.work += u64::from(began);
        let record = ProgramRecord {
            status: status(state, kind, self.app),
            serial: self.serial,
            work: self.work,
        };
        self.detector.observe_program(Some(&record));
    }

    fn agent(&self) -> Option<&'static str> {
        self.detector.agent().map(|definition| definition.id)
    }

    fn state(&self) -> AgentState {
        self.detector.state()
    }
}

#[test]
fn opencode_and_pi_are_named_by_the_program_in_front() {
    for (command, id, name) in [
        ("opencode", "opencode", "OpenCode"),
        ("opencode2", "opencode", "OpenCode"),
        ("pi", "pi", "Pi"),
    ] {
        let pane = Pane::with(command, "x");
        assert_eq!(pane.agent(), Some(id), "{command}");
        assert_eq!(pane.detector.agent().unwrap().name, name);
        assert_eq!(pane.state(), AgentState::Unknown, "{command}");
    }
    // As npm starts them, under node.
    let mut detector = Detector::new(builtin());
    detector.observe_front_process(
        100,
        &["node".to_owned(), "/home/u/.npm-global/bin/pi".to_owned()],
    );
    assert_eq!(detector.agent().map(|definition| definition.id), Some("pi"));
}

#[test]
fn each_state_opencode_tells_is_its_state() {
    use ProgramState::{Blocked, Done, Error, Working};
    for (state, kind, expected) in [
        (Working, None, AgentState::Working),
        (Blocked, Some(BlockKind::Permission), PERMISSION),
        (Blocked, Some(BlockKind::Question), QUESTION),
        // With "terminal-results" set in its settings.
        (Done, None, AgentState::Done),
        (Error, None, AgentState::Error),
    ] {
        let mut pane = Pane::with("opencode", "opencode");
        pane.tell(Working, None);
        pane.tell(state, kind);
        assert_eq!(pane.state(), expected, "{state:?} {kind:?}");
        assert_eq!(pane.agent(), Some("opencode"));
    }
}

#[test]
fn each_state_pi_tells_is_its_state() {
    use ProgramState::{Blocked, Done, Error, Idle, Working};
    for (state, kind, expected) in [
        (Working, None, AgentState::Working),
        // A dialog of an extension that asks to allow something.
        (Blocked, Some(BlockKind::Permission), PERMISSION),
        (Blocked, Some(BlockKind::Question), QUESTION),
        (Blocked, Some(BlockKind::Auth), QUESTION),
        (Done, None, AgentState::Done),
        (Error, None, AgentState::Error),
        // At start-up, and after a run the user cancelled.
        (Idle, None, AgentState::Done),
    ] {
        let mut pane = Pane::with("pi", "pi");
        pane.tell(Working, None);
        pane.tell(state, kind);
        assert_eq!(pane.state(), expected, "{state:?} {kind:?}");
        assert_eq!(pane.agent(), Some("pi"));
    }
}

/// Without "terminal-results", OpenCode tells `idle` when its turn is
/// over, which may have gone well or not.
#[test]
fn opencode_at_idle_is_neither_working_nor_done() {
    let mut pane = Pane::with("opencode", "opencode");
    pane.tell(ProgramState::Idle, None);
    assert_eq!(pane.state(), AgentState::Unknown, "at start-up");
    pane.tell(ProgramState::Working, None);
    assert_eq!(pane.state(), AgentState::Working);
    pane.tell(ProgramState::Idle, None);
    assert_eq!(pane.state(), AgentState::Unknown, "after a turn");
}

/// The record came before the program in front was read.
#[test]
fn opencode_at_idle_told_before_it_was_named_is_no_state() {
    let mut detector = Detector::new(builtin());
    let record = ProgramRecord {
        status: status(ProgramState::Idle, None, "opencode"),
        serial: 1,
        work: 0,
    };
    detector.observe_program(Some(&record));
    detector.observe_front_process(100, &["opencode".to_owned()]);
    assert_eq!(
        detector.agent().map(|definition| definition.id),
        Some("opencode")
    );
    assert_eq!(detector.state(), AgentState::Unknown);
}

/// Another program that goes by the same name, or an OpenCode or Pi
/// that does not tell its state, as behind tmux.
#[test]
fn a_program_of_the_same_name_that_tells_nothing_has_no_state() {
    let screens: &[&[&str]] = &[
        &["❯ ", "  ? for shortcuts"],
        &["• Working (3s • esc to interrupt)", "› "],
        &[
            "Do you want to proceed?",
            "❯ 1. Yes",
            "Esc to cancel · Tab to amend",
        ],
        &["> ", "esc to cancel"],
    ];
    for command in ["opencode", "pi"] {
        for lines in screens {
            let mut detector = Detector::new(builtin());
            detector.observe_front_process(100, &[command.to_owned()]);
            let screen = screen_of(lines);
            let start = std::time::Instant::now();
            detector.observe_screen(&screen, start);
            detector.observe_screen(&screen, start + Detector::DEFAULT_SETTLE * 4);
            assert_eq!(detector.state(), AgentState::Unknown, "{command} {lines:?}");
        }
    }
}

/// When the program takes back what it told, nothing is left.
#[test]
fn what_the_program_took_back_leaves_no_state() {
    for (command, app) in [("opencode", "opencode"), ("pi", "pi")] {
        let mut pane = Pane::with(command, app);
        pane.tell(ProgramState::Working, None);
        pane.detector.observe_program(None);
        assert_eq!(pane.state(), AgentState::Unknown, "{command}");
    }
}
