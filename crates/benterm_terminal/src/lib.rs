//! The UI passes a waker to [`Terminal::spawn`] and calls [`Terminal::sync`]
//! when drawing.

mod lock_meter;
mod picture_budget;
mod program_records;
mod screen;
mod terminal;

pub use benterm_log::Recorder;
pub use benterm_pty::{ForegroundProcess, PtyConfig, WindowSize, login_env, login_shell};

pub use crate::lock_meter::{LockCount, LockMeter};
pub use crate::picture_budget::{PICTURE_BYTES, PictureBudget};
pub use crate::program_records::{ProgramPartRecord, ProgramParts, ProgramRecord};
pub use crate::screen::Screen;
pub use crate::terminal::{
    CommandEnd, FinishedCommand, FoundLines, Notification, SyncOutcome, Terminal, TerminalConfig,
    TerminalReader, WRITE_QUEUE_LIMIT, WriteError,
};
