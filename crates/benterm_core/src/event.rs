use crate::osc_progress::Progress;
use crate::program_status::ProgramStatus;

/// Something the terminal asks the UI to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalEvent {
    /// The program set the window title (OSC 0 or OSC 2).
    TitleChanged(String),
    /// The program asked for the default title to be restored.
    TitleReset,
    /// The program asked for a desktop notification (OSC 9 or OSC 777).
    Notification {
        /// `None` for OSC 9, which carries only a body.
        title: Option<String>,
        body: String,
    },
    /// The shell told that a command starts (OSC 133 ; C).
    CommandStarted {
        /// The first line of the command, as kitty's `cmdline_url=`
        /// tells it, without control characters and cut to
        /// [`COMMAND_CHARS`](crate::COMMAND_CHARS) characters. `None`
        /// when the shell did not tell it.
        command: Option<String>,
    },
    /// The shell told that a command ended (OSC 133 ; D).
    CommandFinished {
        /// `None` when the shell did not tell it, or told something that
        /// is no number.
        exit_code: Option<i32>,
    },
    /// The shell told that a prompt starts (OSC 133 ; A).
    PromptStarted,
    /// A program told what it is doing (OSC 7501). The report replaces
    /// everything the record it names held before.
    ProgramStatus(ProgramStatus),
    /// The records of programs are to be removed (OSC 7501 with
    /// `state=clear`, or a full reset of the terminal): the record `id`
    /// and every record beneath it, or all of them for `None`.
    ProgramStatusCleared { id: Option<String> },
    /// A program told how far it is (OSC 9;4), or took it back with
    /// `None`. An error or a pause without a percent is to keep the
    /// percent before it: see [`Progress::after`].
    Progress(Option<Progress>),
    /// The program asked to put this text on the clipboard (OSC 52 for
    /// the clipboard), no longer than
    /// [`CLIPBOARD_WRITE_BYTES`](crate::clipboard::CLIPBOARD_WRITE_BYTES).
    /// It is written only if a [`ClipboardGate`](crate::clipboard::ClipboardGate)
    /// lets it.
    ClipboardWrite(String),
}
