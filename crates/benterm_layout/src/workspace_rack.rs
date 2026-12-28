//! The rack on the left with a disc for each workspace, as a record:
//! which discs turn, what they say, and how big they are drawn so that
//! ten of them fit the height of a window. A disc turns only while a
//! session of its workspace is at work. One whose workspace waits for
//! the user or stopped on an error stands still and says so in a word.
//!
//! The rack has a disc only for the workspace that is open and for those
//! with a session at work, waiting or stopped on an error. The rest are
//! in one bundle at the bottom of the rack, which says how many they are.
//! The discs keep the order of the workspaces.
//!
//! The window draws the discs; nothing here knows of the screen.

use std::f32::consts::TAU;
use std::time::Duration;

/// The width of the rack, in points.
pub const RACK_WIDTH: f32 = 66.;
/// The width of the rack while it is closed, with only its buttons.
pub const CLOSED_WIDTH: f32 = 34.;
/// The width of the slot of a disc, in which its name is wrapped.
pub const SLOT_WIDTH: f32 = 58.;
/// The height of the row of buttons at the top of the rack.
pub const CONTROLS_HEIGHT: f32 = 30.;
/// Above the first disc and below the last.
pub const PADDING: f32 = 8.;
/// Between two slots.
pub const GAP: f32 = 4.;
/// The height of a line of the name.
pub const NAME_LINE: f32 = 13.;
/// The height of the line of the word of the state.
pub const WORD_LINE: f32 = 12.;
/// The most lines a name is wrapped to. The rest is in the tooltip.
pub const NAME_LINES: usize = 2;

/// How long a disc takes to go round once, as in the mock.
pub const PERIOD: Duration = Duration::from_millis(3200);
/// How often a turning disc is drawn again. The disc turns slowly, and
/// each drawing draws the whole window.
pub const FRAME: Duration = Duration::from_millis(50);

/// What a disc shows of its workspace.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Disc {
    /// Nobody in it is at work, and nothing waits.
    #[default]
    Still,
    /// A session in it is at work.
    Playing,
    /// A session in it waits for the user.
    Waiting,
    /// A session in it stopped on an error.
    Error,
}

impl Disc {
    /// Whether the disc turns: only while it plays, and only when
    /// things may move.
    pub fn spins(self, motion: bool) -> bool {
        motion && self == Self::Playing
    }

    /// The word under the name, for the states that ask for the user.
    pub fn word(self) -> Option<&'static str> {
        match self {
            Self::Waiting => Some("Waiting"),
            Self::Error => Some("Error"),
            Self::Still | Self::Playing => None,
        }
    }

    /// The name the tests and the debug selectors know the state by.
    pub fn name(self) -> &'static str {
        match self {
            Self::Still => "still",
            Self::Playing => "playing",
            Self::Waiting => "waiting",
            Self::Error => "error",
        }
    }
}

/// How far a disc has turned after `elapsed`, in radians from 0 up to
/// a whole turn.
pub fn angle(elapsed: Duration) -> f32 {
    let period = PERIOD.as_nanos();
    let into = elapsed.as_nanos() % period;
    (into as f64 / period as f64) as f32 * TAU
}

/// How big the discs are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Size {
    #[default]
    Normal,
    /// For when the normal ones do not all fit, as the mock's busy day.
    Compact,
}

impl Size {
    /// The side of the box the disc and its arm are drawn in.
    pub fn disc(self) -> f32 {
        match self {
            Self::Normal => 40.,
            Self::Compact => 32.,
        }
    }

    /// Above the disc, in its slot.
    pub fn top(self) -> f32 {
        match self {
            Self::Normal => 6.,
            Self::Compact => 4.,
        }
    }

    /// Below the name, in its slot.
    pub fn bottom(self) -> f32 {
        match self {
            Self::Normal => 5.,
            Self::Compact => 3.,
        }
    }

    /// Between the disc and the name.
    pub fn name_gap(self) -> f32 {
        match self {
            Self::Normal => 3.,
            Self::Compact => 1.,
        }
    }
}

/// What the slot of a disc has under the disc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    /// How many lines the name takes wrapped in [`SLOT_WIDTH`]. More
    /// than [`NAME_LINES`] are cut to them.
    pub name_lines: usize,
    /// Whether it has the word of its state.
    pub word: bool,
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            name_lines: 1,
            word: false,
        }
    }
}

impl Slot {
    /// The lines of the name that are drawn.
    pub fn lines(self) -> usize {
        self.name_lines.clamp(1, NAME_LINES)
    }

    /// The height of the slot.
    pub fn height(self, size: Size) -> f32 {
        let word = if self.word { WORD_LINE } else { 0. };
        size.top()
            + size.disc()
            + size.name_gap()
            + self.lines() as f32 * NAME_LINE
            + word
            + size.bottom()
    }
}

/// The height of the discs of `slots` one under another, with the
/// padding above and below.
pub fn rack_height(slots: &[Slot], size: Size) -> f32 {
    let heights: f32 = slots.iter().map(|slot| slot.height(size)).sum();
    let gaps = slots.len().saturating_sub(1) as f32 * GAP;
    heights + gaps + 2. * PADDING
}

/// How the discs are drawn in a rack `height` high.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fit {
    pub size: Size,
    /// Whether they are higher than the rack, which then scrolls.
    pub scrolls: bool,
}

/// The size the discs of `slots` are drawn at: the normal one if they
/// all fit, else the small one, with which the rack scrolls if they do
/// not fit either.
pub fn fit(slots: &[Slot], height: f32) -> Fit {
    if rack_height(slots, Size::Normal) <= height {
        return Fit {
            size: Size::Normal,
            scrolls: false,
        };
    }
    Fit {
        size: Size::Compact,
        scrolls: rack_height(slots, Size::Compact) > height,
    }
}

/// Which workspaces the rack has a disc for, and which are in its bundle.
/// Both are places in what [`shown`] was given, in its order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub discs: Vec<usize>,
    pub bundled: Vec<usize>,
}

/// Which of the workspaces whose discs are `discs`, in the order of the
/// workspaces, have a disc on the rack: the open one at `selected`, and
/// those that are not still.
pub fn shown(discs: &[Disc], selected: Option<usize>) -> Shown {
    let (on, off): (Vec<usize>, Vec<usize>) =
        (0..discs.len()).partition(|at| Some(*at) == selected || discs[*at] != Disc::Still);
    Shown {
        discs: on,
        bundled: off,
    }
}

/// Whether the workspace at `at` is the one at `top` or, by the parents
/// of `parents`, a child of it, or a child of a child. `parents` has for
/// each workspace the place of the workspace of the pane that made it,
/// while that pane is open. A ring of parents ends where it closes.
pub fn is_within(parents: &[Option<usize>], at: usize, top: usize) -> bool {
    let mut at = Some(at);
    for _ in 0..=parents.len() {
        match at {
            Some(place) if place == top => return true,
            Some(place) => at = parents.get(place).copied().flatten(),
            None => return false,
        }
    }
    false
}

/// The workspace the one at `at` is shown in: itself, or, for a child,
/// the workspace at the top of its parents, which has no parent. A
/// workspace in a ring of parents is shown as itself.
pub fn home(parents: &[Option<usize>], at: usize) -> usize {
    let mut place = at;
    for _ in 0..parents.len() {
        match parents.get(place).copied().flatten() {
            Some(parent) if parent != at => place = parent,
            Some(_) => return at,
            None => return place,
        }
    }
    at
}

/// As [`shown`], with the children of panes left out of both: each is
/// shown in its [`home`], which stands for it while it is open.
pub fn shown_without_children(
    discs: &[Disc],
    parents: &[Option<usize>],
    selected: Option<usize>,
) -> Shown {
    let selected = selected.map(|at| home(parents, at));
    let (on, off): (Vec<usize>, Vec<usize>) = (0..discs.len())
        .filter(|at| home(parents, *at) == *at)
        .partition(|at| Some(*at) == selected || discs[*at] != Disc::Still);
    Shown {
        discs: on,
        bundled: off,
    }
}

/// What the bundle says: how many workspaces it has.
pub fn bundle_label(count: usize) -> String {
    format!("ほか {count}")
}

/// What a record is drawn as.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub disc: Disc,
    /// Whether it turns now, which only then has the mark that shows it.
    pub spins: bool,
    /// Whether its workspace is the open one.
    pub selected: bool,
    /// Whether the cursor of the sidebar is on it.
    pub cursor: bool,
}

/// Which color of the theme a part of a record takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    Record,
    Rim,
    Groove,
    /// The color of the workspace.
    Label,
    Hole,
    /// The mark near the edge that shows the turning.
    Mark,
    /// The ring of the state, when the record is not still.
    State,
    /// The ring outside the record of the open workspace.
    Selected,
    /// The ring outside the record the cursor of the sidebar is on.
    Cursor,
}

/// A part of a record, from the center of its box, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// A filled circle.
    Disc { radius: f32, paint: Paint },
    /// A circle line `width` wide whose outer edge is at `radius`.
    Ring {
        radius: f32,
        width: f32,
        paint: Paint,
    },
    /// A straight line with round ends.
    Line {
        from: (f32, f32),
        to: (f32, f32),
        width: f32,
        paint: Paint,
    },
}

impl Shape {
    pub fn paint(&self) -> Paint {
        match *self {
            Self::Disc { paint, .. } | Self::Ring { paint, .. } | Self::Line { paint, .. } => paint,
        }
    }

    /// How far from the center it goes.
    pub fn reach(&self) -> f32 {
        match *self {
            Self::Disc { radius, .. } | Self::Ring { radius, .. } => radius,
            Self::Line {
                from, to, width, ..
            } => from.0.hypot(from.1).max(to.0.hypot(to.1)) + width / 2.,
        }
    }
}

/// The width of the ring of the open workspace and of the cursor.
const SELECTED_RING: f32 = 1.5;
/// Between the ring of the state and the ring of the open workspace.
const RING_GAP: f32 = 1.;
/// The width of the ring of the state.
const STATE_RING: f32 = 2.;

/// The parts of a record in a box of the size of `size`, from the one
/// under to the one over: the ring of the state, the record with its
/// rim and grooves, the label in the color of the workspace with its
/// hole, the mark turned by `angle` while it turns, and outside them all
/// the ring of the open workspace or of the cursor. It has no arm, so
/// that a record that stands still is a round thing only.
pub fn record_shapes(size: Size, look: Look, angle: f32) -> Vec<Shape> {
    let outer = size.disc() / 2.;
    let radius = outer - SELECTED_RING - RING_GAP - STATE_RING;
    let mut shapes = Vec::new();
    if look.disc != Disc::Still {
        shapes.push(Shape::Disc {
            radius: radius + STATE_RING,
            paint: Paint::State,
        });
    }
    shapes.push(Shape::Disc {
        radius,
        paint: Paint::Record,
    });
    let grooves: &[f32] = match size {
        Size::Normal => &[0.8, 0.6],
        Size::Compact => &[0.8, 0.62],
    };
    for at in grooves {
        shapes.push(Shape::Ring {
            radius: radius * at,
            width: 1.,
            paint: Paint::Groove,
        });
    }
    shapes.push(Shape::Ring {
        radius,
        width: 1.,
        paint: Paint::Rim,
    });
    shapes.push(Shape::Disc {
        radius: radius * 0.4,
        paint: Paint::Label,
    });
    shapes.push(Shape::Disc {
        radius: if size == Size::Compact { 1.2 } else { 1.5 },
        paint: Paint::Hole,
    });
    if look.spins {
        let (sin, cos) = (angle - std::f32::consts::FRAC_PI_2).sin_cos();
        let from = radius * 0.56;
        let to = radius - 2.;
        shapes.push(Shape::Line {
            from: (cos * from, sin * from),
            to: (cos * to, sin * to),
            width: 2.,
            paint: Paint::Mark,
        });
    }
    let ring = if look.selected {
        Some(Paint::Selected)
    } else if look.cursor {
        Some(Paint::Cursor)
    } else {
        None
    };
    if let Some(paint) = ring {
        shapes.push(Shape::Ring {
            radius: outer,
            width: SELECTED_RING,
            paint,
        });
    }
    shapes
}
