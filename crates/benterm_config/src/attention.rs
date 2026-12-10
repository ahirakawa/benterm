//! The `[attention.waiting]`, `[attention.error]` and `[attention.done]`
//! sections: what the app does when an agent waits for the user, ends its
//! turn with an error, or finishes it.

use toml::Table;

use crate::read::Reader;

/// A state of an agent that may ask for the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AttentionState {
    Waiting,
    Error,
    Done,
}

/// What the app does when an agent comes to one state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alerts {
    /// Marks the pane, its tab and its workspace until the user looks.
    pub mark: bool,
    /// Posts a macOS notification and shows one in the window.
    pub notification: bool,
    /// Counts the agent in this state in the number on the Dock icon.
    pub dock_badge: bool,
    /// Plays a macOS sound.
    pub sound: bool,
}

impl Alerts {
    pub(crate) const KEYS: &'static [&'static str] =
        &["mark", "notification", "dock_badge", "sound"];

    fn read(r: &mut Reader, table: Option<&Table>, path: &str) -> Self {
        let d = Self::default();
        r.unknown_keys(table, path, Self::KEYS);
        Self {
            mark: r.boolean(table, path, "mark", d.mark),
            notification: r.boolean(table, path, "notification", d.notification),
            dock_badge: r.boolean(table, path, "dock_badge", d.dock_badge),
            sound: r.boolean(table, path, "sound", d.sound),
        }
    }
}

impl Default for Alerts {
    fn default() -> Self {
        Self {
            mark: true,
            notification: true,
            dock_badge: false,
            sound: false,
        }
    }
}

/// What the app does in each state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttentionSettings {
    pub waiting: Alerts,
    pub error: Alerts,
    pub done: Alerts,
}

impl AttentionSettings {
    pub(crate) const STATES: &'static [&'static str] = &["waiting", "error", "done"];

    pub(crate) fn read(r: &mut Reader, table: Option<&Table>) -> Self {
        let path = "attention";
        r.unknown_keys(table, path, Self::STATES);
        let mut state = |name: &str| {
            let sub = r.table(table, path, name);
            Alerts::read(r, sub, &format!("{path}.{name}"))
        };
        Self {
            waiting: state("waiting"),
            error: state("error"),
            done: state("done"),
        }
    }

    pub fn of(&self, state: AttentionState) -> Alerts {
        match state {
            AttentionState::Waiting => self.waiting,
            AttentionState::Error => self.error,
            AttentionState::Done => self.done,
        }
    }

    /// The number on the Dock icon for agents in `states`: those whose
    /// state counts in it.
    pub fn badge_count(&self, states: impl IntoIterator<Item = AttentionState>) -> usize {
        states
            .into_iter()
            .filter(|state| self.of(*state).dock_badge)
            .count()
    }
}
