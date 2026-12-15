//! The states a piece of work is in, as every screen says them: the
//! sidebar, the progress board and the Issues tab have one word, one
//! color and one mark for each.
//!
//! The marks differ in their shape, so that they are told apart without
//! their colors. Each screen maps what it knows to a [`WorkState`], and
//! its theme gives the color.

use benterm_core::Rgb;

use crate::theme::{BoardTheme, SidebarTheme};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WorkState {
    /// Nothing is going on, and nothing waits for the user.
    Idle,
    Working,
    /// An agent has stopped until the user answers.
    Waiting,
    /// An agent has ended its turn, and the user has yet to look at
    /// what it did.
    AwaitingReview,
    /// An agent has stopped on an error.
    Error,
    /// The user has closed the task or the issue. An agent that has
    /// ended its turn is never done.
    Done,
}

impl WorkState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Working => "Working",
            Self::Waiting => "Waiting",
            Self::AwaitingReview => "Awaiting review",
            Self::Error => "Error",
            Self::Done => "Done",
        }
    }

    /// Which of the states of several agents stands for them all: the
    /// one with the highest number.
    pub(crate) fn urgency(self) -> u8 {
        match self {
            Self::Idle | Self::Done => 0,
            Self::AwaitingReview => 1,
            Self::Working => 2,
            Self::Error => 3,
            Self::Waiting => 4,
        }
    }

    /// Whether the state asks something of the user.
    pub(crate) fn needs_user(self) -> bool {
        matches!(self, Self::Waiting | Self::AwaitingReview | Self::Error)
    }

    /// The color on the progress board.
    pub fn board_color(self, theme: &BoardTheme) -> Rgb {
        match self {
            Self::Idle => theme.idle,
            Self::Working => theme.working,
            Self::Waiting => theme.waiting,
            Self::AwaitingReview => theme.review,
            Self::Error => theme.error,
            Self::Done => theme.done,
        }
    }

    pub(crate) fn sidebar_color(self, theme: &SidebarTheme) -> Rgb {
        match self {
            Self::Idle => theme.session_idle,
            Self::Working => theme.session_working,
            Self::Waiting => theme.session_waiting,
            Self::AwaitingReview => theme.session_review,
            Self::Error => theme.session_error,
            Self::Done => theme.session_done,
        }
    }
}
