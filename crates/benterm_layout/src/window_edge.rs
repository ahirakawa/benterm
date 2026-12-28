//! The thin line around the window with `[ui] window_edge = true`: which
//! color it has, how thin it is and how round its corners are. It tells
//! that a session or a bot of any workspace waits for the user or stopped
//! on an error; which one it is, the shelf and the rack say in words.
//!
//! The line stands still: on the screen, only what is at work moves.
//! The window draws it; nothing here knows of the screen.

/// How thick the line is, in points. Thinner than the room around the
/// text of a terminal, so that it never covers a letter.
pub const WIDTH: f32 = 2.;

/// How round the corners of the line are, in points, outside full
/// screen. As round as those of a window of macOS or a little rounder,
/// so that the window's own corners do not cut the line off.
const RADIUS: f32 = 16.;

/// What the line tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Edge {
    /// A session or a bot waits for the user.
    Waiting,
    /// A session or a bot stopped on an error.
    Error,
}

impl Edge {
    /// What the line tells when something `waiting` waits for the user
    /// and something `failed` stopped on an error: the error first, and
    /// nothing, and no color, without either.
    pub fn of(waiting: bool, failed: bool) -> Option<Self> {
        if failed {
            Some(Self::Error)
        } else if waiting {
            Some(Self::Waiting)
        } else {
            None
        }
    }

    /// The name the tests and the debug selectors know it by.
    pub fn name(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Error => "error",
        }
    }
}

/// How round the corners of the line are: square in full screen, where
/// the window has square corners.
pub fn radius(full_screen: bool) -> f32 {
    if full_screen { 0. } else { RADIUS }
}
