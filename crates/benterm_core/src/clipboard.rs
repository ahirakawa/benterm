//! Writes to the clipboard that programs ask for with OSC 52, and the
//! gate a write passes before the UI puts it on the clipboard.
//!
//! Reads of the clipboard (an OSC 52 query) are never answered.

use crate::scan::OSC_BYTES;

/// The most bytes of text one write may put on the clipboard. A longer
/// write is dropped as a whole.
pub const CLIPBOARD_WRITE_BYTES: usize = 32 * 1024;

// An OSC longer than `OSC_BYTES` reaches the parser cut, and its base64
// decodes to more than the limit, so a cut write is dropped and never
// written in part.
const _: () = assert!(CLIPBOARD_WRITE_BYTES < (OSC_BYTES - 16) / 4 * 3);

/// The most characters of a write that the prompt shows.
pub const PREVIEW_CHARS: usize = 80;

/// What a write to the clipboard needs before it is done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClipboardPolicy {
    /// The user is asked first.
    #[default]
    Ask,
    /// Written at once.
    Allow,
    /// Never written.
    Deny,
}

/// What became of a write offered to a [`ClipboardGate`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offered {
    /// The text is to go on the clipboard now.
    Write(String),
    /// The write waits for an [`Answer`]. It replaced any write that
    /// waited before it.
    Asked,
    /// The write is dropped.
    Refused,
}

/// The user's answer to a write that waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Allow,
    /// Allows this write and every later one of the same gate without
    /// asking, as long as the policy is [`ClipboardPolicy::Ask`].
    AlwaysAllow,
    Deny,
}

/// A write that waits for an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingWrite {
    /// The start of the text, as [`preview`] gives it.
    pub preview: String,
    /// How many characters the whole text has.
    pub chars: usize,
    text: String,
}

/// Decides on the writes of one pane.
#[derive(Clone, Debug, Default)]
pub struct ClipboardGate {
    always_allow: bool,
    pending: Option<PendingWrite>,
}

impl ClipboardGate {
    /// Offers a write of `text` from a pane that has the focus when
    /// `focused`. A pane without the focus never writes.
    pub fn offer(&mut self, policy: ClipboardPolicy, focused: bool, text: String) -> Offered {
        if !focused || policy == ClipboardPolicy::Deny || text.len() > CLIPBOARD_WRITE_BYTES {
            return Offered::Refused;
        }
        if policy == ClipboardPolicy::Allow || self.always_allow {
            return Offered::Write(text);
        }
        self.pending = Some(PendingWrite {
            preview: preview(&text),
            chars: text.chars().count(),
            text,
        });
        Offered::Asked
    }

    /// The write that waits for an answer.
    pub fn pending(&self) -> Option<&PendingWrite> {
        self.pending.as_ref()
    }

    /// Answers the write that waits. Returns its text when it is to go
    /// on the clipboard.
    pub fn answer(&mut self, answer: Answer) -> Option<String> {
        let pending = self.pending.take()?;
        match answer {
            Answer::Allow => Some(pending.text),
            Answer::AlwaysAllow => {
                self.always_allow = true;
                Some(pending.text)
            }
            Answer::Deny => None,
        }
    }

    /// Takes in a policy read anew. With [`ClipboardPolicy::Deny`] the
    /// write that waits is dropped.
    pub fn set_policy(&mut self, policy: ClipboardPolicy) {
        if policy == ClipboardPolicy::Deny {
            self.pending = None;
        }
    }
}

/// The start of `text` as the prompt shows it: tabs and line breaks
/// become spaces, the other characters a notification leaves out are
/// left out, and it is cut to [`PREVIEW_CHARS`] characters, with `…`
/// after it when it was cut.
pub fn preview(text: &str) -> String {
    let spaced: String = text
        .chars()
        .map(|ch| match ch {
            '\t' | '\n' | '\u{0b}' | '\u{0c}' => ' ',
            _ => ch,
        })
        .filter(|ch| *ch != '\r')
        .collect();
    let shown = crate::notification::shown(&spaced);
    match shown.char_indices().nth(PREVIEW_CHARS) {
        Some((at, _)) => format!("{}…", &shown[..at]),
        None => shown,
    }
}
