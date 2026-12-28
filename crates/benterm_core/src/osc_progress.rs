//! How far a program is, as it tells with OSC 9;4, which ConEmu began
//! and Windows Terminal reads:
//! <https://conemu.github.io/en/AnsiEscapeCodes.html#ConEmu_specific_OSC>,
//! <https://learn.microsoft.com/en-us/windows/terminal/tutorials/progress-bar-sequences>.
//! `alacritty_terminal` drops the sequence, so
//! [`Scanner`](crate::scan::Scanner) picks it out.

use std::time::{Duration, Instant};

use crate::event::TerminalEvent;

/// The state OSC 9;4 tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProgressKind {
    /// State 1: at work, with a percent.
    Normal,
    /// State 2: an error, with or without a percent.
    Error,
    /// State 3: at work, without a percent.
    Indeterminate,
    /// State 4: paused, with or without a percent.
    Paused,
}

/// How far a program is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Progress {
    pub kind: ProgressKind,
    /// From 0 to 100. Always there for [`ProgressKind::Normal`], never
    /// for [`ProgressKind::Indeterminate`].
    pub percent: Option<u8>,
}

impl Progress {
    /// This progress, told after `before`: an error or a pause without a
    /// percent keeps the percent before it.
    pub fn after(self, before: Option<Progress>) -> Progress {
        let keeps = matches!(self.kind, ProgressKind::Error | ProgressKind::Paused);
        let percent = self
            .percent
            .or_else(|| before.filter(|_| keeps).and_then(|before| before.percent));
        Progress { percent, ..self }
    }
}

/// `params` are the fields of an OSC sequence, split at semicolons.
/// `TerminalEvent::Progress(None)` takes the progress away.
pub(crate) fn parse(params: &[&[u8]]) -> Option<TerminalEvent> {
    let [b"9", b"4", state, rest @ ..] = params else {
        return None;
    };
    let percent = rest.first().and_then(|field| percent(field));
    let kind = match *state {
        b"0" => return Some(TerminalEvent::Progress(None)),
        b"1" => ProgressKind::Normal,
        b"2" => ProgressKind::Error,
        b"3" => {
            return Some(TerminalEvent::Progress(Some(Progress {
                kind: ProgressKind::Indeterminate,
                percent: None,
            })));
        }
        b"4" => ProgressKind::Paused,
        _ => return None,
    };
    if kind == ProgressKind::Normal && percent.is_none() {
        return None;
    }
    Some(TerminalEvent::Progress(Some(Progress { kind, percent })))
}

/// The percent in `field`: digits only, and above 100 is 100.
fn percent(field: &[u8]) -> Option<u8> {
    if field.is_empty() || !field.iter().all(u8::is_ascii_digit) {
        return None;
    }
    // Leading zeros and digits beyond any number are 100 at most.
    let value = field.iter().fold(0u32, |value, digit| {
        (value * 10 + u32::from(digit - b'0')).min(1000)
    });
    Some(value.min(100) as u8)
}

/// What a tab shows of the progress of its panes: an error first, then
/// the least percent, as the tab's work is over when the last of it is,
/// then work without a percent. An error without a percent has nothing to
/// show.
pub fn tab_progress(panes: impl IntoIterator<Item = Option<Progress>>) -> Option<Progress> {
    let shown: Vec<Progress> = panes
        .into_iter()
        .flatten()
        .filter(|progress| {
            progress.kind == ProgressKind::Indeterminate || progress.percent.is_some()
        })
        .collect();
    let least = |kinds: &[ProgressKind]| {
        shown
            .iter()
            .filter(|progress| kinds.contains(&progress.kind))
            .min_by_key(|progress| progress.percent)
            .copied()
    };
    least(&[ProgressKind::Error])
        .or_else(|| least(&[ProgressKind::Normal, ProgressKind::Paused]))
        .or_else(|| least(&[ProgressKind::Indeterminate]))
}

/// Shows a progress that changes often at most once in every
/// [`INTERVAL`](Self::INTERVAL), so that a program that tells every
/// little step does not draw the window for each. The first value, and
/// taking the progress away, are shown at once; a value after that waits
/// for the interval since the last change that was shown.
#[derive(Debug, Default, Clone)]
pub struct ProgressPacer {
    told: Option<Progress>,
    shown: Option<Progress>,
    shown_at: Option<Instant>,
}

impl ProgressPacer {
    pub const INTERVAL: Duration = Duration::from_millis(250);

    /// Takes what was told last. Returns whether what is shown changed.
    pub fn tell(&mut self, told: Option<Progress>, now: Instant) -> bool {
        self.told = told;
        self.show_due(now)
    }

    /// Shows what was told last if it is time. Returns whether what is
    /// shown changed.
    pub fn show_due(&mut self, now: Instant) -> bool {
        if self.told == self.shown {
            return false;
        }
        let due = self.told.is_none()
            || self
                .shown_at
                .is_none_or(|at| now.saturating_duration_since(at) >= Self::INTERVAL);
        if !due {
            return false;
        }
        self.shown = self.told;
        self.shown_at = Some(now);
        true
    }

    pub fn shown(&self) -> Option<Progress> {
        self.shown
    }

    /// When what was told is to be shown, if it is not yet.
    pub fn due(&self) -> Option<Instant> {
        (self.told != self.shown)
            .then(|| self.shown_at.map(|at| at + Self::INTERVAL))
            .flatten()
    }
}
