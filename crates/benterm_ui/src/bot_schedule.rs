//! Schedules in the window: when the time the form of a bot gives has
//! come (see `benterm_task::schedule_due`), the app starts the bot behind
//! the window with the request of its form and the settings of a look
//! around, which keep it to reading. It waits for the bot as a look
//! around does, and never runs beside the bot's look around; a time it
//! could not run within the hour is written down as missed.
//!
//! Nothing starts while all the work is stopped, nor for two minutes
//! after the machine wakes, nor past [`SCHEDULE_RUNS_PER_DAY`] runs of a
//! bot in 24 hours. Turning the schedule off, deleting the bot, starting
//! it and Stop All Work end the run; the app ends one over its minutes
//! and counts that as a failure, as it does an exit with another code
//! than 0 and a start that did not go. Failures in a row turn the
//! schedule off, which a line in Needs You says. From its pane the app
//! takes what it takes from a look around.

use benterm_layout::PaneId;
use benterm_task::{
    Bot, BotQuestion, SCHEDULE_FAILURE_LIMIT, SCHEDULE_RUNS_PER_DAY, ScheduleDue, ScheduleOutcome,
    look_around_overdue, schedule_due, schedule_runs_in_a_day,
};
use gpui::{Context, Window};

use crate::BentermWindow;
use crate::look_around::{LookingAround, now_ms};

impl BentermWindow {
    /// The pane of the run on the schedule of the bot named `name`, while
    /// it runs.
    pub fn bot_on_schedule(&self, name: &str) -> Option<PaneId> {
        self.bots
            .looking
            .iter()
            .find(|looking| looking.bot() == name && looking.slot_ms.is_some())
            .map(|looking| looking.pane())
    }

    /// What the app does with the schedules every few seconds: ends the
    /// runs that are over their minutes, whose schedule is off or whose
    /// bot is gone, ends them all while all the work is stopped, writes
    /// down the times that went by, and starts those that have come.
    pub(crate) fn check_schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = now_ms();
        let settled = self.bots.wake.settled(now);
        self.bots.read();
        let stopped = self.bot_work_is_stopped();
        let ending: Vec<(LookingAround, ScheduleOutcome)> = self
            .bots
            .looking
            .iter()
            .filter(|looking| looking.slot_ms.is_some())
            .filter_map(|looking| {
                let on = self
                    .bots()
                    .iter()
                    .any(|bot| bot.name == looking.bot() && bot.schedule.on && !bot.stopped);
                if stopped || !on {
                    Some((looking.clone(), ScheduleOutcome::Stopped))
                } else if look_around_overdue(looking.started_ms(), now) {
                    Some((looking.clone(), ScheduleOutcome::Failed))
                } else {
                    None
                }
            })
            .collect();
        for (looking, outcome) in ending {
            self.end_scheduled_run(&looking, outcome, window, cx);
        }
        self.write_down_interrupted();
        if stopped {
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
        let offset = crate::progress_board::utc_offset();
        let bots: Vec<Bot> = self.bots().to_vec();
        for bot in bots {
            // A stopped bot's times go by as they do while all work is
            // stopped.
            if bot.stopped {
                continue;
            }
            let store = self.bots.store();
            let written = match schedule_due(&bot, now, offset) {
                ScheduleDue::Nothing => continue,
                ScheduleDue::Missed { slot_ms, count } => {
                    store.schedule_missed(&bot.name, slot_ms, count, now)
                }
                ScheduleDue::Run(slot) => {
                    if !settled || !self.free_to_look_around(&bot) {
                        continue;
                    }
                    if schedule_runs_in_a_day(&bot, now) >= SCHEDULE_RUNS_PER_DAY {
                        store.schedule_held(&bot.name, slot, now)
                    } else {
                        self.start_scheduled_run(&bot, slot, now, window, cx);
                        continue;
                    }
                }
            };
            if let Err(error) = written {
                eprintln!(
                    "benterm: could not record the schedule of the bot {}: {error}",
                    bot.name
                );
            }
        }
        self.bots.read();
        cx.notify();
    }

    fn start_scheduled_run(
        &mut self,
        bot: &Bot,
        slot: u64,
        now: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.bots.store().schedule_started(&bot.name, slot, now) {
            eprintln!(
                "benterm: could not record the schedule of the bot {}: {error}",
                bot.name
            );
            return;
        }
        let request = bot.schedule.request.clone();
        match self.start_look_around(bot, Some(&request), window, cx) {
            Ok(pane) => self
                .bots
                .looking
                .push(LookingAround::new(bot, pane, now, Some(slot))),
            Err(error) => {
                self.bots.launch_notice = Some(error);
                self.scheduled_run_ended(&bot.name, slot, true);
            }
        }
    }

    /// Writes down as cut off the runs the history has as running that
    /// do not run, as when the app closed while they ran.
    fn write_down_interrupted(&mut self) {
        let cut: Vec<(String, u64)> = self
            .bots()
            .iter()
            .flat_map(|bot| {
                bot.schedule_history
                    .iter()
                    .filter(|run| run.outcome == ScheduleOutcome::Running)
                    .map(|run| (bot.name.clone(), run.slot_ms))
            })
            .filter(|(name, slot)| {
                !self
                    .bots
                    .looking
                    .iter()
                    .any(|looking| looking.bot() == name && looking.slot_ms == Some(*slot))
            })
            .collect();
        for (name, slot) in &cut {
            if let Err(error) =
                self.bots
                    .store()
                    .schedule_ended(name, *slot, ScheduleOutcome::Interrupted)
            {
                eprintln!("benterm: could not record the schedule of the bot {name}: {error}");
            }
        }
        if !cut.is_empty() {
            self.bots.read();
        }
    }

    /// Ends the run on the schedule of the bot named `name`, as stopped,
    /// if one runs.
    pub(crate) fn cancel_scheduled_run(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self
            .bots
            .looking
            .iter()
            .find(|looking| looking.bot() == name && looking.slot_ms.is_some())
            .cloned();
        if let Some(looking) = found {
            self.end_scheduled_run(&looking, ScheduleOutcome::Stopped, window, cx);
        }
    }

    fn end_scheduled_run(
        &mut self,
        looking: &LookingAround,
        outcome: ScheduleOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.bots
            .looking
            .retain(|running| running.pane() != looking.pane());
        // A deleted bot has no history to write in.
        let kept = self.bots().iter().any(|bot| bot.name == looking.bot());
        if let Some(slot) = looking.slot_ms
            && kept
        {
            self.write_down_end(looking.bot(), slot, outcome);
        }
        self.end_agent(looking.pane(), window, cx);
    }

    /// Writes down how the run for the time `slot` of the schedule of the
    /// bot named `name` ended, by whether it `failed`.
    pub(crate) fn scheduled_run_ended(&mut self, name: &str, slot: u64, failed: bool) {
        let outcome = if failed {
            ScheduleOutcome::Failed
        } else {
            ScheduleOutcome::Done
        };
        self.write_down_end(name, slot, outcome);
    }

    /// Writes down `outcome`, and says in Needs You when failures turned
    /// the schedule off.
    fn write_down_end(&mut self, name: &str, slot: u64, outcome: ScheduleOutcome) {
        match self.bots.store().schedule_ended(name, slot, outcome) {
            Ok(true) => {
                let line = BotQuestion {
                    text: format!(
                        "スケジュールの実行が続けて{SCHEDULE_FAILURE_LIMIT}回失敗したので、\
                         Bot「{name}」のスケジュールを切りました。\
                         入れ直すときは、Bot のフォームでスケジュールで動かすに印を付けてください。"
                    ),
                    options: vec!["OK".to_owned()],
                };
                if let Err(error) = self.needs_you.store().ask(name, vec![line]) {
                    eprintln!(
                        "benterm: could not say that the schedule of the bot {name} was turned off: {error}"
                    );
                }
                self.needs_you.read();
            }
            Ok(false) => {}
            Err(error) => {
                eprintln!("benterm: could not record the schedule of the bot {name}: {error}");
            }
        }
        self.bots.read();
    }
}
