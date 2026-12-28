//! The `[attention.waiting]`, `[attention.error]` and `[attention.done]`
//! sections: what the app does when an agent waits for the user, ends its
//! turn with an error, or finishes it. The `[attention.command]` section:
//! what it does when a command of a shell that ran long finishes. The
//! `[attention.permission]` section: what the notification of an agent
//! asking a permission has on it.

use std::time::Duration;

use toml::Table;

use crate::read::{Problem, Reader};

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
        r.unknown_keys(table, path, Self::KEYS);
        Self::read_keys(r, table, path)
    }

    /// Reads the four keys and warns of no other.
    fn read_keys(r: &mut Reader, table: Option<&Table>, path: &str) -> Self {
        let d = Self::default();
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

/// For which panes a command that finished is told.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CommandWhen {
    /// For none.
    Never,
    /// For a pane the user does not look at: one without the focus, or
    /// any while the window is not in front.
    #[default]
    Unfocused,
    /// For every pane, also the one the user looks at.
    Always,
}

/// What the app does when a command of a shell finishes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandAlerts {
    pub when: CommandWhen,
    /// A command that ran for less is not told.
    pub min_seconds: u64,
    pub alerts: Alerts,
}

impl Default for CommandAlerts {
    fn default() -> Self {
        Self {
            when: CommandWhen::default(),
            min_seconds: 30,
            alerts: Alerts::default(),
        }
    }
}

impl CommandAlerts {
    pub(crate) const KEYS: &'static [&'static str] = &[
        "when",
        "min_seconds",
        "mark",
        "notification",
        "dock_badge",
        "sound",
    ];

    fn read(r: &mut Reader, table: Option<&Table>, path: &str) -> Self {
        let d = Self::default();
        let when = match r.optional_string(table, path, "when").as_deref() {
            None => d.when,
            Some("never") => CommandWhen::Never,
            Some("unfocused") => CommandWhen::Unfocused,
            Some("always") => CommandWhen::Always,
            Some(_) => {
                let expected = "\"never\", \"unfocused\" or \"always\"";
                r.warn(path, "when", Problem::WrongType { expected });
                d.when
            }
        };
        let min_seconds = r.count(table, path, "min_seconds", 30, (0, 86_400)) as u64;
        r.unknown_keys(table, path, Self::KEYS);
        let alerts = Alerts::read_keys(r, table, path);
        Self {
            when,
            min_seconds,
            alerts,
        }
    }

    /// Whether a command that ran for `ran` is told, in a pane the user
    /// looks at or not.
    pub fn fires(&self, ran: Duration, looked_at: bool) -> bool {
        let long = ran >= Duration::from_secs(self.min_seconds);
        match self.when {
            CommandWhen::Never => false,
            CommandWhen::Unfocused => long && !looked_at,
            CommandWhen::Always => long,
        }
    }
}

/// What the notification of an agent asking a permission has on it.
/// A notification may be shown on the lock screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PermissionAlerts {
    /// Says what the agent asks for, when its hook told it.
    pub details: bool,
    /// Has Allow and Deny, which answer the agent as the session list
    /// does. They are there only with the details, and not for details
    /// that were cut, so that nothing is allowed unread.
    pub buttons: bool,
}

impl Default for PermissionAlerts {
    fn default() -> Self {
        Self {
            details: true,
            buttons: true,
        }
    }
}

impl PermissionAlerts {
    pub(crate) const KEYS: &'static [&'static str] = &["details", "buttons"];

    fn read(r: &mut Reader, table: Option<&Table>, path: &str) -> Self {
        r.unknown_keys(table, path, Self::KEYS);
        let d = Self::default();
        Self {
            details: r.boolean(table, path, "details", d.details),
            buttons: r.boolean(table, path, "buttons", d.buttons),
        }
    }

    /// Whether the notification has Allow and Deny: never without the
    /// details.
    pub fn shows_buttons(&self) -> bool {
        self.details && self.buttons
    }
}

/// What the app does in each state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttentionSettings {
    pub waiting: Alerts,
    pub error: Alerts,
    pub done: Alerts,
    pub command: CommandAlerts,
    pub permission: PermissionAlerts,
}

impl AttentionSettings {
    pub(crate) const STATES: &'static [&'static str] = &["waiting", "error", "done"];
    /// The sections, the states, `command` and `permission`.
    pub(crate) const SECTIONS: &'static [&'static str] =
        &["waiting", "error", "done", "command", "permission"];

    pub(crate) fn read(r: &mut Reader, table: Option<&Table>) -> Self {
        let path = "attention";
        r.unknown_keys(table, path, Self::SECTIONS);
        let mut state = |name: &str| {
            let sub = r.table(table, path, name);
            Alerts::read(r, sub, &format!("{path}.{name}"))
        };
        let (waiting, error, done) = (state("waiting"), state("error"), state("done"));
        let sub = r.table(table, path, "command");
        let command = CommandAlerts::read(r, sub, &format!("{path}.command"));
        let sub = r.table(table, path, "permission");
        let permission = PermissionAlerts::read(r, sub, &format!("{path}.permission"));
        Self {
            waiting,
            error,
            done,
            command,
            permission,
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
