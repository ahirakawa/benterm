//! The `[bot_work]` section: the limits on the workers the app starts
//! for bots with `benterm bot work`.

use toml::Table;

use crate::read::Reader;

/// The fewest and the most workers at a time.
pub const BOT_WORK_RUNNING_RANGE: (usize, usize) = (1, 16);
/// The fewest and the most workers a repository gets in a day.
pub const BOT_WORK_PER_DAY_RANGE: (usize, usize) = (1, 100);
/// The shortest and the longest time of one worker, in minutes.
pub const BOT_WORK_MINUTES_RANGE: (usize, usize) = (1, 1440);
/// The fewest and the most pull requests not merged for a repository.
pub const BOT_WORK_PULL_REQUESTS_RANGE: (usize, usize) = (1, 100);

/// The limits on the workers the app starts for bots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotWorkSettings {
    /// How many workers run at a time, across the repositories.
    pub max_running: usize,
    /// How many workers start for one repository in 24 hours.
    pub max_per_day: usize,
    /// How long one worker may work before the app stops it.
    pub max_minutes: usize,
    /// How many pull requests of the workers of a repository may be open
    /// before no more start for it.
    pub max_open_pull_requests: usize,
}

impl BotWorkSettings {
    pub(crate) const KEYS: &'static [&'static str] = &[
        "max_running",
        "max_per_day",
        "max_minutes",
        "max_open_pull_requests",
    ];

    pub(crate) fn read(r: &mut Reader, table: Option<&Table>) -> Self {
        let d = Self::default();
        let path = "bot_work";
        r.unknown_keys(table, path, Self::KEYS);
        Self {
            max_running: r.count(
                table,
                path,
                "max_running",
                d.max_running,
                BOT_WORK_RUNNING_RANGE,
            ),
            max_per_day: r.count(
                table,
                path,
                "max_per_day",
                d.max_per_day,
                BOT_WORK_PER_DAY_RANGE,
            ),
            max_minutes: r.count(
                table,
                path,
                "max_minutes",
                d.max_minutes,
                BOT_WORK_MINUTES_RANGE,
            ),
            max_open_pull_requests: r.count(
                table,
                path,
                "max_open_pull_requests",
                d.max_open_pull_requests,
                BOT_WORK_PULL_REQUESTS_RANGE,
            ),
        }
    }
}

impl Default for BotWorkSettings {
    fn default() -> Self {
        Self {
            max_running: 1,
            max_per_day: 3,
            max_minutes: 120,
            max_open_pull_requests: 2,
        }
    }
}
