//! The `[keys]` section: keys that run the commands of the command
//! palette, in addition to the keys the app binds, or in their place.
//!
//! Each entry pairs a key, as `cmd-shift-d`, with the name of a command
//! as the palette shows it, as `"Pane: Split Down"`. The name `""` takes
//! the key away from what it runs. The config does not know the commands
//! or how keys are written: the app checks both when it binds the keys.

use toml::{Table, Value};

use crate::read::{Problem, Reader};

/// A key and the command it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeySetting {
    /// As written, such as `cmd-shift-d`.
    pub key: String,
    /// The name of a command as the palette shows it, or `""` to take
    /// the key away.
    pub command: String,
}

impl KeySetting {
    /// Whether the entry takes the key away rather than binding it.
    pub fn removes(&self) -> bool {
        self.command.trim().is_empty()
    }
}

/// The entries of `[keys]`, in the order of their keys. An entry that is
/// not a string is skipped with a warning.
pub(crate) fn read(r: &mut Reader, table: Option<&Table>) -> Vec<KeySetting> {
    let Some(table) = table else {
        return Vec::new();
    };
    let mut keys = Vec::new();
    for (key, value) in table {
        match value {
            Value::String(command) => keys.push(KeySetting {
                key: key.clone(),
                command: command.clone(),
            }),
            _ => r.warn(
                "keys",
                key,
                Problem::WrongType {
                    expected: "the name of a command, or \"\" to take the key away",
                },
            ),
        }
    }
    keys
}
