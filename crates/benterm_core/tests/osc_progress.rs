//! How far a program is, as it tells with OSC 9;4 (ConEmu, Windows
//! Terminal): `OSC 9 ; 4 ; state ; percent`.

use std::time::{Duration, Instant};

use benterm_core::{
    AlacrittyCore, GridSize, Progress, ProgressKind, ProgressPacer, TerminalCore, TerminalEvent,
    tab_progress,
};

fn events_after(chunks: &[&[u8]]) -> Vec<TerminalEvent> {
    let mut core = AlacrittyCore::new(GridSize::new(4, 20), 100);
    for chunk in chunks {
        core.feed(chunk);
    }
    core.take_events()
}

fn told(kind: ProgressKind, percent: Option<u8>) -> TerminalEvent {
    TerminalEvent::Progress(Some(Progress { kind, percent }))
}

#[test]
fn a_percent_is_read_with_either_terminator() {
    assert_eq!(
        events_after(&[b"\x1b]9;4;1;42\x07"]),
        [told(ProgressKind::Normal, Some(42))]
    );
    assert_eq!(
        events_after(&[b"\x1b]9;4;1;42\x1b\\"]),
        [told(ProgressKind::Normal, Some(42))]
    );
}

#[test]
fn every_state_is_read() {
    assert_eq!(
        events_after(&[b"\x1b]9;4;0\x07"]),
        [TerminalEvent::Progress(None)]
    );
    assert_eq!(
        events_after(&[b"\x1b]9;4;0;0\x07"]),
        [TerminalEvent::Progress(None)]
    );
    assert_eq!(
        events_after(&[b"\x1b]9;4;2;60\x07"]),
        [told(ProgressKind::Error, Some(60))]
    );
    assert_eq!(
        events_after(&[b"\x1b]9;4;2\x07"]),
        [told(ProgressKind::Error, None)]
    );
    // The state ignores the percent.
    assert_eq!(
        events_after(&[b"\x1b]9;4;3;70\x07"]),
        [told(ProgressKind::Indeterminate, None)]
    );
    assert_eq!(
        events_after(&[b"\x1b]9;4;4;10\x07"]),
        [told(ProgressKind::Paused, Some(10))]
    );
    assert_eq!(
        events_after(&[b"\x1b]9;4;4\x07"]),
        [told(ProgressKind::Paused, None)]
    );
}

#[test]
fn a_percent_above_100_is_100() {
    assert_eq!(
        events_after(&[b"\x1b]9;4;1;250\x07"]),
        [told(ProgressKind::Normal, Some(100))]
    );
    assert_eq!(
        events_after(&[b"\x1b]9;4;1;99999999999999999999999\x07"]),
        [told(ProgressKind::Normal, Some(100))]
    );
}

#[test]
fn a_percent_that_is_no_number_is_dropped() {
    // Without a number, the state that needs one tells nothing.
    for sequence in [
        &b"\x1b]9;4;1;abc\x07"[..],
        b"\x1b]9;4;1;-5\x07",
        b"\x1b]9;4;1;4.5\x07",
        b"\x1b]9;4;1;\x07",
        b"\x1b]9;4;1\x07",
    ] {
        assert_eq!(events_after(&[sequence]), [], "{sequence:?}");
    }
    // The states for which the percent may be left out keep their state.
    assert_eq!(
        events_after(&[b"\x1b]9;4;2;x\x07"]),
        [told(ProgressKind::Error, None)]
    );
}

#[test]
fn an_unknown_state_tells_nothing() {
    for sequence in [
        &b"\x1b]9;4;5;50\x07"[..],
        b"\x1b]9;4;x;50\x07",
        b"\x1b]9;4\x07",
    ] {
        assert_eq!(events_after(&[sequence]), [], "{sequence:?}");
    }
}

#[test]
fn a_progress_is_no_notification() {
    for sequence in [
        &b"\x1b]9;4;1;50\x07"[..],
        b"\x1b]9;4;0\x07",
        b"\x1b]9;4;3\x07",
        b"\x1b]9;4;1;abc\x07",
    ] {
        let events = events_after(&[sequence]);
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, TerminalEvent::Notification { .. })),
            "{sequence:?}: {events:?}"
        );
    }
}

#[test]
fn a_progress_split_across_feeds_is_read_once() {
    assert_eq!(
        events_after(&[b"\x1b]9;4;1;", b"42\x07"]),
        [told(ProgressKind::Normal, Some(42))]
    );
}

#[test]
fn an_error_or_a_pause_without_a_percent_keeps_the_percent_before() {
    let before = Progress {
        kind: ProgressKind::Normal,
        percent: Some(30),
    };
    let error = Progress {
        kind: ProgressKind::Error,
        percent: None,
    };
    assert_eq!(
        error.after(Some(before)),
        Progress {
            kind: ProgressKind::Error,
            percent: Some(30)
        }
    );
    assert_eq!(error.after(None), error);
    let indeterminate = Progress {
        kind: ProgressKind::Indeterminate,
        percent: None,
    };
    assert_eq!(indeterminate.after(Some(before)), indeterminate);
}

fn normal(percent: u8) -> Progress {
    Progress {
        kind: ProgressKind::Normal,
        percent: Some(percent),
    }
}

#[test]
fn the_pacer_shows_the_first_value_at_once_and_later_ones_at_most_every_interval() {
    let start = Instant::now();
    let mut pacer = ProgressPacer::default();
    assert!(pacer.tell(Some(normal(1)), start));
    assert_eq!(pacer.shown(), Some(normal(1)));
    assert_eq!(pacer.due(), None);

    // Many values in a short time: only the last is shown, once the
    // interval is over.
    for (step, percent) in (2..50).enumerate() {
        let now = start + Duration::from_millis(step as u64);
        assert!(!pacer.tell(Some(normal(percent)), now));
    }
    assert_eq!(pacer.shown(), Some(normal(1)));
    let due = pacer.due().expect("a value waits");
    assert_eq!(due, start + ProgressPacer::INTERVAL);
    assert!(!pacer.show_due(due - Duration::from_millis(1)));
    assert!(pacer.show_due(due));
    assert_eq!(pacer.shown(), Some(normal(49)));
    assert_eq!(pacer.due(), None);
    assert!(ProgressPacer::INTERVAL >= Duration::from_millis(200));
}

#[test]
fn the_pacer_takes_the_progress_away_at_once() {
    let start = Instant::now();
    let mut pacer = ProgressPacer::default();
    assert!(pacer.tell(Some(normal(1)), start));
    assert!(pacer.tell(None, start + Duration::from_millis(1)));
    assert_eq!(pacer.shown(), None);
    assert_eq!(pacer.due(), None);
}

#[test]
fn a_tab_shows_an_error_first_then_the_least_percent_then_work_without_one() {
    let error = Progress {
        kind: ProgressKind::Error,
        percent: Some(80),
    };
    let indeterminate = Progress {
        kind: ProgressKind::Indeterminate,
        percent: None,
    };
    let paused = Progress {
        kind: ProgressKind::Paused,
        percent: Some(20),
    };
    assert_eq!(tab_progress([None, None]), None);
    assert_eq!(
        tab_progress([Some(normal(40)), Some(indeterminate), Some(normal(30))]),
        Some(normal(30))
    );
    assert_eq!(
        tab_progress([Some(normal(10)), Some(error), Some(indeterminate)]),
        Some(error)
    );
    assert_eq!(
        tab_progress([Some(indeterminate), None]),
        Some(indeterminate)
    );
    assert_eq!(tab_progress([Some(normal(40)), Some(paused)]), Some(paused));
    // An error without a percent has nothing to show.
    let bare_error = Progress {
        kind: ProgressKind::Error,
        percent: None,
    };
    assert_eq!(tab_progress([Some(bare_error)]), None);
    assert_eq!(
        tab_progress([Some(bare_error), Some(normal(5))]),
        Some(normal(5))
    );
}
