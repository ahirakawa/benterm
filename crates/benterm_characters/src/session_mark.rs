//! The marks the app gives the sessions that are not bots. A mark is
//! flat: the kind of agent picks its shape, and each session has one of
//! [`COLORS`] colors of the theme and one of the [`PATTERNS`] cut into
//! the shape. A color and a pattern make a slot, and there are
//! [`SLOTS`] of them.
//!
//! A new session takes the first slot no other session holds, in an
//! order that changes the color and the pattern from one to the next,
//! so that no two sessions are alike until every slot is taken. A
//! session keeps its slot until it is forgotten, and the session file
//! keeps it for the next start.
//!
//! The shapes and the patterns are given in sixteenths of the side of
//! the mark, from the top left.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

/// How many colors a mark is drawn in: the colors of the workspaces of
/// the theme.
pub const COLORS: usize = 6;

/// The patterns, in the order of the slots.
pub const PATTERNS: [Pattern; 10] = [
    Pattern::Dot,
    Pattern::Ring,
    Pattern::Bar,
    Pattern::Pillar,
    Pattern::Cross,
    Pattern::Plus,
    Pattern::Pair,
    Pattern::Stack,
    Pattern::Square,
    Pattern::Chevron,
];

/// How many sessions can have marks of the same shape that are not
/// alike.
pub const SLOTS: usize = COLORS * PATTERNS.len();

/// How far apart, in [`slot`](SessionMark::slot)s, the slots new
/// sessions take one after another are. It shares no factor with
/// [`SLOTS`], so every slot is taken once before any again, and the
/// color and the pattern change at each step.
const STEP: usize = 7;

/// The shape of a mark, by the kind of the agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shape {
    /// Claude Code.
    Circle,
    /// Codex.
    RoundedSquare,
    /// Antigravity.
    Triangle,
    /// Any other agent or program.
    Diamond,
}

/// The small figure cut into the shape of a mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pattern {
    Dot,
    Ring,
    Bar,
    Pillar,
    Cross,
    Plus,
    Pair,
    Stack,
    Square,
    Chevron,
}

/// A part of a pattern: an area to fill, or a line to stroke.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Fill(Vec<(f32, f32)>),
    /// The points, and whether the line closes.
    Line(Vec<(f32, f32)>, bool),
}

/// The mark of a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SessionMark {
    pub shape: Shape,
    /// Which of the [`COLORS`] it is drawn in, from 0.
    pub color: usize,
    pub pattern: Pattern,
}

/// The points of a circle around `center` of `radius`, `count` of them.
fn round(center: (f32, f32), radius: f32, count: usize) -> Vec<(f32, f32)> {
    (0..count)
        .map(|at| {
            let angle = at as f32 / count as f32 * std::f32::consts::TAU;
            (
                center.0 + radius * angle.cos(),
                center.1 + radius * angle.sin(),
            )
        })
        .collect()
}

impl Shape {
    /// The shape of the agent named `agent` in its hooks.
    pub fn of_agent(agent: Option<&str>) -> Self {
        match agent {
            Some("claude") => Self::Circle,
            Some("codex") => Self::RoundedSquare,
            Some("antigravity") => Self::Triangle,
            _ => Self::Diamond,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Circle => "circle",
            Self::RoundedSquare => "rounded-square",
            Self::Triangle => "triangle",
            Self::Diamond => "diamond",
        }
    }

    /// The outline of the shape, to be filled.
    pub fn outline(self) -> Vec<(f32, f32)> {
        match self {
            Self::Circle => round((8., 8.), 5.6, 32),
            Self::RoundedSquare => {
                // Each corner a quarter of a circle of 2 around its
                // middle, from the side before to the side after.
                let (low, high, radius) = (3.2, 12.8, 2.);
                let corners = [
                    (high - radius, high - radius),
                    (low + radius, high - radius),
                    (low + radius, low + radius),
                    (high - radius, low + radius),
                ];
                let mut points = Vec::new();
                for (at, (x, y)) in corners.into_iter().enumerate() {
                    for step in 0..=4 {
                        let angle = (at as f32 + step as f32 / 4.) * std::f32::consts::FRAC_PI_2;
                        points.push((x + radius * angle.cos(), y + radius * angle.sin()));
                    }
                }
                points
            }
            Self::Triangle => vec![(8., 2.4), (14., 13.), (2., 13.)],
            Self::Diamond => vec![(8., 2.), (14., 8.), (8., 14.), (2., 8.)],
        }
    }

    /// Where a pattern is put in the shape: lower in a triangle, whose
    /// room is at the bottom.
    fn middle(self) -> (f32, f32) {
        match self {
            Self::Triangle => (8., 9.6),
            _ => (8., 8.),
        }
    }
}

impl Pattern {
    pub fn name(self) -> &'static str {
        match self {
            Self::Dot => "dot",
            Self::Ring => "ring",
            Self::Bar => "bar",
            Self::Pillar => "pillar",
            Self::Cross => "cross",
            Self::Plus => "plus",
            Self::Pair => "pair",
            Self::Stack => "stack",
            Self::Square => "square",
            Self::Chevron => "chevron",
        }
    }

    /// The parts of the pattern in `shape`. A line is stroked a
    /// sixteenth and a half wide.
    pub fn pieces(self, shape: Shape) -> Vec<Piece> {
        let (x, y) = shape.middle();
        let rect = |w: f32, h: f32| {
            Piece::Fill(vec![
                (x - w / 2., y - h / 2.),
                (x + w / 2., y - h / 2.),
                (x + w / 2., y + h / 2.),
                (x - w / 2., y + h / 2.),
            ])
        };
        match self {
            Self::Dot => vec![Piece::Fill(round((x, y), 1.8, 16))],
            Self::Ring => vec![Piece::Line(round((x, y), 2., 16), true)],
            Self::Bar => vec![rect(5., 1.6)],
            Self::Pillar => vec![rect(1.6, 5.)],
            Self::Cross => vec![
                Piece::Line(vec![(x - 1.8, y - 1.8), (x + 1.8, y + 1.8)], false),
                Piece::Line(vec![(x + 1.8, y - 1.8), (x - 1.8, y + 1.8)], false),
            ],
            Self::Plus => vec![
                Piece::Line(vec![(x - 2.4, y), (x + 2.4, y)], false),
                Piece::Line(vec![(x, y - 2.4), (x, y + 2.4)], false),
            ],
            Self::Pair => vec![
                Piece::Fill(round((x - 1.8, y), 1.1, 12)),
                Piece::Fill(round((x + 1.8, y), 1.1, 12)),
            ],
            Self::Stack => vec![
                Piece::Fill(round((x, y - 1.8), 1.1, 12)),
                Piece::Fill(round((x, y + 1.8), 1.1, 12)),
            ],
            Self::Square => vec![rect(3.2, 3.2)],
            Self::Chevron => vec![Piece::Line(
                vec![(x - 2.2, y - 1.), (x, y + 1.2), (x + 2.2, y - 1.)],
                false,
            )],
        }
    }
}

impl Piece {
    pub fn points(&self) -> &[(f32, f32)] {
        match self {
            Self::Fill(points) | Self::Line(points, _) => points,
        }
    }
}

impl SessionMark {
    /// The mark of `shape` in `slot`, which is taken modulo [`SLOTS`].
    pub fn new(shape: Shape, slot: usize) -> Self {
        let slot = slot % SLOTS;
        Self {
            shape,
            color: slot % COLORS,
            pattern: PATTERNS[slot / COLORS],
        }
    }

    /// The color and the pattern as one number, below [`SLOTS`].
    pub fn slot(self) -> usize {
        let pattern = PATTERNS
            .iter()
            .position(|pattern| *pattern == self.pattern)
            .unwrap_or(0);
        pattern * COLORS + self.color
    }

    /// The shape, the color counted from 1 and the pattern, as in
    /// `circle-1-dot`.
    pub fn name(self) -> String {
        format!(
            "{}-{}-{}",
            self.shape.name(),
            self.color + 1,
            self.pattern.name()
        )
    }
}

/// The slots the sessions of a window hold, by an id of the session's
/// own.
#[derive(Clone, Debug)]
pub struct SessionMarks<K> {
    held: HashMap<K, usize>,
}

impl<K> Default for SessionMarks<K> {
    fn default() -> Self {
        Self {
            held: HashMap::new(),
        }
    }
}

impl<K: Clone + Eq + Hash> SessionMarks<K> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Gives `id` the slot `slot`, as the session file had it.
    pub fn keep(&mut self, id: K, slot: usize) {
        self.held.insert(id, slot % SLOTS);
    }

    /// The slot `id` holds, if it holds one.
    pub fn slot(&self, id: &K) -> Option<usize> {
        self.held.get(id).copied()
    }

    /// Forgets the slots of the ids `keeps` is false for, which other
    /// sessions may take then.
    pub fn retain(&mut self, mut keeps: impl FnMut(&K) -> bool) {
        self.held.retain(|id, _| keeps(id));
    }

    /// The marks of `sessions`, each an id and the shape of its agent
    /// now, in their order. A session that holds no slot takes one: the
    /// first, in steps of [`STEP`], that no session holds, or the first
    /// of all when every one is held.
    pub fn assign(&mut self, sessions: &[(K, Shape)]) -> Vec<SessionMark> {
        let mut taken: HashSet<usize> = self.held.values().copied().collect();
        sessions
            .iter()
            .map(|(id, shape)| {
                if let Some(slot) = self.held.get(id) {
                    return SessionMark::new(*shape, *slot);
                }
                let slot = (0..SLOTS)
                    .map(|at| at * STEP % SLOTS)
                    .find(|slot| !taken.contains(slot))
                    .unwrap_or(0);
                taken.insert(slot);
                self.held.insert(id.clone(), slot);
                SessionMark::new(*shape, slot)
            })
            .collect()
    }
}
