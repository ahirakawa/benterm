//! The bots file: `bots.json` beside the session file, and the home
//! folder of each bot in `bots/` beside it.
//!
//! A record holds a bot's name, role, the repositories it looks after,
//! its purpose and where its home is. The purpose is kept here and not
//! in the home, where the bot could write it. The home holds the memory
//! file, which the bot writes.
//!
//! The file is read and changed as the tasks file is; see [`crate::store`].
//! Only the window makes, changes and deletes a bot.

use std::fmt;
use std::fs::{self, DirBuilder, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use benterm_characters::Character;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::TaskError;
use crate::bot_look_around::{LOOK_AROUND_FAILURE_LIMIT, LookAround};
use crate::bot_schedule::{
    SCHEDULE_FAILURE_LIMIT, SCHEDULE_HISTORY_LIMIT, SCHEDULE_REQUEST_LIMIT, Schedule,
    ScheduleOutcome, ScheduleRun,
};
use crate::store::{VERSION, read, update};

/// The name of the memory file in a bot's home.
pub const BOT_MEMORY_FILE: &str = "MEMORY.md";

/// What a message calls the file.
const WHAT: &str = "bots file";

/// The most bytes a name has: that of a folder's name.
const NAME_LIMIT: usize = 255;

/// A constraint of a bot that its form can lift. A bot has them all
/// until the user lifts one; see [`crate::bot_settings`] for what each
/// one lifted allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotConstraint {
    /// It cannot list the local issues of its repositories.
    IssueList,
    /// It runs no `gh` but `gh issue view`.
    GhRead,
    /// It runs no `git` but `git log` and `git status`.
    GitRead,
    /// It writes no file of its home but the memory file.
    HomeWrite,
    /// What is not allowed is refused without asking the user.
    Ask,
    /// It cannot write down a local issue.
    IssueAdd,
    /// It cannot read a web page nor search the web.
    Web,
    /// It cannot ask another bot to look into something.
    AskBots,
    /// It cannot comment on GitHub, nor open or close an issue there.
    GithubWrite,
    /// The workers it asks for wait for the user's approval.
    WorkerApproval,
}

impl BotConstraint {
    /// Every constraint, in the order of the form.
    pub const ALL: [Self; 10] = [
        Self::IssueList,
        Self::GhRead,
        Self::GitRead,
        Self::HomeWrite,
        Self::Ask,
        Self::IssueAdd,
        Self::Web,
        Self::AskBots,
        Self::GithubWrite,
        Self::WorkerApproval,
    ];

    /// The constraints the form of a new bot starts with lifted. Writing
    /// to GitHub, starting workers without the user's approval and asking
    /// the user are lifted only when the user marks them.
    pub const FOR_A_NEW_BOT: [Self; 7] = [
        Self::IssueList,
        Self::GhRead,
        Self::GitRead,
        Self::HomeWrite,
        Self::IssueAdd,
        Self::Web,
        Self::AskBots,
    ];

    /// The name the record writes it with.
    pub fn key(self) -> &'static str {
        match self {
            Self::IssueList => "issue_list",
            Self::GhRead => "gh_read",
            Self::GitRead => "git_read",
            Self::HomeWrite => "home_write",
            Self::Ask => "ask",
            Self::IssueAdd => "issue_add",
            Self::Web => "web",
            Self::AskBots => "ask_bots",
            Self::GithubWrite => "github_write",
            Self::WorkerApproval => "worker_approval",
        }
    }
}

/// `lifted` each once, in the order of the form.
pub(crate) fn in_order(lifted: &[BotConstraint]) -> Vec<BotConstraint> {
    BotConstraint::ALL
        .into_iter()
        .filter(|constraint| lifted.contains(constraint))
        .collect()
}

/// The constraints a record lifts. One this build does not know, which a
/// newer build wrote, is not lifted, and goes when the record is next
/// written.
fn known_constraints<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<BotConstraint>, D::Error> {
    let words: Vec<Value> = Vec::deserialize(deserializer)?;
    let known: Vec<BotConstraint> = words
        .into_iter()
        .filter_map(|word| serde_json::from_value(word).ok())
        .collect();
    Ok(in_order(&known))
}

/// A bot as its record has it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bot {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// The main checkouts of the repositories it looks after.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repositories: Vec<PathBuf>,
    #[serde(default)]
    pub purpose: String,
    pub home: PathBuf,
    /// The name of its character in `benterm_characters`. An older
    /// record has none, and shows the one its name picks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character: Option<String>,
    /// The constraints its form lifted. An older record has none.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "known_constraints"
    )]
    pub lifted: Vec<BotConstraint>,
    /// Whether it looks around, and when. An older record has it off.
    #[serde(default, skip_serializing_if = "is_default")]
    pub look_around: LookAround,
    /// When its last look around started, in milliseconds since 1970.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look_around_started_ms: Option<u64>,
    /// How many of its last look arounds failed in a row.
    #[serde(default, skip_serializing_if = "is_default")]
    pub look_around_failures: u32,
    /// Whether it runs on a schedule, when, and with what request. An
    /// older record has it off.
    #[serde(default, skip_serializing_if = "is_default")]
    pub schedule: Schedule,
    /// When its schedule was last turned on or given other times: no
    /// time before runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_since_ms: Option<u64>,
    /// The last time of its schedule that ran, was missed or held back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_done_ms: Option<u64>,
    /// How many of its last runs on the schedule failed in a row.
    #[serde(default, skip_serializing_if = "is_default")]
    pub schedule_failures: u32,
    /// Its runs on the schedule, oldest first, the newest
    /// [`SCHEDULE_HISTORY_LIMIT`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedule_history: Vec<ScheduleRun>,
    /// Whether the user has stopped it: it takes no work, no question,
    /// no marked issue and no consult, and neither looks around nor
    /// runs on its schedule, until they resume it. Only the window
    /// changes it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stopped: bool,
    /// What a newer build wrote, kept as it is.
    #[serde(flatten)]
    other: Map<String, Value>,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl Bot {
    /// The memory file in its home.
    pub fn memory_path(&self) -> PathBuf {
        self.home.join(BOT_MEMORY_FILE)
    }
}

/// What a bot is made with, or changed to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BotValues {
    pub name: String,
    pub role: Option<String>,
    pub repositories: Vec<PathBuf>,
    pub purpose: String,
    /// The name of its character. A new bot without one has the one its
    /// name picks; a bot changed without one keeps its own.
    pub character: Option<String>,
    /// The constraints lifted. Only the form gives them.
    pub lifted: Vec<BotConstraint>,
    /// Whether it looks around, and when. Only the form gives it.
    pub look_around: LookAround,
    /// Whether it runs on a schedule, when, and with what request. Only
    /// the form gives it.
    pub schedule: Schedule,
}

/// Whether a deleted bot's memory file stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryOnDelete {
    Keep,
    Remove,
}

/// Why a bot was not made, changed or deleted. Nothing was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BotError {
    NoName,
    /// `.` or `..`, which name folders already.
    ReservedName(String),
    /// A name that starts with a dot names a hidden folder.
    StartsWithDot,
    /// A character that a folder's name cannot have.
    BadCharacter(char),
    NameTooLong,
    /// The bot with this name has it, whatever the case.
    NameTaken(String),
    RepositoryNotAbsolute(PathBuf),
    /// The bot `bot` looks after the repository.
    RepositoryTaken {
        repository: PathBuf,
        bot: String,
    },
    /// A folder is at the place of the new home: the memory of a bot that
    /// was deleted, say.
    HomeTaken(PathBuf),
    NoBot(String),
    /// The schedule is on without a request.
    ScheduleWithoutRequest,
    /// The request of the schedule has over [`SCHEDULE_REQUEST_LIMIT`]
    /// bytes.
    ScheduleRequestTooLong,
    /// The window keeps no records.
    NotSaved,
    Failed(TaskError),
}

impl fmt::Display for BotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoName => f.write_str("a bot needs a name"),
            Self::ReservedName(name) => write!(f, "{name} cannot name a folder"),
            Self::StartsWithDot => f.write_str("the name of a bot cannot start with a dot"),
            Self::BadCharacter(ch) => write!(f, "the name of a bot cannot have {ch:?}"),
            Self::NameTooLong => write!(f, "the name of a bot has over {NAME_LIMIT} bytes"),
            Self::NameTaken(name) => write!(f, "the bot {name} has the name"),
            Self::RepositoryNotAbsolute(path) => {
                write!(
                    f,
                    "a repository must be an absolute path: {}",
                    path.display()
                )
            }
            Self::RepositoryTaken { repository, bot } => {
                write!(f, "the bot {bot} looks after {}", repository.display())
            }
            Self::HomeTaken(path) => write!(f, "a folder is there already: {}", path.display()),
            Self::NoBot(name) => write!(f, "there is no bot {name}"),
            Self::ScheduleWithoutRequest => f.write_str("a schedule that is on needs a request"),
            Self::ScheduleRequestTooLong => write!(
                f,
                "the request of a schedule has over {SCHEDULE_REQUEST_LIMIT} bytes"
            ),
            Self::NotSaved => f.write_str("this window keeps no records"),
            Self::Failed(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for BotError {}

impl From<TaskError> for BotError {
    fn from(error: TaskError) -> Self {
        Self::Failed(error)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct BotsFile {
    version: u64,
    #[serde(default)]
    bots: Vec<Bot>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

impl Default for BotsFile {
    fn default() -> Self {
        Self {
            version: VERSION,
            bots: Vec::new(),
            other: Map::new(),
        }
    }
}

/// `bots.json` beside the session file at `session`.
pub fn bots_path_beside(session: &Path) -> PathBuf {
    session.with_file_name("bots.json")
}

/// The folder of the homes of the bots, beside the session file at
/// `session`.
pub fn bot_homes_beside(session: &Path) -> PathBuf {
    session.with_file_name("bots")
}

/// `name` without the blanks around it, if it can name a bot's home.
pub fn check_bot_name(name: &str) -> Result<&str, BotError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(BotError::NoName);
    }
    if name == "." || name == ".." {
        return Err(BotError::ReservedName(name.to_owned()));
    }
    if let Some(bad) = name
        .chars()
        .find(|ch| matches!(ch, '/' | ':' | '\\') || ch.is_control())
    {
        return Err(BotError::BadCharacter(bad));
    }
    if name.starts_with('.') {
        return Err(BotError::StartsWithDot);
    }
    if name.len() > NAME_LIMIT {
        return Err(BotError::NameTooLong);
    }
    Ok(name)
}

/// Whether two names are the same to a folder that ignores case.
fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Whether both paths are the same file.
fn same_file(a: &Path, b: &Path) -> bool {
    match (a.metadata(), b.metadata()) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

/// The bots file and the homes beside it.
#[derive(Debug, Default)]
pub struct BotStore {
    path: Option<PathBuf>,
}

impl BotStore {
    /// The store of the bots file at `path`, with the homes in `bots/`
    /// beside it. Nothing is read or written until the store is asked.
    /// Without a path there are no bots, and none can be made.
    pub fn open(path: Option<&Path>) -> Self {
        Self {
            path: path.map(Path::to_owned),
        }
    }

    fn path(&self) -> Result<&Path, BotError> {
        self.path.as_deref().ok_or(BotError::NotSaved)
    }

    fn homes(path: &Path) -> PathBuf {
        path.with_file_name("bots")
    }

    pub fn bots(&self) -> Result<Vec<Bot>, BotError> {
        match &self.path {
            Some(path) => Ok(read::<BotsFile>(path, WHAT)?.bots),
            None => Ok(Vec::new()),
        }
    }

    /// Makes a bot, with its home and an empty memory file in it. A
    /// memory file that is there already is kept as it is.
    pub fn create(&self, values: BotValues) -> Result<Bot, BotError> {
        let path = self.path()?;
        let homes = Self::homes(path);
        update(path, WHAT, |file: &mut BotsFile| -> Result<_, BotError> {
            let values = checked(file, None, values)?;
            let home = homes.join(&values.name);
            make_home(&home)?;
            let character = values
                .character
                .unwrap_or_else(|| Character::of_bot(&values.name).name().to_owned());
            let bot = Bot {
                name: values.name,
                role: values.role,
                repositories: values.repositories,
                purpose: values.purpose,
                home,
                character: Some(character),
                lifted: values.lifted,
                look_around: values.look_around,
                look_around_started_ms: None,
                look_around_failures: 0,
                schedule_since_ms: values.schedule.on.then(now_ms),
                schedule: values.schedule,
                schedule_done_ms: None,
                schedule_failures: 0,
                schedule_history: Vec::new(),
                stopped: false,
                other: Map::new(),
            };
            file.bots.push(bot.clone());
            Ok(bot)
        })
    }

    /// Changes the bot named `name`. A new name moves its home.
    pub fn change(&self, name: &str, values: BotValues) -> Result<Bot, BotError> {
        let path = self.path()?;
        let homes = Self::homes(path);
        let mut moved: Option<(PathBuf, PathBuf)> = None;
        let result = update(path, WHAT, |file: &mut BotsFile| -> Result<_, BotError> {
            let at = file
                .bots
                .iter()
                .position(|bot| bot.name == name)
                .ok_or_else(|| BotError::NoBot(name.to_owned()))?;
            let values = checked(file, Some(at), values)?;
            let bot = &mut file.bots[at];
            if values.name != bot.name {
                let home = homes.join(&values.name);
                let taken = home.symlink_metadata().is_ok() && !same_file(&home, &bot.home);
                if taken {
                    return Err(BotError::HomeTaken(home));
                }
                if bot.home.exists() {
                    fs::rename(&bot.home, &home).map_err(|error| {
                        BotError::Failed(TaskError::new(format!(
                            "the home of the bot could not be moved ({})",
                            error.kind()
                        )))
                    })?;
                    moved = Some((home.clone(), bot.home.clone()));
                } else {
                    make_home(&home)?;
                }
                bot.home = home;
            }
            bot.name = values.name;
            bot.role = values.role;
            bot.repositories = values.repositories;
            bot.purpose = values.purpose;
            bot.lifted = values.lifted;
            // Turned on again, it counts its failures from none.
            if values.look_around.on && !bot.look_around.on {
                bot.look_around_failures = 0;
            }
            bot.look_around = values.look_around;
            // Turned on, or given other times, it runs from now on and
            // counts its failures from none.
            if values.schedule.on && !bot.schedule.on {
                bot.schedule_failures = 0;
            }
            if values.schedule.on
                && (!bot.schedule.on || bot.schedule.times_differ(&values.schedule))
            {
                bot.schedule_since_ms = Some(now_ms());
            }
            bot.schedule = values.schedule;
            if values.character.is_some() {
                bot.character = values.character;
            }
            Ok(bot.clone())
        });
        // The record still has the home where it was.
        if result.is_err()
            && let Some((to, from)) = moved
        {
            let _ = fs::rename(to, from);
        }
        result
    }

    /// Stops the bot named `name`, or resumes it. It is kept through a
    /// change of its form and a restart.
    pub fn set_stopped(&self, name: &str, stopped: bool) -> Result<Bot, BotError> {
        self.with_bot(name, |bot| {
            bot.stopped = stopped;
            bot.clone()
        })
    }

    /// Writes down that a look around of the bot named `name` started at
    /// `now_ms`.
    pub fn look_around_started(&self, name: &str, now_ms: u64) -> Result<(), BotError> {
        self.with_bot(name, |bot| bot.look_around_started_ms = Some(now_ms))
    }

    /// Writes down how a look around of the bot named `name` ended. The
    /// [`LOOK_AROUND_FAILURE_LIMIT`]th failure in a row turns looking
    /// around off, and gives true; a success starts the count again.
    pub fn look_around_ended(&self, name: &str, failed: bool) -> Result<bool, BotError> {
        self.with_bot(name, |bot| {
            if !failed {
                bot.look_around_failures = 0;
                return false;
            }
            bot.look_around_failures = bot.look_around_failures.saturating_add(1);
            let off = bot.look_around.on && bot.look_around_failures >= LOOK_AROUND_FAILURE_LIMIT;
            if off {
                bot.look_around.on = false;
            }
            off
        })
    }

    /// Writes down that `count` times of the schedule of the bot named
    /// `name`, the last at `slot_ms`, went by without it.
    pub fn schedule_missed(
        &self,
        name: &str,
        slot_ms: u64,
        count: u32,
        now_ms: u64,
    ) -> Result<(), BotError> {
        self.with_bot(name, |bot| {
            took(
                bot,
                ScheduleRun {
                    slot_ms,
                    at_ms: now_ms,
                    outcome: ScheduleOutcome::Missed,
                    missed: count,
                },
            )
        })
    }

    /// Writes down that the time `slot_ms` of the schedule of the bot
    /// named `name` was held back by the limit of a day.
    pub fn schedule_held(&self, name: &str, slot_ms: u64, now_ms: u64) -> Result<(), BotError> {
        self.with_bot(name, |bot| {
            took(
                bot,
                ScheduleRun {
                    slot_ms,
                    at_ms: now_ms,
                    outcome: ScheduleOutcome::Limit,
                    missed: 0,
                },
            )
        })
    }

    /// Writes down that a run for the time `slot_ms` of the schedule of
    /// the bot named `name` started at `now_ms`.
    pub fn schedule_started(&self, name: &str, slot_ms: u64, now_ms: u64) -> Result<(), BotError> {
        self.with_bot(name, |bot| {
            took(
                bot,
                ScheduleRun {
                    slot_ms,
                    at_ms: now_ms,
                    outcome: ScheduleOutcome::Running,
                    missed: 0,
                },
            )
        })
    }

    /// Writes down how the run for the time `slot_ms` of the schedule of
    /// the bot named `name` ended. The [`SCHEDULE_FAILURE_LIMIT`]th
    /// failure in a row turns the schedule off, and gives true; one done
    /// starts the count again, and one stopped or cut off counts nothing.
    pub fn schedule_ended(
        &self,
        name: &str,
        slot_ms: u64,
        outcome: ScheduleOutcome,
    ) -> Result<bool, BotError> {
        self.with_bot(name, |bot| {
            if let Some(run) = bot
                .schedule_history
                .iter_mut()
                .rev()
                .find(|run| run.slot_ms == slot_ms && run.outcome == ScheduleOutcome::Running)
            {
                run.outcome = outcome;
            }
            match outcome {
                ScheduleOutcome::Done => {
                    bot.schedule_failures = 0;
                    false
                }
                ScheduleOutcome::Failed => {
                    bot.schedule_failures = bot.schedule_failures.saturating_add(1);
                    let off = bot.schedule.on && bot.schedule_failures >= SCHEDULE_FAILURE_LIMIT;
                    if off {
                        bot.schedule.on = false;
                    }
                    off
                }
                _ => false,
            }
        })
    }

    fn with_bot<T>(&self, name: &str, change: impl FnOnce(&mut Bot) -> T) -> Result<T, BotError> {
        let path = self.path()?;
        update(path, WHAT, |file: &mut BotsFile| -> Result<_, BotError> {
            let bot = file
                .bots
                .iter_mut()
                .find(|bot| bot.name == name)
                .ok_or_else(|| BotError::NoBot(name.to_owned()))?;
            Ok(change(bot))
        })
    }

    /// Deletes the record of the bot named `name`. With
    /// [`MemoryOnDelete::Remove`] its memory file goes too, and its home
    /// if nothing else is in it.
    pub fn delete(&self, name: &str, memory: MemoryOnDelete) -> Result<(), BotError> {
        let path = self.path()?;
        let bot = update(path, WHAT, |file: &mut BotsFile| -> Result<_, BotError> {
            let at = file
                .bots
                .iter()
                .position(|bot| bot.name == name)
                .ok_or_else(|| BotError::NoBot(name.to_owned()))?;
            Ok(file.bots.remove(at))
        })?;
        if memory == MemoryOnDelete::Remove {
            match fs::remove_file(bot.memory_path()) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(BotError::Failed(TaskError::new(format!(
                        "the memory file of the bot could not be removed ({})",
                        error.kind()
                    ))));
                }
            }
            // A home with other files in it stays.
            let _ = fs::remove_dir(&bot.home);
        }
        Ok(())
    }
}

/// Writes `run` into the history of `bot`, which keeps the newest
/// [`SCHEDULE_HISTORY_LIMIT`], and takes its time as done.
fn took(bot: &mut Bot, run: ScheduleRun) {
    bot.schedule_done_ms = Some(bot.schedule_done_ms.unwrap_or(0).max(run.slot_ms));
    bot.schedule_history.push(run);
    let over = bot
        .schedule_history
        .len()
        .saturating_sub(SCHEDULE_HISTORY_LIMIT);
    bot.schedule_history.drain(..over);
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// `values` with the name checked and the repositories each once, if
/// the bot at `at` of `file`, or a new one, can have them.
fn checked(file: &BotsFile, at: Option<usize>, values: BotValues) -> Result<BotValues, BotError> {
    let name = check_bot_name(&values.name)?.to_owned();
    let others = || {
        file.bots
            .iter()
            .enumerate()
            .filter(move |(index, _)| Some(*index) != at)
            .map(|(_, bot)| bot)
    };
    if let Some(other) = others().find(|bot| same_name(&bot.name, &name)) {
        return Err(BotError::NameTaken(other.name.clone()));
    }
    let schedule = values.schedule.checked();
    if schedule.request.len() > SCHEDULE_REQUEST_LIMIT {
        return Err(BotError::ScheduleRequestTooLong);
    }
    if schedule.on && schedule.request.trim().is_empty() {
        return Err(BotError::ScheduleWithoutRequest);
    }
    let mut repositories: Vec<PathBuf> = Vec::new();
    for repository in values.repositories {
        if !repository.is_absolute() {
            return Err(BotError::RepositoryNotAbsolute(repository));
        }
        if let Some(other) = others().find(|bot| bot.repositories.contains(&repository)) {
            return Err(BotError::RepositoryTaken {
                repository,
                bot: other.name.clone(),
            });
        }
        if !repositories.contains(&repository) {
            repositories.push(repository);
        }
    }
    Ok(BotValues {
        name,
        role: values.role.filter(|role| !role.trim().is_empty()),
        repositories,
        purpose: values.purpose,
        character: values.character,
        lifted: in_order(&values.lifted),
        look_around: values.look_around,
        schedule,
    })
}

/// Makes `home` the owner's alone, with an empty memory file in it if it
/// has none.
fn make_home(home: &Path) -> Result<(), BotError> {
    let failed = |error: std::io::Error| {
        BotError::Failed(TaskError::new(format!(
            "the home of the bot could not be made ({})",
            error.kind()
        )))
    };
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(home)
        .map_err(failed)?;
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(home.join(BOT_MEMORY_FILE))
    {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(failed(error)),
    }
}
