//! `bot.work`: the workers the app starts for bots.
//!
//! A bot asks for a worker in a repository it looks after. Unless
//! `[auto_issues]` lets the repository do without, or the bot's form
//! lifted the waiting, the work waits in the Needs You list for the user
//! to approve it, and nothing is made until they do. An approved work waits for its turn under the limits of
//! `[bot_work]`; then the app makes its task, with a worktree and a
//! branch, and starts Claude Code there with the pane's credential
//! alone and the settings of [`benterm_task::worker_settings`]; or `agy`
//! with those of [`benterm_task::antigravity_worker_settings`] and its
//! gate; or, where the settings file allows it, Codex with the rules of
//! [`benterm_task::codex_worker_rules`]. The
//! worker's report ends the work, and its bot is told: in its terminal
//! while it runs and takes text, or else in its first message when it
//! next starts.
//!
//! Nothing starts a work again by itself: a failure, a report that the
//! worker could not go on, the end of the app and the user's Stop All
//! Work each end it for good. The app looks at the works every few
//! seconds, for a worker over its time, for news a bot has not been
//! told, and for a work whose turn has come.

use std::path::{Path, PathBuf};
use std::time::Duration;

use benterm_config::Agent;
use benterm_ipc::{ApiError, ErrorCode, WorkForBot, WorkTaken};
use benterm_layout::PaneId;
use benterm_report::ReportStatus;
use benterm_task::{
    ANTIGRAVITY_HOOKS_FILE, ANTIGRAVITY_WORKER_RULES, BotConstraint, BotConsults, BotWork,
    BotWorkError, BotWorkLimits, BotWorkState, BotWorks, CODEX_RULES_FILE, CODEX_WORKER_RULES,
    LimitReached, antigravity_worker_command, antigravity_worker_gate, antigravity_worker_hooks,
    check_worker_gate, codex_worker_command, codex_worker_refused_option, codex_worker_rules,
    exclude_from_commits, find_program, limit_reached, overdue, place_worker_file, worker_command,
    worker_first_prompt,
};
use gpui::{AppContext as _, Context, Task, Window, actions};

use crate::BentermWindow;
use crate::tasks::{TaskRequest, TaskStarted, WorkerCommand, WorkerLaunch};

actions!(
    bot,
    [
        /// Stops every worker of the bots and cancels the work that
        /// waits; no work starts until Resume Work.
        StopAllWork,
        /// Lets the bots' work start again after Stop All Work.
        ResumeWork,
    ]
);

/// How often the app looks at the works.
pub const BOT_WORK_INTERVAL: Duration = Duration::from_secs(2);

/// The works as the file held them when last read, and what the app is
/// doing with them.
#[derive(Default)]
pub(crate) struct WorkQueue {
    store: BotWorks,
    /// What the bots asked other bots; see
    /// [`BentermWindow::consult_bot`].
    consults: BotConsults,
    works: Vec<BotWork>,
    stopped: bool,
    /// Why the file could not be read.
    notice: Option<String>,
    /// The work whose start is under way: its pull requests are being
    /// counted, or its worktree made.
    starting: Option<u64>,
    ticker: Option<Task<()>>,
}

impl WorkQueue {
    /// The store of the file, with the works that were starting or
    /// running when the app last closed interrupted.
    pub(crate) fn new(store: BotWorks) -> Self {
        if let Err(error) = store.interrupt() {
            eprintln!("benterm: could not interrupt the work of the bots: {error}");
        }
        let mut queue = Self {
            store,
            ..Self::default()
        };
        queue.read();
        queue
    }

    /// It with the store of the consults file, with the consults that
    /// waited for an answer when the app last closed cancelled.
    pub(crate) fn with_consults(mut self, consults: BotConsults) -> Self {
        if let Err(error) = consults.cancel_all("Benterm が閉じました。") {
            eprintln!("benterm: could not cancel the consults of the bots: {error}");
        }
        self.consults = consults;
        self
    }

    pub(crate) fn store(&self) -> &BotWorks {
        &self.store
    }

    pub(crate) fn consults(&self) -> &BotConsults {
        &self.consults
    }

    pub(crate) fn read(&mut self) {
        match (self.store.works(), self.store.is_stopped()) {
            (Ok(works), Ok(stopped)) => {
                self.works = works;
                self.stopped = stopped;
                self.notice = None;
            }
            (Err(error), _) | (_, Err(error)) => {
                self.notice = Some(format!("作業の記録を読めませんでした（{error}）。"));
            }
        }
    }

    /// The works that wait for the user's approval, oldest first.
    pub(crate) fn approvals(&self) -> impl Iterator<Item = &BotWork> {
        self.works
            .iter()
            .filter(|work| work.state == BotWorkState::Approval)
    }

    /// The approved works held back by a limit, oldest first.
    pub(crate) fn held(&self) -> impl Iterator<Item = &BotWork> {
        self.works
            .iter()
            .filter(|work| work.state == BotWorkState::Queued && work.reason.is_some())
    }

    /// The works cut off by a restart that the user has not seen.
    pub(crate) fn interrupted(&self) -> impl Iterator<Item = &BotWork> {
        self.works
            .iter()
            .filter(|work| work.state == BotWorkState::Interrupted && !work.acknowledged)
    }

    /// Whether a work the bot named `bot` asked for has not ended.
    pub(crate) fn open_for(&self, bot: &str) -> bool {
        self.works
            .iter()
            .any(|work| work.bot == bot && work.state.is_open())
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.stopped
    }

    pub(crate) fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }
}

/// Why an approved work of the stopped bot `bot` does not start.
fn stopped_reason(bot: &str) -> String {
    format!("Bot「{bot}」は止めてあるので始めません。")
}

/// Why a bot's work was not taken, for the bot.
fn refused(error: BotWorkError) -> ApiError {
    let code = match error {
        BotWorkError::Failed(_) | BotWorkError::Stopped => ErrorCode::Failed,
        _ => ErrorCode::InvalidParams,
    };
    ApiError::new(code, error.to_string())
}

/// The branch of the work `work`.
fn branch_of(work: &BotWork) -> String {
    match work.issue {
        Some(issue) => format!("issue-{issue}-bot-work-{}", work.id),
        None => format!("bot-work-{}", work.id),
    }
}

/// What a start found about the pull requests of the repository: the
/// GitHub repository, if it is one, and how many pull requests of its
/// workers are open.
type Counted = Result<(Option<String>, usize), String>;

/// Counts the open pull requests of the workers of `repository`, whose
/// branches are `branches`. It runs `git` and `gh`, so it is not for the
/// main thread.
fn count_pull_requests(
    github: &benterm_github::Github,
    repository: &Path,
    branches: &[String],
) -> Counted {
    let slug = match github.repository_from_dir(repository) {
        Ok(slug) => slug,
        // Without GitHub there is no pull request to count.
        Err(benterm_github::GithubError::NotGithubRepository(_)) => return Ok((None, 0)),
        Err(error) => {
            return Err(format!(
                "GitHub のリポジトリを確かめられませんでした（{error}）。"
            ));
        }
    };
    let open = github
        .open_pull_request_branches(&slug)
        .map_err(|error| format!("マージされていない PR を数えられませんでした（{error}）。"))?;
    let count = open
        .iter()
        .filter(|branch| branches.contains(branch))
        .count();
    Ok((Some(slug.to_string()), count))
}

impl WorkQueue {
    /// Whether the task `id` is the task of a work.
    pub(crate) fn has_task(&self, id: u64) -> bool {
        self.works.iter().any(|work| work.task == Some(id))
    }
}

impl BentermWindow {
    /// Looks at the works every [`BOT_WORK_INTERVAL`] while the window
    /// is open.
    pub(crate) fn watch_bot_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bot_work.ticker = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(BOT_WORK_INTERVAL).await;
                if this
                    .update_in(cx, |this, window, cx| this.check_bot_work(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn bot_work_limits(&self) -> BotWorkLimits {
        let settings = self.settings.bot_work();
        BotWorkLimits {
            max_running: settings.max_running,
            max_per_day: settings.max_per_day,
            max_minutes: settings.max_minutes as u64,
            max_open_pull_requests: settings.max_open_pull_requests,
        }
    }

    /// The role of the workers of `repository`: the one `[auto_issues]`
    /// names for it, if it lists the repository. A role of another agent
    /// than Claude Code is refused with the reason.
    fn worker_role(&self, repository: &Path) -> Result<Option<benterm_config::Role>, String> {
        let Some(listed) = self
            .auto_repositories()
            .iter()
            .find(|listed| listed.path == repository)
        else {
            return Ok(None);
        };
        let role = self
            .settings
            .roles()
            .iter()
            .find(|role| role.name == listed.role)
            .cloned()
            .ok_or_else(|| {
                format!(
                    "{} の作業者のロール「{}」が見つかりません。",
                    repository.display(),
                    listed.role
                )
            })?;
        // No rules hold a worker of these in its worktree.
        if let Some(name) = unfit_for_workers(role.agent) {
            return Err(format!(
                "{} の [auto_issues] のロール「{}」は {name} を使います。{name} は作業者には使えません。\
                 Claude Code、Codex、Antigravity のロールを選んでください。",
                repository.display(),
                role.name,
            ));
        }
        if role.agent == Agent::Codex && !listed.allow_codex_worker {
            return Err(format!(
                "{} の [auto_issues] のロール「{}」は Codex を使いますが、このリポジトリでは Codex の作業者を許していません。\
                 許すときは、設定ファイル（config.toml）の [auto_issues] の repositories で、このリポジトリの行に allow_codex_worker = true を足してください。\
                 Codex の作業者の規則は先頭の一致しか見ないので、main を足した push と、-R を重ねた gh pr create を止められません。\
                 main は GitHub のブランチ保護で守ってください。",
                repository.display(),
                role.name
            ));
        }
        if role.agent == Agent::Codex
            && let Some(option) = codex_worker_refused_option(&role.args)
        {
            return Err(format!(
                "{} の [auto_issues] のロール「{}」は {option} を付けるので、Codex の作業者を絞って起動できません。",
                repository.display(),
                role.name
            ));
        }
        // The hooks of agy may not hold when it is told to take every
        // call without asking.
        if role.agent == Agent::Antigravity && !listed.allow_antigravity_worker {
            return Err(format!(
                "{} の [auto_issues] のロール「{}」は Antigravity を使いますが、このリポジトリでは Antigravity の作業者を許していません。\
                 許すときは、設定ファイル（config.toml）の [auto_issues] の repositories で、このリポジトリの行に allow_antigravity_worker = true を足してください。\
                 Antigravity の作業者を守る hook は、失敗すると何も止めず、名前を知らない tool も通します。",
                repository.display(),
                role.name
            ));
        }
        if role.agent == Agent::Antigravity
            && role
                .args
                .iter()
                .any(|arg| arg == "--dangerously-skip-permissions")
        {
            return Err(format!(
                "{} の [auto_issues] のロール「{}」は --dangerously-skip-permissions を付けるので、作業者を絞って起動できません。",
                repository.display(),
                role.name
            ));
        }
        Ok(Some(role))
    }

    /// `bot.work`: keeps the work the bot whose agent runs in the pane of
    /// the request asks for, in a repository it looks after. Any other
    /// pane, and any other repository, is refused.
    pub(crate) fn work_for_bot(
        &mut self,
        request: WorkForBot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<WorkTaken, ApiError> {
        let pane = request.pane.get();
        let bot = self
            .bots()
            .iter()
            .find(|bot| self.bot_agent(&bot.name).is_some_and(|at| at.get() == pane))
            .cloned()
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::Forbidden,
                    format!("pane {pane} is not the pane of a bot; only a bot asks for work"),
                )
            })?;
        if bot.stopped {
            return Err(ApiError::new(
                ErrorCode::Forbidden,
                format!(
                    "the user has stopped the bot {}; it asks for no work until they resume it",
                    bot.name
                ),
            ));
        }
        let asked = PathBuf::from(&request.repository);
        let repository = asked.canonicalize().ok().filter(|path| path.is_absolute());
        let looked_after = repository.as_ref().filter(|repository| {
            bot.repositories.iter().any(|own| {
                own == *repository || own.canonicalize().ok().as_ref() == Some(*repository)
            })
        });
        let Some(repository) = looked_after.cloned() else {
            return Err(ApiError::new(
                ErrorCode::Forbidden,
                format!(
                    "the bot {} does not look after {}; it asks for work only in its own \
                     repositories",
                    bot.name, request.repository
                ),
            ));
        };
        self.worker_role(&repository)
            .map_err(|reason| ApiError::new(ErrorCode::InvalidParams, reason))?;
        let without_approval = self
            .auto_repositories()
            .iter()
            .any(|listed| listed.path == repository && listed.without_approval);
        // A marked issue handed to a bot waits as its mode says, whatever
        // the bot lifted. Any other work does without approval where the
        // repository does, or where the bot's form lifted the waiting.
        let approval = match self.handed_issue_of(&repository, request.issue) {
            Some(handed) => handed
                .work_needs_approval(without_approval)
                .map_err(|error| ApiError::new(ErrorCode::Forbidden, error.to_string()))?,
            None => !(without_approval || self.bot_lifts(&bot, BotConstraint::WorkerApproval)),
        };
        let work = self
            .bot_work
            .store
            .ask(
                &bot.name,
                &repository,
                &request.request,
                request.issue,
                approval,
            )
            .map_err(refused)?;
        self.bot_work.read();
        self.advance_bot_work(window, cx);
        cx.notify();
        Ok(WorkTaken {
            id: work.id,
            state: match work.state {
                BotWorkState::Approval => "approval",
                _ => "queued",
            }
            .to_owned(),
        })
    }

    /// The works, as the file held them when last read.
    pub fn bot_works(&self) -> &[BotWork] {
        &self.bot_work.works
    }

    /// Whether the user has stopped all work.
    pub fn bot_work_is_stopped(&self) -> bool {
        self.bot_work.stopped
    }

    /// The pane of the worker of the work `id`, while it runs.
    pub fn bot_work_agent(&self, id: u64) -> Option<PaneId> {
        let work = self.bot_work.works.iter().find(|work| work.id == id)?;
        if !work.state.is_active() {
            return None;
        }
        self.worker_pane(work.worker?)
    }

    /// The user approves the work `id`, which then starts when its turn
    /// comes.
    pub fn approve_bot_work(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let approved = self.bot_work.store.approve(id);
        self.bot_work.read();
        approved.map_err(|error| format!("承認できませんでした（{error}）。"))?;
        self.advance_bot_work(window, cx);
        cx.notify();
        Ok(())
    }

    /// The user declines the work `id`, and its bot is told.
    pub fn decline_bot_work(&mut self, id: u64, cx: &mut Context<Self>) -> Result<(), String> {
        let declined = self.bot_work.store.decline(id);
        self.bot_work.read();
        declined.map_err(|error| format!("断れませんでした（{error}）。"))?;
        self.tell_bots(cx);
        cx.notify();
        Ok(())
    }

    /// The user has seen that the work `id` was interrupted.
    pub fn dismiss_bot_work(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Err(error) = self.bot_work.store.acknowledge(id) {
            eprintln!("benterm: could not record that the work {id} was seen: {error}");
        }
        self.bot_work.read();
        cx.notify();
    }

    /// Stop All Work: every worker of the bots ends, every work that has
    /// not ended is cancelled and its bot told, and no work is taken
    /// until [`resume_bot_work`](Self::resume_bot_work).
    pub fn stop_bot_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stopped = match self.bot_work.store.stop_all() {
            Ok(stopped) => stopped,
            Err(error) => {
                self.bot_work.notice = Some(format!("作業を止められませんでした（{error}）。"));
                cx.notify();
                return;
            }
        };
        self.bot_work.read();
        if let Err(error) = self
            .bot_work
            .consults
            .cancel_all("利用者が全部の作業を止めました。")
        {
            eprintln!("benterm: could not cancel the consults of the bots: {error}");
        }
        for name in self
            .bots()
            .iter()
            .map(|bot| bot.name.clone())
            .collect::<Vec<_>>()
        {
            self.cancel_look_around(&name, window, cx);
            self.cancel_scheduled_run(&name, window, cx);
        }
        for work in stopped {
            if let Some(pane) = work.worker.and_then(|worker| self.worker_pane(worker)) {
                self.end_agent(pane, window, cx);
            }
        }
        self.tell_bots(cx);
        cx.notify();
    }

    /// Resume Work: the bots' work is taken and started again.
    pub fn resume_bot_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.bot_work.store.resume() {
            self.bot_work.notice = Some(format!("作業を再開できませんでした（{error}）。"));
        }
        self.bot_work.read();
        self.advance_bot_work(window, cx);
        cx.notify();
    }

    /// Stops the bot named `name`: its worker ends and its work is kept
    /// as interrupted, what was asked of it is cancelled, and its look
    /// around and run on its schedule end. Its terminal stays. Until
    /// [`resume_bot`](Self::resume_bot) it takes nothing new, and its
    /// work that waits does not start. Only the window does this.
    pub fn stop_bot(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let stopped = self.bots.store().set_stopped(name, true);
        self.bots.read();
        if let Err(error) = stopped {
            self.bots.launch_notice = Some(format!(
                "Bot「{name}」を止められませんでした（{}）。",
                crate::bots::error_text(&error)
            ));
            self.dismissed = false;
            cx.notify();
            return;
        }
        let interrupted = match self.bot_work.store.interrupt_bot(name) {
            Ok(interrupted) => interrupted,
            Err(error) => {
                eprintln!("benterm: could not interrupt the work of the bot {name}: {error}");
                Vec::new()
            }
        };
        self.bot_work.read();
        if let Err(error) = self
            .bot_work
            .consults
            .cancel_to(name, &format!("利用者が Bot「{name}」を止めました。"))
        {
            eprintln!("benterm: could not cancel the consults to the bot {name}: {error}");
        }
        self.cancel_look_around(name, window, cx);
        self.cancel_scheduled_run(name, window, cx);
        for work in interrupted {
            if let Some(pane) = work.worker.and_then(|worker| self.worker_pane(worker)) {
                self.end_agent(pane, window, cx);
            }
        }
        self.tell_bots(cx);
        self.bot_stopped_changed(name, cx);
        cx.notify();
    }

    /// Resumes the bot named `name`: it takes work again, and its work
    /// that waits starts when its turn comes, unless all work is
    /// stopped. Nothing it was doing starts again by itself.
    pub fn resume_bot(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.bots.store().set_stopped(name, false) {
            self.bots.launch_notice = Some(format!(
                "Bot「{name}」を動かし直せませんでした（{}）。",
                crate::bots::error_text(&error)
            ));
            self.dismissed = false;
        }
        self.bots.read();
        self.advance_bot_work(window, cx);
        self.bot_stopped_changed(name, cx);
        cx.notify();
    }

    /// Whether the bot named `name` has been stopped.
    pub(crate) fn bot_is_stopped(&self, name: &str) -> bool {
        self.bots()
            .iter()
            .any(|bot| bot.name == name && bot.stopped)
    }

    /// What the app does every few seconds: hands the marked issues to
    /// the bots, stops a worker over its time, tells the bots what they
    /// have not been told, and starts a work whose turn has come.
    pub fn check_bot_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hand_marked_issues(window, cx);
        self.deliver_consults(cx);
        self.bot_work.read();
        let limits = self.bot_work_limits();
        for id in overdue(&self.bot_work.works, &limits, now_ms()) {
            let reason = LimitReached::Minutes(limits.max_minutes).to_string();
            let worker = self
                .bot_work
                .works
                .iter()
                .find(|work| work.id == id)
                .and_then(|work| work.worker);
            // Failed first, so its end is not taken for one without a
            // report.
            if let Err(error) = self.bot_work.store.fail(id, &reason) {
                eprintln!("benterm: could not stop the work {id}: {error}");
                continue;
            }
            if let Some(pane) = worker.and_then(|worker| self.worker_pane(worker)) {
                self.end_agent(pane, window, cx);
            }
        }
        self.bot_work.read();
        self.tell_bots(cx);
        self.advance_bot_work(window, cx);
        self.check_look_around(window, cx);
        self.check_schedule(window, cx);
        cx.notify();
    }

    /// The worker `worker` has reported: its work ends, its bot is told,
    /// and its place is free for the next.
    pub(crate) fn bot_work_reported(
        &mut self,
        worker: u64,
        status: Option<ReportStatus>,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        match self.bot_work.store.reported(worker, status, text) {
            Ok(Some(_)) => {
                self.bot_work.read();
                self.tell_bots(cx);
            }
            Ok(None) => {}
            Err(error) => {
                eprintln!("benterm: could not keep the report of the worker {worker}: {error}");
            }
        }
    }

    /// Tells each bot that runs and takes text what it has not been told.
    /// A bot that does not run is told in its first message.
    fn tell_bots(&mut self, cx: &mut Context<Self>) {
        let untold: Vec<(u64, String, String)> = self
            .bot_work
            .works
            .iter()
            .filter_map(|work| Some((work.id, work.bot.clone(), work.untold.clone()?)))
            .collect();
        let mut told = Vec::new();
        for (id, bot, news) in untold {
            let Some(pane) = self.bot_agent(&bot) else {
                continue;
            };
            // A bot that is working or asks in its terminal is told on a
            // later look; one that is gone, when it next starts.
            if self.reply_to_session(pane, &news, cx).is_ok() {
                told.push(id);
            }
        }
        if !told.is_empty() {
            if let Err(error) = self.bot_work.store.told(&told) {
                eprintln!("benterm: could not record that the bots were told: {error}");
            }
            self.bot_work.read();
        }
        self.tell_consult_askers(cx);
    }

    /// Starts the oldest work whose turn has come, if no start is under
    /// way and the user has not stopped all work. A work held back by a
    /// limit keeps why, which the Needs You list shows.
    fn advance_bot_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bot_work.stopped || self.bot_work.starting.is_some() {
            return;
        }
        let limits = self.bot_work_limits();
        let now = now_ms();
        let queued: Vec<BotWork> = self
            .bot_work
            .works
            .iter()
            .filter(|work| work.state == BotWorkState::Queued)
            .cloned()
            .collect();
        for work in queued {
            if self.bot_is_stopped(&work.bot) {
                self.hold_bot_work(&work, &stopped_reason(&work.bot));
                continue;
            }
            if let Some(reached) =
                limit_reached(&self.bot_work.works, &work.repository, 0, &limits, now)
            {
                self.hold_bot_work(&work, &reached.to_string());
                continue;
            }
            let branches: Vec<String> = self
                .bot_work
                .works
                .iter()
                .filter(|other| other.repository == work.repository)
                .filter_map(|other| other.branch.clone())
                .collect();
            let github = self.github(self.shells.as_ref());
            let repository = work.repository.clone();
            let counted =
                cx.background_spawn(
                    async move { count_pull_requests(&github, &repository, &branches) },
                );
            self.bot_work.starting = Some(work.id);
            let id = work.id;
            cx.spawn_in(window, async move |this, cx| {
                let counted = counted.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.counted_bot_work(id, counted, window, cx)
                });
            })
            .detach();
            return;
        }
        self.bot_work.read();
    }

    fn hold_bot_work(&mut self, work: &BotWork, reason: &str) {
        if work.reason.as_deref() == Some(reason) {
            return;
        }
        if let Err(error) = self.bot_work.store.hold(work.id, reason) {
            eprintln!("benterm: could not hold the work {}: {error}", work.id);
        }
    }

    /// The pull requests of the work `id` have been counted: it starts,
    /// unless a limit holds it back now.
    fn counted_bot_work(
        &mut self,
        id: u64,
        counted: Counted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.bot_work.read();
        let Some(work) = self
            .bot_work
            .works
            .iter()
            .find(|work| work.id == id && work.state == BotWorkState::Queued)
            .cloned()
        else {
            self.bot_work.starting = None;
            return;
        };
        // Its bot was stopped while its pull requests were counted.
        if self.bot_is_stopped(&work.bot) {
            self.hold_bot_work(&work, &stopped_reason(&work.bot));
            self.bot_work.starting = None;
            self.bot_work.read();
            cx.notify();
            return;
        }
        let held = match &counted {
            Err(reason) => Some(reason.clone()),
            Ok((_, open)) => limit_reached(
                &self.bot_work.works,
                &work.repository,
                *open,
                &self.bot_work_limits(),
                now_ms(),
            )
            .map(|reached| reached.to_string()),
        };
        // A worker for a marked issue starts only for the issue the bot
        // was handed, and the user approved a plan for.
        if let Some(handed) = self.handed_issue_of(&work.repository, work.issue)
            && !self.handed_issue_holds(&handed)
        {
            let reason = format!(
                "Issue #{} は、Bot に渡したあとで変わったか、ラベルが外れたので始めません。",
                handed.issue.number
            );
            if let Err(error) = self.bot_work.store.fail(id, &reason) {
                eprintln!("benterm: could not record that the work {id} failed: {error}");
            }
            self.bot_work.starting = None;
            self.bot_work.read();
            self.tell_bots(cx);
            self.advance_bot_work(window, cx);
            cx.notify();
            return;
        }
        if let Some(reason) = held {
            self.hold_bot_work(&work, &reason);
            self.bot_work.starting = None;
            self.bot_work.read();
            cx.notify();
            return;
        }
        let slug = counted.ok().and_then(|(slug, _)| slug);
        match self.bot_work.store.start(id) {
            Ok(work) => self.start_bot_worker(work, slug, window, cx),
            Err(error) => {
                eprintln!("benterm: could not start the work {id}: {error}");
                self.bot_work.starting = None;
            }
        }
        self.bot_work.read();
        cx.notify();
    }

    /// Makes the task of `work`, with its worktree and branch, and starts
    /// its worker there.
    fn start_bot_worker(
        &mut self,
        work: BotWork,
        slug: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = work.id;
        let fail = |this: &mut Self, reason: String, cx: &mut Context<Self>| {
            if let Err(error) = this.bot_work.store.fail(id, &reason) {
                eprintln!("benterm: could not record that the work {id} failed: {error}");
            }
            this.bot_work.starting = None;
            this.bot_work.read();
            this.tell_bots(cx);
            cx.notify();
        };
        let Some(shells) = self.shells.clone() else {
            return fail(
                self,
                "このウィンドウでは作業者を起動できません。".into(),
                cx,
            );
        };
        let role = match self.worker_role(&work.repository) {
            Ok(role) => role,
            Err(reason) => return fail(self, reason, cx),
        };
        let branch = branch_of(&work);
        // Only the user's settings file names the checks.
        let checks: Vec<String> = self
            .auto_repositories()
            .iter()
            .find(|listed| listed.path == work.repository)
            .map(|listed| listed.checks.clone())
            .unwrap_or_default();
        let mut options = Vec::new();
        if let Some(role) = &role {
            if let Some(model) = &role.model {
                options.extend(["--model".to_owned(), model.clone()]);
            }
            options.extend(role.args_with(&[]));
        }
        let agent = role.as_ref().map_or(Agent::Claude, |role| role.agent);
        let role_prompt = role.as_ref().map_or("", |role| role.prompt.as_str());
        let role_prompt = match agent {
            Agent::Antigravity => format!("{ANTIGRAVITY_WORKER_RULES}\n\n{role_prompt}"),
            Agent::Codex => format!("{CODEX_WORKER_RULES}\n\n{role_prompt}"),
            Agent::Claude | Agent::OpenCode | Agent::Pi => role_prompt.to_owned(),
        };
        // The issue of GitHub the local issue of the work is linked to,
        // which the pull request closes.
        let closes = work
            .issue
            .and_then(|number| {
                benterm_task::read_local_issues(&work.repository)
                    .ok()?
                    .issue(number)?
                    .github
                    .clone()
            })
            .map(|link| benterm_task::closes_line(&link, slug.as_deref()));
        let prompt = worker_first_prompt(
            &role_prompt,
            &work.request,
            work.issue,
            &branch,
            slug.as_deref(),
            &checks,
            closes.as_deref(),
        );
        let command: WorkerCommand = match agent {
            // Refused by `worker_role` before a work is kept.
            Agent::OpenCode | Agent::Pi => {
                let name = unfit_for_workers(agent).unwrap_or_default();
                return fail(self, format!("{name} は作業者には使えません。"), cx);
            }
            Agent::Antigravity => {
                let Some(gates) = self.bot_work.store.path().map(gates_beside) else {
                    return fail(
                        self,
                        "作業者の許可リストを置く場所がないので、Antigravity の作業者を起動できません。"
                            .into(),
                        cx,
                    );
                };
                // The hook runs it by its whole path, as `agy` runs hooks
                // with a shell of its own.
                let path = crate::roles::programs_path(&shells);
                let Some(benterm) = find_program("benterm", path.as_deref()) else {
                    return fail(
                        self,
                        "benterm が PATH にないので、Antigravity の作業者の hook から worker-gate を呼べません。\
                         benterm setup install で benterm を PATH に置いてから、もう一度頼んでください。"
                            .into(),
                        cx,
                    );
                };
                Box::new(move |worktree: &Path| {
                    antigravity_worker(
                        &benterm, &gates, id, worktree, options, slug, &checks, &prompt,
                    )
                })
            }
            Agent::Codex => Box::new(move |worktree: &Path| {
                let rules = codex_worker_rules(slug.as_deref());
                place_worker_file(worktree, CODEX_RULES_FILE, &rules)?;
                exclude_from_commits(worktree, CODEX_RULES_FILE).map_err(|error| {
                    format!("{CODEX_RULES_FILE} を commit から外せませんでした（{error}）。")
                })?;
                Ok(codex_worker_command(options, &prompt))
            }),
            Agent::Claude => {
                let command = worker_command(options, slug.as_deref(), &checks, &prompt);
                Box::new(move |_: &Path| Ok(command))
            }
        };
        let request = TaskRequest {
            directory: work.repository.clone(),
            name: format!("Bot work {id}"),
            branch: Some(branch.clone()),
            role: None,
            issue: self
                .handed_issue_of(&work.repository, work.issue)
                .map(|handed| handed.issue),
            agent: None,
            work: String::new(),
            layout: None,
            select: false,
            worker: Some(WorkerLaunch {
                name: format!("work-{id}"),
                command,
                env: role.map(|role| role.env).unwrap_or_default(),
            }),
            numbered: false,
            batch: None,
        };
        let done = Box::new(
            move |this: &mut Self,
                  started: Result<TaskStarted, benterm_task::TaskError>,
                  window: &mut Window,
                  cx: &mut Context<Self>| {
                this.bot_worker_started(id, &branch, started, window, cx)
            },
        );
        self.create_task(request, &shells, window, cx, done);
    }

    fn bot_worker_started(
        &mut self,
        id: u64,
        branch: &str,
        started: Result<TaskStarted, benterm_task::TaskError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.bot_work.starting = None;
        let outcome = started
            .map_err(|error| error.to_string())
            .and_then(|started| {
                let agent = started
                    .agent
                    .clone()
                    .ok_or_else(|| "the worker did not start".to_owned())?;
                let request = self
                    .bot_work
                    .works
                    .iter()
                    .find(|work| work.id == id)
                    .map(|work| work.request.clone())
                    .unwrap_or_default();
                let worker = self.record_worker(&agent, &request)?;
                if let Some(view) = self.terminal_with_id(started.pane, cx) {
                    view.update(cx, |view, _| view.worker = true);
                }
                Ok((started, worker))
            });
        match outcome {
            Ok((started, worker)) => {
                if let Err(error) = self
                    .bot_work
                    .store
                    .running(id, started.task.id, branch, worker)
                {
                    // Stopped while it was being made.
                    eprintln!("benterm: the work {id} does not run: {error}");
                    self.end_agent(started.pane, window, cx);
                }
            }
            Err(reason) => {
                let reason = format!("作業者を起動できませんでした（{reason}）。");
                if let Err(error) = self.bot_work.store.fail(id, &reason) {
                    eprintln!("benterm: could not record that the work {id} failed: {error}");
                }
            }
        }
        self.bot_work.read();
        self.tell_bots(cx);
        self.advance_bot_work(window, cx);
        cx.notify();
    }
}

/// The folder of the gates of the workers of Antigravity, beside the
/// work file at `works`: out of every worktree, so that no worker can
/// change its own.
fn gates_beside(works: &Path) -> PathBuf {
    works.with_file_name("worker_gates")
}

/// The command of the worker of Antigravity of the work `id` in
/// `worktree`, once the rules of its gate are in `gates`, the
/// `worker-gate` of `benterm` has decided with them as they say, and its
/// hook, which runs it with them, is in the worktree and out of its
/// commits.
#[allow(clippy::too_many_arguments)]
fn antigravity_worker(
    benterm: &Path,
    gates: &Path,
    id: u64,
    worktree: &Path,
    options: Vec<String>,
    slug: Option<String>,
    checks: &[String],
    prompt: &str,
) -> Result<Vec<String>, String> {
    let rules = gates.join(format!("work-{id}.json"));
    let gate = antigravity_worker_gate(worktree, slug.as_deref(), checks);
    let written = std::fs::create_dir_all(gates).and_then(|()| {
        std::fs::write(
            &rules,
            serde_json::to_string(&gate).expect("the gate serializes"),
        )
    });
    written.map_err(|error| format!("作業者の許可リストを書けませんでした（{error}）。"))?;
    let gate = [
        benterm.to_string_lossy().into_owned(),
        "worker-gate".to_owned(),
        rules.to_string_lossy().into_owned(),
    ];
    // `agy` lets every call through when the hook fails.
    check_worker_gate(&gate)?;
    let hooks = antigravity_worker_hooks(&gate);
    place_worker_file(worktree, ANTIGRAVITY_HOOKS_FILE, &hooks)?;
    exclude_from_commits(worktree, ANTIGRAVITY_HOOKS_FILE).map_err(|error| {
        format!("{ANTIGRAVITY_HOOKS_FILE} を commit から外せませんでした（{error}）。")
    })?;
    Ok(antigravity_worker_command(
        options,
        worktree,
        slug.as_deref(),
        checks,
        prompt,
    ))
}

/// Milliseconds since 1970, as the work file has its times.
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// The name of `agent` when a bot's worker may not be it: no rules hold
/// such a worker in its worktree.
fn unfit_for_workers(agent: Agent) -> Option<&'static str> {
    match agent {
        Agent::OpenCode => Some("OpenCode"),
        Agent::Pi => Some("Pi"),
        Agent::Claude | Agent::Codex | Agent::Antigravity => None,
    }
}
