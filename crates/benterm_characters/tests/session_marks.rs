//! The marks the app gives the sessions that are not bots: the kind of
//! agent picks the shape, and each session has a color and a small
//! pattern of its own. Fifty sessions have fifty marks, a session keeps
//! its mark while others come and go, and a mark kept in the session
//! file is the one shown again.

use std::collections::HashSet;

use benterm_characters::session_mark::{COLORS, PATTERNS, SLOTS, SessionMark, SessionMarks, Shape};

#[test]
fn there_are_enough_marks_for_fifty_sessions_of_one_kind() {
    // Counted before choosing them: the mock had 48, and 50 sessions
    // had four pairs alike.
    assert_eq!(SLOTS, COLORS * PATTERNS.len());
    const { assert!(SLOTS >= 50) };
    let names: HashSet<String> = (0..SLOTS)
        .map(|slot| SessionMark::new(Shape::Circle, slot).name())
        .collect();
    assert_eq!(names.len(), SLOTS);
}

#[test]
fn the_kind_of_agent_picks_the_shape() {
    assert_eq!(Shape::of_agent(Some("claude")), Shape::Circle);
    assert_eq!(Shape::of_agent(Some("codex")), Shape::RoundedSquare);
    assert_eq!(Shape::of_agent(Some("antigravity")), Shape::Triangle);
    assert_eq!(Shape::of_agent(Some("other")), Shape::Diamond);
    assert_eq!(Shape::of_agent(None), Shape::Diamond);
}

fn counted(marks: &[SessionMark]) -> usize {
    marks
        .iter()
        .map(|mark| mark.name())
        .collect::<HashSet<_>>()
        .len()
}

#[test]
fn fifty_sessions_of_one_kind_have_fifty_marks() {
    let mut marks = SessionMarks::new();
    let sessions: Vec<(u64, Shape)> = (0..50).map(|id| (id, Shape::Circle)).collect();
    let given = marks.assign(&sessions);
    assert_eq!(given.len(), 50);
    assert_eq!(counted(&given), 50);
}

#[test]
fn fifty_sessions_of_mixed_kinds_have_fifty_marks() {
    let shapes = [Shape::Circle, Shape::RoundedSquare, Shape::Triangle];
    let mut marks = SessionMarks::new();
    let sessions: Vec<(u64, Shape)> = (0..50).map(|id| (id, shapes[id as usize % 3])).collect();
    let given = marks.assign(&sessions);
    assert_eq!(counted(&given), 50);
    // Not only the shapes tell them apart: no two have the same color
    // and pattern either.
    let slots: HashSet<usize> = given.iter().map(|mark| mark.slot()).collect();
    assert_eq!(slots.len(), 50);
}

#[test]
fn fifty_sessions_that_came_one_at_a_time_have_fifty_marks() {
    let mut marks = SessionMarks::new();
    let mut sessions = Vec::new();
    for id in 0..50u64 {
        sessions.push((id, Shape::RoundedSquare));
        marks.assign(&sessions);
    }
    assert_eq!(counted(&marks.assign(&sessions)), 50);
}

#[test]
fn the_same_sessions_get_the_same_marks() {
    let sessions: Vec<(u64, Shape)> = (0..8).map(|id| (id, Shape::Triangle)).collect();
    let first = SessionMarks::new().assign(&sessions);
    let again = SessionMarks::new().assign(&sessions);
    assert_eq!(first, again);
    // Fixed, so that a mark does not change with a new build.
    assert_eq!(first[0].name(), FIRST_MARK);
    assert_eq!(first[1].name(), SECOND_MARK);
}

const FIRST_MARK: &str = "triangle-1-dot";
const SECOND_MARK: &str = "triangle-2-ring";

#[test]
fn a_session_keeps_its_mark_while_others_come_and_go() {
    let mut marks = SessionMarks::new();
    let before = marks.assign(&[(1, Shape::Circle), (2, Shape::Circle), (3, Shape::Circle)]);
    marks.retain(|id| *id != 1);
    let after = marks.assign(&[(2, Shape::Circle), (3, Shape::Circle), (4, Shape::Circle)]);
    assert_eq!(after[0], before[1]);
    assert_eq!(after[1], before[2]);
    // The newcomer takes the mark the closed session left.
    assert_eq!(after[2], before[0]);
}

#[test]
fn a_session_without_a_row_for_a_while_keeps_its_mark() {
    let mut marks = SessionMarks::new();
    let before = marks.assign(&[(1, Shape::Circle), (2, Shape::Circle)]);
    // The agent of 1 has stopped, but its pane is still there.
    let other = marks.assign(&[(2, Shape::Circle), (3, Shape::Circle)]);
    assert_ne!(other[1], before[0]);
    let again = marks.assign(&[(1, Shape::Circle), (2, Shape::Circle), (3, Shape::Circle)]);
    assert_eq!(again[0], before[0]);
}

#[test]
fn a_mark_from_the_session_file_is_shown_again() {
    let mut first = SessionMarks::new();
    let given = first.assign(&[(10, Shape::Circle), (11, Shape::RoundedSquare)]);
    // As the file keeps them, under the new ids of the panes.
    let mut restored = SessionMarks::new();
    restored.keep(20, first.slot(&10).unwrap());
    restored.keep(21, first.slot(&11).unwrap());
    // In another order, and with a new session first.
    let again = restored.assign(&[
        (22, Shape::Circle),
        (21, Shape::RoundedSquare),
        (20, Shape::Circle),
    ]);
    assert_eq!(again[1], given[1]);
    assert_eq!(again[2], given[0]);
    assert_ne!(again[0].slot(), given[0].slot());
    assert_ne!(again[0].slot(), given[1].slot());
}

#[test]
fn a_mark_follows_the_kind_the_agent_has_now() {
    let mut marks = SessionMarks::new();
    let claude = marks.assign(&[(1, Shape::Circle)]);
    let codex = marks.assign(&[(1, Shape::RoundedSquare)]);
    assert_eq!(codex[0].shape, Shape::RoundedSquare);
    assert_eq!(codex[0].slot(), claude[0].slot());
}

/// Which of the pixels of a square `side` pixels wide the outline of
/// `shape` covers, by the middle of each pixel.
fn covered(shape: Shape, side: usize) -> Vec<bool> {
    let outline = shape.outline();
    let mut pixels = Vec::new();
    for y in 0..side {
        for x in 0..side {
            let unit = 16. / side as f32;
            let at = ((x as f32 + 0.5) * unit, (y as f32 + 0.5) * unit);
            pixels.push(inside(&outline, at));
        }
    }
    pixels
}

fn inside(polygon: &[(f32, f32)], (x, y): (f32, f32)) -> bool {
    let mut odd = false;
    let mut last = polygon[polygon.len() - 1];
    for &point in polygon {
        let ((x0, y0), (x1, y1)) = (last, point);
        if (y0 > y) != (y1 > y) && x < x0 + (y - y0) / (y1 - y0) * (x1 - x0) {
            odd = !odd;
        }
        last = point;
    }
    odd
}

#[test]
fn the_shapes_differ_in_many_pixels_at_sixteen() {
    let shapes = [
        Shape::Circle,
        Shape::RoundedSquare,
        Shape::Triangle,
        Shape::Diamond,
    ];
    for (at, a) in shapes.iter().enumerate() {
        for b in &shapes[at + 1..] {
            let differ = covered(*a, 16)
                .iter()
                .zip(covered(*b, 16))
                .filter(|(a, b)| **a != *b)
                .count();
            assert!(differ >= 12, "{a:?} and {b:?} differ in {differ} pixels");
        }
    }
}

#[test]
fn the_patterns_sit_inside_their_shape() {
    for shape in [
        Shape::Circle,
        Shape::RoundedSquare,
        Shape::Triangle,
        Shape::Diamond,
    ] {
        let outline = shape.outline();
        for pattern in PATTERNS {
            for piece in pattern.pieces(shape) {
                for point in piece.points() {
                    assert!(
                        inside(&outline, *point),
                        "{pattern:?} at {point:?} is outside {shape:?}"
                    );
                }
            }
        }
    }
}
