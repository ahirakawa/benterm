//! The marked local issues the app hands to the bots.
//!
//! An issue that `pickup` takes up goes to the first bot that looks
//! after its repository, once: `benterm_task::HandedIssues` keeps that
//! it went, beside the session file. The bot is given it in its terminal
//! while it runs and takes marked pastes, or else in its first message:
//! the app starts a bot that does not run. An issue of a repository that
//! no bot looks after, or whose bot the user has stopped, stays in the
//! list, which says so.
//!
//! What the bot does with it is up to the mode it was handed with: a
//! `plan` issue gets no worker, and the worker of any other waits for
//! the approval the mode asks for (see `BentermWindow::work_for_bot`). A
//! worker starts only while the issue still says what it said when it
//! was handed.
//!
//! The app looks at the issues as often as at the work of the bots, and
//! hands none while the user has stopped all work.

use std::path::{Path, PathBuf};

use benterm_task::{
    Bot, HandedIssue, HandedIssues, IssueSource, PickupIssue, PickupMode, pickup,
    read_local_issues, tasks_for_issue,
};
use gpui::{Context, Window};

use crate::BentermWindow;
use crate::session_list::Unsent;

/// The handed issues, as the file held them when last read.
#[derive(Default)]
pub(crate) struct Handing {
    store: HandedIssues,
    handed: Vec<HandedIssue>,
    /// The bots the app could not start to give them their issues. They
    /// are not started again for that while the window is open; the user
    /// can still open them.
    failed: Vec<String>,
}

impl Handing {
    /// Whether an issue handed to the bot named `bot` has not been given
    /// to it yet.
    pub(crate) fn waits_for(&self, bot: &str) -> bool {
        self.handed
            .iter()
            .any(|handed| handed.bot == bot && handed.untold)
    }

    pub(crate) fn new(store: HandedIssues) -> Self {
        let mut handing = Self {
            store,
            ..Self::default()
        };
        handing.read();
        handing
    }

    pub(crate) fn store(&self) -> &HandedIssues {
        &self.store
    }

    pub(crate) fn read(&mut self) {
        match self.store.handed() {
            Ok(handed) => self.handed = handed,
            Err(error) => eprintln!("benterm: could not read the handed issues: {error}"),
        }
    }

    /// The local issue `number` of `repository`, if it was handed.
    pub(crate) fn find(&self, repository: &Path, number: u64) -> Option<&HandedIssue> {
        self.handed.iter().find(|handed| {
            handed.repository == repository
                && handed.issue.source == IssueSource::Local
                && handed.issue.number == number
        })
    }
}

impl BentermWindow {
    /// The bot that looks after `repository`, the first of the records
    /// if several do.
    pub(crate) fn keeper_of(&self, repository: &Path) -> Option<&Bot> {
        let canonical = repository.canonicalize().ok();
        self.bots().iter().find(|bot| {
            bot.repositories.iter().any(|own| {
                own == repository || (canonical.is_some() && own.canonicalize().ok() == canonical)
            })
        })
    }

    /// The local issue `number` of `repository`, as it is now, if
    /// `pickup` takes it up, with how far to go. It reads files.
    fn to_hand(&self, repository: &Path, number: u64) -> Option<(PickupIssue, PickupMode)> {
        let listed = self
            .auto_repositories()
            .iter()
            .find(|listed| listed.path == repository)?;
        let marked = self.issue_marks.local_issues(repository).ok()?;
        let marked = marked.iter().find(|marked| marked.issue.number == number)?;
        let issues = read_local_issues(repository).ok()?;
        let issue = issues.issue(number)?;
        let marks = marked.marks_for(issue).to_vec();
        let at = Some(marked.marked_at_ms);
        let shape = PickupIssue::from_local(repository, &issues, issue, marks, at);
        let tasks = self.board_task_store().tasks().ok()?;
        let of_it = tasks_for_issue(&tasks, IssueSource::Local, number, |path| {
            path == repository
        });
        let taken = pickup(&shape, &of_it, listed.without_approval).ok()?;
        Some((shape, taken.mode))
    }

    /// Hands each marked issue the list takes up to the bot that looks
    /// after its repository, and gives the bots what they have not been
    /// given.
    pub(crate) fn hand_marked_issues(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.handed_issues.read();
        let mut changed = false;
        if !self.bot_work_is_stopped() {
            let ready: Vec<(PathBuf, u64)> = self
                .pickup_list()
                .map(|list| {
                    let ready = list.rows.iter().filter(|row| row.reasons.is_empty());
                    let ready = ready.filter(|row| row.mode.is_some());
                    ready
                        .map(|row| (row.repository.clone(), row.number))
                        .collect()
                })
                .unwrap_or_default();
            for (repository, number) in ready {
                if self.handed_issues.find(&repository, number).is_some() {
                    continue;
                }
                // A stopped bot is handed nothing: the issue is only
                // listed, as one no bot looks after.
                let Some(bot) = self
                    .keeper_of(&repository)
                    .filter(|bot| !bot.stopped)
                    .map(|bot| bot.name.clone())
                else {
                    continue;
                };
                let Some((issue, mode)) = self.to_hand(&repository, number) else {
                    continue;
                };
                match self.handed_issues.store.hand(&bot, &issue, mode) {
                    Ok(_) => changed = true,
                    Err(error) => eprintln!("benterm: could not hand the issue {number}: {error}"),
                }
            }
        }
        if changed {
            self.handed_issues.read();
        }
        self.give_handed_issues(window, cx);
        self.show_pickup_rows(cx);
    }

    /// Gives each bot the issues it has not been given: in its terminal
    /// while it runs and takes marked pastes, or by starting it.
    fn give_handed_issues(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let untold: Vec<HandedIssue> = self
            .handed_issues
            .handed
            .iter()
            .filter(|handed| handed.untold)
            .cloned()
            .collect();
        let mut told = Vec::new();
        let mut to_start: Vec<String> = Vec::new();
        for handed in untold {
            // A bot stopped after it was handed the issue is given it,
            // and started for it, only once it is resumed.
            if self.bot_is_stopped(&handed.bot) {
                continue;
            }
            let Some(pane) = self.bot_agent(&handed.bot) else {
                if !to_start.contains(&handed.bot) {
                    to_start.push(handed.bot.clone());
                }
                continue;
            };
            // Without marked pastes, each line of the issue would be
            // sent on its own.
            let takes_pastes = self
                .terminal_with_id(pane, cx)
                .is_some_and(|view| view.read(cx).takes_marked_pastes());
            if !takes_pastes {
                continue;
            }
            // A bot that is working or asks is given it on a later look.
            match self.reply_to_session(pane, &handed.message(), cx) {
                Ok(()) => told.push((handed.repository.clone(), handed.issue.number)),
                Err(Unsent::Gone | Unsent::Exited) => to_start.push(handed.bot.clone()),
                Err(_) => {}
            }
        }
        if !told.is_empty() {
            if let Err(error) = self.handed_issues.store.told(&told) {
                eprintln!(
                    "benterm: could not record that the bots were given their issues: {error}"
                );
            }
            self.handed_issues.read();
        }
        let pending = self
            .shells
            .as_ref()
            .is_some_and(|shells| shells.login_env.is_pending());
        for bot in to_start {
            if pending || self.handed_issues.failed.contains(&bot) || self.bot_agent(&bot).is_some()
            {
                continue;
            }
            // The bot is given its issues in its first message, and its
            // terminal is not put on view.
            if let Err(message) = self.start_bot(&bot, false, window, cx) {
                self.handed_issues.failed.push(bot);
                self.bots.launch_notice = Some(message);
                self.dismissed = false;
            }
        }
    }

    /// The handed issue a bot's work for the issue `number` of
    /// `repository` is for, if the bot was handed it.
    pub(crate) fn handed_issue_of(
        &self,
        repository: &Path,
        number: Option<u64>,
    ) -> Option<HandedIssue> {
        self.handed_issues.find(repository, number?).cloned()
    }

    /// Whether `handed` still says what it said when it was handed, and
    /// is still marked. It reads files.
    pub(crate) fn handed_issue_holds(&self, handed: &HandedIssue) -> bool {
        let marked = self.issue_marks.local_issues(&handed.repository);
        let issues = read_local_issues(&handed.repository);
        let (Ok(marked), Ok(issues)) = (marked, issues) else {
            return false;
        };
        let number = handed.issue.number;
        let marked = marked.iter().find(|marked| marked.issue.number == number);
        handed.holds(marked, issues.issue(number))
    }
}
