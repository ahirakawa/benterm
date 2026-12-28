//! Looking around in the window: the app starts a look around of a bot
//! whose form turned it on, when its hours and its interval say so (see
//! `benterm_task::look_around_due`), and only while all the work is not
//! stopped, the bot is not running, no issue handed to it waits, no work
//! it asked for is open, and fewer than
//! [`LOOK_AROUND_UNANSWERED_LIMIT`] of its questions wait for an answer.
//!
//! The look around runs behind the window and ends by itself. The app
//! ends one over its minutes, and counts that as a failure, as it does
//! an exit with another code than 0 and a start that did not go. Stop
//! All Work and the bot's own start end it without counting. From its
//! pane the app takes `bot ask`, and `issue list` of the repositories
//! the bot looks after if its form lifted the listing when the look
//! around started; `bot work` and `issue add` are refused.

use std::time::SystemTime;

use benterm_layout::PaneId;
use benterm_task::{
    Bot, BotConstraint, LOOK_AROUND_FAILURE_LIMIT, LOOK_AROUND_UNANSWERED_LIMIT, look_around_due,
    look_around_overdue,
};
use gpui::{Context, Window};

use crate::BentermWindow;

/// A look around that runs.
#[derive(Clone, Debug)]
pub(crate) struct LookingAround {
    bot: String,
    pane: PaneId,
    started_ms: u64,
    /// Whether the bot's form lifted the listing of the issues when it
    /// started.
    lists_issues: bool,
    /// The time of the schedule it runs for, when it is a run on the
    /// schedule and not a look around.
    pub(crate) slot_ms: Option<u64>,
}

impl LookingAround {
    pub(crate) fn new(bot: &Bot, pane: PaneId, started_ms: u64, slot_ms: Option<u64>) -> Self {
        Self {
            bot: bot.name.clone(),
            pane,
            started_ms,
            lists_issues: bot.lifted.contains(&BotConstraint::IssueList),
            slot_ms,
        }
    }

    pub(crate) fn bot(&self) -> &str {
        &self.bot
    }

    pub(crate) fn pane(&self) -> PaneId {
        self.pane
    }

    pub(crate) fn started_ms(&self) -> u64 {
        self.started_ms
    }
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

impl BentermWindow {
    /// The pane of the look around of the bot named `name`, while it
    /// runs.
    pub fn bot_looking_around(&self, name: &str) -> Option<PaneId> {
        self.bots
            .looking
            .iter()
            .find(|looking| looking.bot == name && looking.slot_ms.is_none())
            .map(|looking| looking.pane)
    }

    /// Whether a look around or a run on the schedule of the bot named
    /// `name` runs: only one of them runs at a time.
    pub(crate) fn bot_reads_alone(&self, name: &str) -> bool {
        self.bots.looking.iter().any(|looking| looking.bot == name)
    }

    /// The name of the bot whose look around, or run on the schedule,
    /// runs in `pane`.
    pub(crate) fn looking_bot_in(&self, pane: u64) -> Option<String> {
        self.bots
            .looking
            .iter()
            .find(|looking| looking.pane.get() == pane)
            .map(|looking| looking.bot.clone())
    }

    /// Whether the look around in `pane` may list the local issues of
    /// `repository`: its bot's form lifted that when it started, and still
    /// does, and the bot looks after the repository. None when no look
    /// around runs there.
    pub(crate) fn look_around_may_list_issues(
        &self,
        pane: u64,
        repository: Option<&str>,
    ) -> Option<Result<(), String>> {
        let looking = self
            .bots
            .looking
            .iter()
            .find(|looking| looking.pane.get() == pane)?;
        let bot = self.bots().iter().find(|bot| bot.name == looking.bot);
        let lifted = looking.lists_issues
            && bot.is_some_and(|bot| bot.lifted.contains(&BotConstraint::IssueList));
        if !lifted {
            return Some(Err(format!(
                "pane {pane} is the look around of the bot {}, which may not list the issues",
                looking.bot
            )));
        }
        let asked = repository.map(|repository| {
            let path = std::path::PathBuf::from(repository);
            path.canonicalize().unwrap_or(path)
        });
        let looked_after = asked.as_ref().is_some_and(|asked| {
            bot.is_some_and(|bot| {
                bot.repositories
                    .iter()
                    .any(|own| own == asked || own.canonicalize().ok().as_ref() == Some(asked))
            })
        });
        Some(if looked_after {
            Ok(())
        } else {
            Err(format!(
                "the bot {} does not look after {}; it lists the issues only of its own \
                 repositories, each with --repository",
                looking.bot,
                repository.unwrap_or("all the repositories")
            ))
        })
    }

    /// Whether `bot` is free to look around or to run on its schedule: it
    /// is not stopped, running, looking around, nor on its schedule, and
    /// nothing waits for it.
    pub(crate) fn free_to_look_around(&self, bot: &Bot) -> bool {
        !bot.stopped
            && !bot.repositories.is_empty()
            && self.bot_agent(&bot.name).is_none()
            && !self.bot_reads_alone(&bot.name)
            && !self.handed_issues.waits_for(&bot.name)
            && !self.bot_work.open_for(&bot.name)
            && self.needs_you.unanswered(&bot.name) < LOOK_AROUND_UNANSWERED_LIMIT
    }

    /// What the app does with the look arounds every few seconds: ends
    /// those over their minutes, ends them all while all the work is
    /// stopped, and starts those whose time has come.
    pub(crate) fn check_look_around(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = now_ms();
        let overdue: Vec<LookingAround> = self
            .bots
            .looking
            .iter()
            .filter(|looking| {
                looking.slot_ms.is_none() && look_around_overdue(looking.started_ms, now)
            })
            .cloned()
            .collect();
        for looking in overdue {
            self.end_look_around(&looking, Some(true), window, cx);
        }
        if self.bot_work_is_stopped() {
            for looking in self.bots.looking.clone() {
                if looking.slot_ms.is_none() {
                    self.end_look_around(&looking, None, window, cx);
                }
            }
            return;
        }
        // Before the user's shell has given its environment, `benterm`
        // and `claude` are not found on its `PATH` yet.
        if self
            .shells
            .as_ref()
            .is_none_or(|shells| shells.login_env.is_pending())
        {
            return;
        }
        self.bots.read();
        let offset = crate::progress_board::utc_offset();
        let due: Vec<Bot> = self
            .bots()
            .iter()
            .filter(|bot| look_around_due(bot, now, offset) && self.free_to_look_around(bot))
            .cloned()
            .collect();
        for bot in due {
            if let Err(error) = self.bots.store().look_around_started(&bot.name, now) {
                eprintln!(
                    "benterm: could not record the look around of the bot {}: {error}",
                    bot.name
                );
                continue;
            }
            match self.start_look_around(&bot, None, window, cx) {
                Ok(pane) => self
                    .bots
                    .looking
                    .push(LookingAround::new(&bot, pane, now, None)),
                Err(error) => {
                    self.bots.launch_notice = Some(error);
                    self.look_around_ended(&bot.name, true);
                }
            }
        }
        self.bots.read();
        cx.notify();
    }

    /// Ends the look around of the bot named `name`, without counting it,
    /// if one runs.
    pub(crate) fn cancel_look_around(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self
            .bots
            .looking
            .iter()
            .find(|looking| looking.bot == name && looking.slot_ms.is_none())
            .cloned();
        if let Some(looking) = found {
            self.end_look_around(&looking, None, window, cx);
        }
    }

    /// Ends `looking`, and writes down whether it `failed`; none counts
    /// nothing.
    fn end_look_around(
        &mut self,
        looking: &LookingAround,
        failed: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.bots
            .looking
            .retain(|running| running.pane != looking.pane);
        if let Some(failed) = failed {
            self.look_around_ended(&looking.bot, failed);
        }
        self.end_agent(looking.pane, window, cx);
    }

    /// The terminal `pane` has closed: if a look around ran there, how
    /// its program exited is written down.
    pub(crate) fn look_around_closed(&mut self, pane: PaneId, exit_code: Option<i32>) {
        let Some(at) = self
            .bots
            .looking
            .iter()
            .position(|looking| looking.pane == pane)
        else {
            return;
        };
        let looking = self.bots.looking.remove(at);
        let failed = exit_code != Some(0);
        match looking.slot_ms {
            None => self.look_around_ended(&looking.bot, failed),
            Some(slot) => self.scheduled_run_ended(&looking.bot, slot, failed),
        }
    }

    /// Writes down how a look around of the bot named `name` ended, and
    /// says in the bar when that turned it off.
    fn look_around_ended(&mut self, name: &str, failed: bool) {
        match self.bots.store().look_around_ended(name, failed) {
            Ok(true) => {
                self.bots.launch_notice = Some(format!(
                    "Bot「{name}」の見回りが続けて{LOOK_AROUND_FAILURE_LIMIT}回失敗したので、見回りを切りました。\
                     入れ直すときは、Bot のフォームで見回りをするに印を付けてください。"
                ));
            }
            Ok(false) => {}
            Err(error) => {
                eprintln!("benterm: could not record the look around of the bot {name}: {error}");
            }
        }
        self.bots.read();
    }
}
