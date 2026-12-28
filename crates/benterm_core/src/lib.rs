//! The app accesses terminal emulation through [`TerminalCore`].
//! [`AlacrittyCore`] hides `alacritty_terminal` types so callers can use another implementation.

mod alacritty;
mod apc;
pub mod clipboard;
mod command_mark;
pub mod copy_mode;
mod core;
mod event;
pub mod fold;
mod history;
pub mod image_limits;
mod images;
mod kitty;
mod notification;
mod notification_log;
mod osc_progress;
mod program_status;
mod scan;
mod screen;
mod search;

pub use crate::alacritty::AlacrittyCore;
pub use crate::command_mark::{COMMAND_CHARS, CommandLines, CommandPart, NoCommand};
pub use crate::core::TerminalCore;
pub use crate::event::TerminalEvent;
pub use crate::history::{history_bytes, history_bytes_within, is_history};
pub use crate::images::{Image, ImageRect, Placement};
pub use crate::notification_log::{KEPT_NOTIFICATIONS, LoggedNotification, NotificationLog};
pub use crate::osc_progress::{Progress, ProgressKind, ProgressPacer, tab_progress};
pub use crate::program_status::{BlockKind, ProgramRecord, ProgramState, ProgramStatus};
pub use crate::screen::{
    Attributes, Cell, CellWidth, Color, Cursor, CursorShape, Damage, GridSize, KeyboardFlags,
    Modes, MouseEncoding, MouseTracking, ReportedColors, Rgb, Row, RowEnd, Snapshot, Underline,
};
pub use crate::search::{LineHit, SearchMatch, find_matches, line_hits};
