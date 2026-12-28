//! The `[auto_issues]` section: the repositories whose issues Benterm may
//! take up by itself.

use std::path::{Path, PathBuf};

use toml::{Table, Value};

use crate::read::{Problem, Reader};

/// The repositories whose issues Benterm may take up by itself. None
/// unless the file lists them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutoIssueSettings {
    /// In the order of the file. Whether the folders and the roles are
    /// there is for the app to check.
    pub repositories: Vec<AutoRepository>,
}

/// One repository of `[auto_issues]`, as the file says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoRepository {
    /// The folder of the main checkout. A relative path, or one that
    /// starts with `~/`, is relative to the home directory.
    pub path: PathBuf,
    /// Whether an issue may be implemented without the user approving the
    /// plan first. Not unless the file says so.
    pub without_approval: bool,
    /// The name of the role that does the usual work.
    pub role: String,
    /// The name of the role that does the heavy work. The usual one,
    /// unless the file names another.
    pub heavy_role: String,
    /// The commands a worker of a bot runs to check its work before it
    /// pushes, each one command as it is written. None unless listed.
    pub checks: Vec<String>,
    /// Whether a worker of a bot may be started with Codex. Its rules
    /// match the start of a command alone, so a push with `HEAD:main`
    /// after the branch, and a pull request with a second `-R`, get
    /// through them. Not unless the file says so.
    pub allow_codex_worker: bool,
    /// Whether a worker of a bot may be started with Antigravity. Its
    /// gate is a hook, which `agy` passes by when it fails, and it lets a
    /// tool it does not know by name through. Not unless the file says so.
    pub allow_antigravity_worker: bool,
}

/// What in a command would run another one after or beside it, or put
/// the output of another in it.
const CHAINS: [&str; 6] = [";", "&", "|", "\n", "`", "$("];

impl AutoIssueSettings {
    pub(crate) const KEYS: &'static [&'static str] = &["repositories"];

    /// A repository with anything wrong in it is left out with a warning,
    /// and the others stay.
    pub(crate) fn read(r: &mut Reader, table: Option<&Table>) -> Self {
        let path = "auto_issues";
        r.unknown_keys(table, path, Self::KEYS);
        let mut settings = Self::default();
        let items = match table.and_then(|t| t.get("repositories")) {
            None => return settings,
            Some(Value::Array(items)) => items,
            Some(_) => {
                let expected = "a list of repositories";
                r.warn(path, "repositories", Problem::WrongType { expected });
                return settings;
            }
        };
        for (index, item) in items.iter().enumerate() {
            match AutoRepository::read(item) {
                Ok(repository) => settings.repositories.push(repository),
                Err(reason) => {
                    let name = item
                        .get("path")
                        .and_then(Value::as_str)
                        .map_or_else(|| format!("number {}", index + 1), str::to_owned);
                    let problem = Problem::InvalidRepository { name, reason };
                    r.warn(path, "repositories", problem);
                }
            }
        }
        settings
    }
}

impl AutoRepository {
    const KEYS: [&'static str; 7] = [
        "path",
        "without_approval",
        "role",
        "heavy_role",
        "checks",
        "allow_codex_worker",
        "allow_antigravity_worker",
    ];

    fn read(value: &Value) -> Result<Self, String> {
        let Value::Table(table) = value else {
            return Err("it must be a table with a path and a role".into());
        };
        if let Some(key) = table.keys().find(|key| !Self::KEYS.contains(&key.as_str())) {
            return Err(format!("unknown key {key:?}"));
        }
        let text = |key: &str| match table.get(key) {
            None => Ok(None),
            Some(Value::String(s)) if s.trim().is_empty() => Err(format!("{key} is empty")),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(format!("{key} must be a string")),
        };
        let required = |key: &str| text(key)?.ok_or_else(|| format!("{key} is missing"));
        let path = PathBuf::from(required("path")?);
        let role = required("role")?;
        let flag = |key: &str| match table.get(key) {
            None => Ok(false),
            Some(Value::Boolean(b)) => Ok(*b),
            Some(_) => Err(format!("{key} must be true or false")),
        };
        Ok(Self {
            path,
            without_approval: flag("without_approval")?,
            allow_codex_worker: flag("allow_codex_worker")?,
            allow_antigravity_worker: flag("allow_antigravity_worker")?,
            heavy_role: text("heavy_role")?.unwrap_or_else(|| role.clone()),
            role,
            checks: Self::checks(table.get("checks"))?,
        })
    }

    /// The commands of `checks`, each of which must be one command: a
    /// worker is allowed to run it as it is written.
    fn checks(value: Option<&Value>) -> Result<Vec<String>, String> {
        let items = match value {
            None => return Ok(Vec::new()),
            Some(Value::Array(items)) => items,
            Some(_) => return Err("checks must be a list of commands".into()),
        };
        let mut checks = Vec::new();
        for item in items {
            let Value::String(command) = item else {
                return Err("checks must be a list of commands".into());
            };
            let command = command.trim();
            if command.is_empty() {
                return Err("a command of checks is empty".into());
            }
            if let Some(chain) = CHAINS.iter().find(|chain| command.contains(**chain)) {
                let chain = chain.escape_debug();
                return Err(format!(
                    "checks: {command:?} has \"{chain}\"; each check is one command, and it \
                     would run another one with it"
                ));
            }
            checks.push(command.to_owned());
        }
        Ok(checks)
    }

    /// The folder as an absolute path, for the home directory `home`.
    /// `None` when it is below a home directory that is not known.
    pub fn folder(&self, home: Option<&Path>) -> Option<PathBuf> {
        crate::file::below_home(&self.path, home)
    }
}
