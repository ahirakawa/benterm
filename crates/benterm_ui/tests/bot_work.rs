//! `bot.work`: a bot asks the app for a worker in a repository it looks
//! after. The work waits in the Needs You list for the user's approval,
//! unless `[auto_issues]` lets the repository do without one; nothing is
//! made before. Then it waits for its turn under the limits, the app
//! makes a worktree and a branch and starts Claude Code there with the
//! pane's credential alone, and tells the bot how it ended. A work is
//! never started again by itself: not after a failure, nor after the
//! app closed, nor after the user stopped all work.
//!
//! The window is a real one, `claude` is a made-up one that writes down
//! its arguments, its environment and what it is given to read, and
//! `gh` is a made-up one that writes down how it was called.

#[path = "common/bot_rows.rs"]
mod bot_rows;

#[path = "common/old_look.rs"]
mod old_look;
use old_look::old_look_file;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use benterm_agent::HookEvent;
use benterm_ipc::{
    AgentTarget, AskUser, AskedQuestion, Client, ClientError, ErrorCode, KillAgent, Method,
    PaneId as ApiPaneId, ReportStatus, ReportToParent, WorkForBot,
};
use benterm_task::{
    BotConstraint, BotStore, BotValues, BotWork, BotWorkState, BotWorks, MarkStore, TaskStore,
    bot_work_path_beside, bots_path_beside, local_issues_path, marks_path_beside,
    read_local_issues,
};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, NeedsYou, StartedTerminal, StopAllWork, bind_keys, ipc};
use gpui::{Modifiers, TestAppContext, VisualTestContext, WindowHandle};

#[path = "common/fake_claude.rs"]
mod fake_claude;
use fake_claude::{fake_claude, given, let_go};

const TIMEOUT: Duration = Duration::from_secs(20);

fn executable(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
}

struct App {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    root: PathBuf,
    socket: PathBuf,
}

impl Place {
    /// A repository `app` with one commit, looked after by the bot
    /// `keeper`, and the settings `settings`.
    fn new(settings: &str) -> Self {
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        for folder in ["config/roles", "fake", "args", "trees"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        fake_claude(&root.join("fake/claude"), &root.join("args"), "");
        // A made-up agy that does the same, without giving its process
        // to another program.
        executable(
            &root.join("fake/agy"),
            &format!(
                "#!/bin/sh\nf={}/$BENTERM_PANE_ID\nenv > $f.env\n\
                 printf '%s\\0' \"$@\" > $f.part && mv $f.part $f\ncat > $f.in\n",
                root.join("args").display()
            ),
        );
        // A made-up benterm whose worker-gate decides as the gate of its
        // rules does on the calls the app tries it with.
        executable(
            &root.join("fake/benterm"),
            "#!/bin/sh\n\
             if [ \"$1\" = bot-gate ]; then grep -q \"\\\"file_path\\\":\\\"$2/MEMORY.md\\\"\" || \
             echo '{\"hookSpecificOutput\":{\"permissionDecision\":\"deny\"}}'; exit 0; fi\n\
             [ \"$1\" = worker-gate ] && [ -r \"$2\" ] || exit 1\n\
             if grep -q 'gh pr merge'; then echo '{\"decision\":\"deny\",\"reason\":\"x\"}'; \
             else echo '{\"decision\":\"allow\",\"overwrite\":{\"BypassSandbox\":false}}'; fi\n",
        );
        // A made-up codex that does the same, and says it takes
        // --no-daemon when asked for its help.
        executable(
            &root.join("fake/codex"),
            &format!(
                "#!/bin/sh\nif [ \"$1\" = --help ]; then echo '      --no-daemon'; exit 0; fi\n\
                 f={}/$BENTERM_PANE_ID\nenv > $f.env\n\
                 printf '%s\\0' \"$@\" > $f.part && mv $f.part $f\ncat > $f.in\n",
                root.join("args").display()
            ),
        );
        // A made-up gh that writes down each call, and lists the open
        // pull requests of open-prs.json.
        executable(
            &root.join("fake/gh"),
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {log}\n\
                 if [ \"$1 $2\" = 'pr list' ]; then cat {prs} 2>/dev/null || printf '[]'; fi\n",
                log = root.join("gh.log").display(),
                prs = root.join("open-prs.json").display(),
            ),
        );
        std::fs::write(
            root.join("config/roles/implementer.toml"),
            "name = \"implementer\"\nagent = \"claude\"\nprompt = \"p\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("config/roles/codex-worker.toml"),
            "name = \"codex-worker\"\nagent = \"codex\"\nprompt = \"p\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("config/roles/agy-worker.toml"),
            "name = \"agy-worker\"\nagent = \"antigravity\"\nmodel = \"m\"\nprompt = \"p\"\n",
        )
        .unwrap();
        let repo = root.join("app");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("README.md"), "hello\n").unwrap();
        git(&repo, &["add", "README.md"]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        git(
            &repo,
            &["remote", "add", "origin", "https://github.com/o/app.git"],
        );
        let place = Self {
            _dir: dir,
            root,
            repo,
        };
        place.settings(settings);
        BotStore::open(Some(&bots_path_beside(&place.session())))
            .create(BotValues {
                name: "keeper".into(),
                repositories: vec![place.repo.clone()],
                ..BotValues::default()
            })
            .unwrap();
        place
    }

    /// Writes the settings file: the worktrees in `trees/`, then
    /// `settings`, where `REPO` is the path of the repository.
    fn settings(&self, settings: &str) {
        std::fs::write(
            self.root.join("config/config.toml"),
            format!(
                "[worktrees]\ndirectory = {:?}\n{}",
                self.root.join("trees").to_str().unwrap(),
                settings.replace("REPO", self.repo.to_str().unwrap())
            ),
        )
        .unwrap();
    }

    fn session(&self) -> PathBuf {
        self.root.join("state/session.json")
    }

    /// Lifts `lifted` of the bot `keeper`, as its form does, before the
    /// window opens.
    fn lift(&self, lifted: &[BotConstraint]) {
        let store = BotStore::open(Some(&bots_path_beside(&self.session())));
        let keeper = store.bots().unwrap().remove(0);
        store
            .change(
                "keeper",
                BotValues {
                    name: keeper.name,
                    repositories: keeper.repositories,
                    lifted: lifted.to_vec(),
                    ..BotValues::default()
                },
            )
            .unwrap();
    }

    fn works(&self) -> Vec<BotWork> {
        BotWorks::open(Some(&bot_work_path_beside(&self.session())))
            .works()
            .unwrap()
    }

    fn branches(&self) -> Vec<String> {
        git(&self.repo, &["branch", "--format=%(refname:short)"])
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn worktrees(&self) -> usize {
        git(&self.repo, &["worktree", "list", "--porcelain"])
            .lines()
            .filter(|line| line.starts_with("worktree "))
            .count()
            - 1
    }

    fn gh_calls(&self) -> String {
        std::fs::read_to_string(self.root.join("gh.log")).unwrap_or_default()
    }

    fn open(&self, cx: &mut TestAppContext, socket: &str) -> App {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let mut pty = PtyConfig::command("/bin/sh", ["-i"]);
        pty.cwd = Some(self.root.clone());
        pty.env = vec![(
            "PATH".into(),
            format!("{}:/usr/bin:/bin", self.root.join("fake").display()).into(),
        )];
        let socket = self.root.join(socket);
        let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
        let feed = ConfigFeed::watch(&self.root.join("config/config.toml"));
        let window = cx
            .update(|cx| {
                ipc::open_session_window(
                    pty,
                    start,
                    Some(socket.clone()),
                    Some(self.session()),
                    feed,
                    cx,
                )
            })
            .unwrap();
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.update(|window, _| window.activate_window());
        vcx.run_until_parked();
        App {
            window,
            cx: vcx,
            root: self.root.clone(),
            socket,
        }
    }
}

impl App {
    fn pass_time(&mut self) {
        self.cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
        self.cx.executor().advance_clock(Duration::from_millis(500));
        self.cx.run_until_parked();
    }

    fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.pass_time();
        }
    }

    fn root<T>(&mut self, read: impl FnOnce(&BentermWindow, &gpui::App) -> T) -> T {
        self.window.read_with(&self.cx, read).unwrap()
    }

    fn update<T>(
        &mut self,
        change: impl FnOnce(
            &mut BentermWindow,
            &mut gpui::Window,
            &mut gpui::Context<BentermWindow>,
        ) -> T,
    ) -> T {
        self.window.update(&mut self.cx, change).unwrap()
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        let _ = self
            .window
            .update(&mut self.cx, |_, window, _| window.refresh());
        self.cx.run_until_parked();
    }

    fn click(&mut self, selector: &'static str) {
        self.draw();
        // The rows of the bots are not drawn with the shelf; what their
        // buttons do is run as the menu of a card and the palette run it.
        if bot_rows::press_bot_row(selector, self.window, &mut self.cx) {
            self.pass_time();
            return;
        }
        let bounds = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        self.cx.simulate_click(bounds.center(), Modifiers::none());
        self.pass_time();
    }

    fn call<M>(&mut self, request: M) -> Result<M::Output, ClientError>
    where
        M: Method + Send + 'static,
        M::Output: Send + 'static,
    {
        let (sender, answer) = mpsc::channel();
        let socket = self.socket.clone();
        std::thread::spawn(move || {
            let result = Client::connect(socket)
                .map_err(ClientError::Io)
                .and_then(|mut client| client.call(&request));
            let _ = sender.send(result);
        });
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if let Ok(result) = answer.try_recv() {
                return result;
            }
            assert!(Instant::now() < deadline, "no answer before the timeout");
            self.pass_time();
        }
    }

    /// Starts the bot `keeper`, and has it wait for input.
    fn start_bot(&mut self) -> u64 {
        self.start_named("keeper")
    }

    /// Starts the bot `name`, and has it wait for input.
    fn start_named(&mut self, name: &'static str) -> u64 {
        self.update(|root, window, cx| root.open_bot(name, window, cx));
        let mut pane = None;
        self.wait_until("the bot's agent", |app| {
            pane = app.root(|root, _| root.bot_agent(name).map(|pane| pane.get()));
            pane.is_some()
        });
        let pane = pane.unwrap();
        let args = self.root.join("args").join(pane.to_string());
        self.wait_until("the bot's arguments", |_| args.exists());
        // The bot's first turn ends while its claude is still the one
        // that started, as with a real one.
        self.update(|root, _, cx| {
            // The bot's terminal, behind the window.
            let bot = root.bot_agent(name).unwrap();
            let view = root.terminal_with_id(bot, cx).unwrap();
            view.update(cx, |view, cx| {
                view.report_hook(&HookEvent::new("claude", "Stop").with_session("s1"), cx);
            });
        });
        self.pass_time();
        self.go_on(pane);
        pane
    }

    /// Lets the made-up claude of `pane` go on to read what it is given,
    /// and gives the window the time to read the program in front again.
    fn go_on(&mut self, pane: u64) {
        let args = self.root.join("args");
        let_go(&args, pane);
        let given = given(&args, pane);
        self.wait_until("the made-up claude to read", |_| given.exists());
        std::thread::sleep(Duration::from_millis(50));
        self.pass_time();
        self.pass_time();
    }

    fn work(&mut self, pane: u64, repository: &Path, request: &str) -> Result<u64, ClientError> {
        self.call(WorkForBot {
            pane: ApiPaneId::new(pane),
            repository: repository.to_str().unwrap().to_owned(),
            request: request.to_owned(),
            issue: Some(3),
        })
        .map(|taken| taken.id)
    }

    fn needs_you(&mut self) -> Vec<NeedsYou> {
        self.update(|root, _, cx| root.needs_you(cx))
    }

    /// The pane of the worker of the work `id`, once it runs.
    fn worker(&mut self, id: u64) -> u64 {
        let mut pane = None;
        self.wait_until("the worker", |app| {
            pane = app.root(|root, _| root.bot_work_agent(id).map(|pane| pane.get()));
            pane.is_some()
        });
        let pane = pane.unwrap();
        let args = self.root.join("args").join(pane.to_string());
        self.wait_until("the worker's arguments", |_| args.exists());
        self.go_on(pane);
        pane
    }

    fn args(&self, pane: u64) -> Vec<String> {
        std::fs::read_to_string(self.root.join("args").join(pane.to_string()))
            .unwrap()
            .split('\0')
            .filter(|arg| !arg.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn env(&self, pane: u64) -> String {
        std::fs::read_to_string(self.root.join("args").join(format!("{pane}.env"))).unwrap()
    }

    fn given(&self, pane: u64) -> String {
        std::fs::read_to_string(self.root.join("args").join(format!("{pane}.in")))
            .unwrap_or_default()
    }

    fn report(&mut self, pane: u64, status: ReportStatus, text: &str) {
        self.call(ReportToParent {
            from: ApiPaneId::new(pane),
            text: text.to_owned(),
            status: Some(status),
        })
        .unwrap();
        self.pass_time();
    }

    /// Runs what the app does every few seconds: the time limit, the
    /// news for the bots and the works that wait for their turn.
    fn check(&mut self) {
        self.update(|root, window, cx| root.check_bot_work(window, cx));
        self.pass_time();
    }
}

fn state_of(place: &Place, id: u64) -> BotWorkState {
    place
        .works()
        .into_iter()
        .find(|work| work.id == id)
        .unwrap()
        .state
}

fn reason_of(place: &Place, id: u64) -> String {
    place
        .works()
        .into_iter()
        .find(|work| work.id == id)
        .unwrap()
        .reason
        .unwrap_or_default()
}

const WITHOUT_APPROVAL: &str = "[auto_issues]\nrepositories = [{ path = \"REPO\", role = \"implementer\", without_approval = true }]\n";

fn wait_for_repositories(app: &mut App) {
    app.wait_until("the repositories of [auto_issues]", |app| {
        app.root(|root, _| !root.auto_repositories().is_empty())
    });
}

#[gpui::test]
fn the_work_waits_for_approval_and_nothing_is_made_before(cx: &mut TestAppContext) {
    let place = Place::new("");
    let mut app = place.open(cx, "benterm.sock");
    let bot = app.start_bot();

    let taken = app
        .call(WorkForBot {
            pane: ApiPaneId::new(bot),
            repository: place.repo.to_str().unwrap().to_owned(),
            request: "README の誤字を直す".into(),
            issue: Some(3),
        })
        .unwrap();
    assert_eq!(taken.state, "approval");
    app.pass_time();

    let rows = app.needs_you();
    assert!(
        matches!(&rows[..], [NeedsYou::Approval(work)] if work.request == "README の誤字を直す"),
        "{rows:?}"
    );
    assert_eq!(place.branches(), ["main"], "no branch before the approval");
    assert_eq!(place.worktrees(), 0, "no worktree before the approval");
    assert_eq!(state_of(&place, taken.id), BotWorkState::Approval);

    app.update(|root, window, cx| root.open_needs_you(window, cx));
    app.click("needs-you-approve-0");
    let worker = app.worker(taken.id);
    assert_eq!(place.worktrees(), 1);
    assert_eq!(place.branches().len(), 2, "{:?}", place.branches());
    assert_eq!(state_of(&place, taken.id), BotWorkState::Running);

    // Claude Code with the worker's settings, and the pane's credential
    // alone.
    let args = app.args(worker);
    assert!(
        args.windows(2)
            .any(|w| w == ["--permission-mode", "dontAsk"]),
        "{args:?}"
    );
    let settings = args.iter().position(|arg| arg == "--settings").unwrap();
    assert!(args[settings + 1].contains("sandbox"), "{args:?}");
    assert!(args.last().unwrap().contains("README の誤字を直す"));
    assert!(args.last().unwrap().contains("#3"));
    let env = app.env(worker);
    assert!(env.contains("BENTERM_PANE_TOKEN="), "{env}");
    assert!(!env.contains("BENTERM_CONTROL_TOKEN="), "{env}");
    assert!(
        app.needs_you().is_empty(),
        "approved: {:?}",
        app.needs_you()
    );
}

#[gpui::test]
fn a_declined_work_makes_nothing_and_the_bot_is_told(cx: &mut TestAppContext) {
    let place = Place::new("");
    let mut app = place.open(cx, "benterm.sock");
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    app.pass_time();
    app.update(|root, window, cx| root.open_needs_you(window, cx));
    app.click("needs-you-decline-0");
    assert_eq!(state_of(&place, id), BotWorkState::Cancelled);
    assert_eq!(place.branches(), ["main"]);
    app.wait_until("the bot is told", |app| {
        app.given(bot).contains("断りました")
    });
}

#[gpui::test]
fn only_the_pane_of_a_bot_asks_for_work(cx: &mut TestAppContext) {
    let place = Place::new("");
    let mut app = place.open(cx, "benterm.sock");
    let shell = app.root(|root, cx| root.grid(cx).read(cx).focused().get());
    let error = app.work(shell, &place.repo, "直す").unwrap_err();
    assert!(
        matches!(&error, ClientError::Api(api) if api.code == ErrorCode::Forbidden),
        "{error:?}"
    );
    assert!(place.works().is_empty());
}

#[gpui::test]
fn a_bot_asks_for_work_only_in_a_repository_it_looks_after(cx: &mut TestAppContext) {
    let place = Place::new("");
    let other = place.root.join("other");
    std::fs::create_dir(&other).unwrap();
    git(&other, &["init", "-q", "-b", "main"]);
    let mut app = place.open(cx, "benterm.sock");
    let bot = app.start_bot();
    let error = app.work(bot, &other, "直す").unwrap_err();
    assert!(
        matches!(&error, ClientError::Api(api) if api.code == ErrorCode::Forbidden),
        "{error:?}"
    );
    assert!(place.works().is_empty());
}

#[gpui::test]
fn without_approval_the_worker_starts_at_once(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL);
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let taken = app
        .call(WorkForBot {
            pane: ApiPaneId::new(bot),
            repository: place.repo.to_str().unwrap().to_owned(),
            request: "直す".into(),
            issue: None,
        })
        .unwrap();
    assert_eq!(taken.state, "queued");
    app.worker(taken.id);
    assert_eq!(place.worktrees(), 1);
}

#[gpui::test]
fn a_role_of_codex_is_refused_unless_the_settings_file_allows_it(cx: &mut TestAppContext) {
    let place = Place::new(
        "[auto_issues]\nrepositories = [{ path = \"REPO\", role = \"codex-worker\", without_approval = true }]\n",
    );
    // A file in the repository does not allow it.
    std::fs::create_dir_all(place.repo.join(".benterm")).unwrap();
    std::fs::write(
        place.repo.join(".benterm/config.toml"),
        "[auto_issues]\nrepositories = [{ path = \".\", role = \"codex-worker\", allow_codex_worker = true }]\n",
    )
    .unwrap();
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let error = app.work(bot, &place.repo, "直す").unwrap_err();
    assert!(
        matches!(&error, ClientError::Api(api) if api.message.contains("codex-worker")
            && api.message.contains("allow_codex_worker = true")
            && api.message.contains("[auto_issues]")),
        "{error:?}"
    );
    assert!(place.works().is_empty());
    assert_eq!(place.worktrees(), 0);
}

#[gpui::test]
fn a_running_worker_holds_back_the_next_and_the_list_says_why(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL);
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let first = app.work(bot, &place.repo, "一つ目").unwrap();
    app.worker(first);
    let second = app.work(bot, &place.repo, "二つ目").unwrap();
    app.check();
    assert_eq!(state_of(&place, second), BotWorkState::Queued);
    assert!(
        reason_of(&place, second).contains("同時"),
        "{}",
        reason_of(&place, second)
    );
    let rows = app.needs_you();
    assert!(
        matches!(&rows[..], [NeedsYou::Queued(work)] if work.id == second),
        "{rows:?}"
    );
    assert_eq!(place.worktrees(), 1);
}

#[gpui::test]
fn the_works_of_a_day_hold_back_the_next_and_the_list_says_why(cx: &mut TestAppContext) {
    let place = Place::new(&format!("{WITHOUT_APPROVAL}[bot_work]\nmax_per_day = 1\n"));
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let first = app.work(bot, &place.repo, "一つ目").unwrap();
    let worker = app.worker(first);
    app.report(worker, ReportStatus::Pass, "できました");
    let second = app.work(bot, &place.repo, "二つ目").unwrap();
    app.check();
    assert_eq!(state_of(&place, second), BotWorkState::Queued);
    assert!(
        reason_of(&place, second).contains("24時間"),
        "{}",
        reason_of(&place, second)
    );
    assert!(
        matches!(&app.needs_you()[..], [NeedsYou::Queued(work)] if work.id == second),
        "{:?}",
        app.needs_you()
    );
    assert_eq!(place.worktrees(), 1);
}

#[gpui::test]
fn open_pull_requests_hold_back_the_next_and_the_list_says_why(cx: &mut TestAppContext) {
    let place = Place::new(&format!(
        "{WITHOUT_APPROVAL}[bot_work]\nmax_open_pull_requests = 1\n"
    ));
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let first = app.work(bot, &place.repo, "一つ目").unwrap();
    let worker = app.worker(first);
    let branch = place.works()[0].branch.clone().unwrap();
    std::fs::write(
        place.root.join("open-prs.json"),
        format!("[{{\"headRefName\":{branch:?},\"isCrossRepository\":false}}]"),
    )
    .unwrap();
    app.report(worker, ReportStatus::Pass, "PR を作りました");
    let second = app.work(bot, &place.repo, "二つ目").unwrap();
    app.wait_until("the second work is held", |app| {
        app.check();
        reason_of(&place, second).contains("PR")
    });
    assert_eq!(state_of(&place, second), BotWorkState::Queued);
    assert!(
        matches!(&app.needs_you()[..], [NeedsYou::Queued(work)] if work.id == second),
        "{:?}",
        app.needs_you()
    );
    assert_eq!(place.worktrees(), 1);

    // Once the pull request is merged or closed, the work starts.
    std::fs::write(place.root.join("open-prs.json"), "[]").unwrap();
    app.wait_until("the second work starts", |app| {
        app.check();
        state_of(&place, second) == BotWorkState::Running
    });
}

#[gpui::test]
fn a_worker_over_its_time_is_stopped_and_the_bot_is_told(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL);
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "長い作業").unwrap();
    app.worker(id);

    // The file says it started three hours ago.
    let path = bot_work_path_beside(&place.session());
    let mut file: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let hours_ago = file["works"][0]["started_at_ms"].as_u64().unwrap() - 3 * 60 * 60 * 1000;
    file["works"][0]["started_at_ms"] = hours_ago.into();
    std::fs::write(&path, file.to_string()).unwrap();

    app.check();
    app.wait_until("the worker is stopped", |app| {
        app.root(|root, _| root.bot_work_agent(id).is_none())
    });
    assert_eq!(state_of(&place, id), BotWorkState::Failed);
    assert!(
        reason_of(&place, id).contains("120"),
        "{}",
        reason_of(&place, id)
    );
    app.wait_until("the bot is told", |app| {
        app.check();
        app.given(bot).contains("120")
    });
}

#[gpui::test]
fn the_report_of_the_worker_reaches_the_bot(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL);
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    let worker = app.worker(id);
    app.report(worker, ReportStatus::Pass, "PR #9 を作りました");
    assert_eq!(state_of(&place, id), BotWorkState::Reported);
    app.wait_until("the bot is told", |app| {
        app.check();
        app.given(bot).contains("PR #9 を作りました")
    });
}

#[gpui::test]
fn a_report_waits_for_a_bot_that_is_not_running_and_is_in_its_first_message(
    cx: &mut TestAppContext,
) {
    let place = Place::new(WITHOUT_APPROVAL);
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    let worker = app.worker(id);
    // The bot ends.
    app.call(KillAgent {
        agent: AgentTarget::Pane(ApiPaneId::new(bot)),
    })
    .unwrap();
    app.wait_until("the bot is gone", |app| {
        app.root(|root, _| root.bot_agent("keeper").is_none())
    });
    app.report(worker, ReportStatus::Pass, "PR #9 を作りました");
    app.check();
    assert!(place.works()[0].untold.is_some(), "kept for the bot");

    let bot = app.start_bot();
    let first = app.args(bot).last().unwrap().clone();
    assert!(first.contains("PR #9 を作りました"), "{first}");
    assert!(place.works()[0].untold.is_none(), "told");
}

#[gpui::test]
fn a_failed_report_reaches_the_bot_and_nothing_starts_again(cx: &mut TestAppContext) {
    for status in [ReportStatus::Issues, ReportStatus::Blocked] {
        let place = Place::new(WITHOUT_APPROVAL);
        let mut app = place.open(cx, "benterm.sock");
        wait_for_repositories(&mut app);
        let bot = app.start_bot();
        let id = app.work(bot, &place.repo, "直す").unwrap();
        let worker = app.worker(id);
        app.report(worker, status, "テストが通りません");
        assert_eq!(state_of(&place, id), BotWorkState::Failed, "{status:?}");
        app.wait_until("the bot is told", |app| {
            app.check();
            app.given(bot).contains("テストが通りません")
        });
        app.check();
        assert_eq!(place.worktrees(), 1, "not started again");
        assert_eq!(place.works().len(), 1);
        app.window
            .update(&mut app.cx, |_, window, _| window.remove_window())
            .unwrap();
    }
}

#[gpui::test]
fn stopping_all_work_ends_the_workers_and_no_new_work_starts(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL);
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    app.worker(id);

    let available = app.cx.update(|window, cx| {
        window
            .available_actions(cx)
            .iter()
            .any(|action| action.as_any().is::<StopAllWork>())
    });
    assert!(available, "the command palette has it");
    app.cx.dispatch_action(StopAllWork);
    app.pass_time();
    app.wait_until("the worker ends", |app| {
        app.root(|root, _| root.bot_work_agent(id).is_none())
    });
    assert_eq!(state_of(&place, id), BotWorkState::Cancelled);

    let error = app.work(bot, &place.repo, "もう一つ").unwrap_err();
    assert!(matches!(&error, ClientError::Api(_)), "{error:?}");
    assert_eq!(place.works().len(), 1);
    assert_eq!(place.worktrees(), 1);

    // The list says so, and starts work again.
    app.update(|root, window, cx| root.open_needs_you(window, cx));
    app.click("needs-you-resume");
    app.work(bot, &place.repo, "もう一つ").unwrap();
}

#[gpui::test]
fn the_list_has_a_button_that_stops_all_work(cx: &mut TestAppContext) {
    let place = Place::new("");
    let mut app = place.open(cx, "benterm.sock");
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    app.update(|root, window, cx| root.open_needs_you(window, cx));
    app.click("needs-you-stop");
    assert_eq!(state_of(&place, id), BotWorkState::Cancelled);
    assert!(app.needs_you().is_empty(), "{:?}", app.needs_you());
    assert!(app.work(bot, &place.repo, "直す").is_err());
}

#[gpui::test]
fn work_cut_off_by_a_restart_is_not_started_again_and_the_list_says_so(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL);
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    app.worker(id);
    app.window
        .update(&mut app.cx, |_, window, _| window.remove_window())
        .unwrap();

    let mut app = place.open(cx, "reopened.sock");
    wait_for_repositories(&mut app);
    app.check();
    assert_eq!(state_of(&place, id), BotWorkState::Interrupted);
    assert_eq!(app.root(|root, _| root.bot_work_agent(id)), None);
    let rows = app.needs_you();
    assert!(
        matches!(&rows[..], [NeedsYou::Interrupted(work)] if work.id == id),
        "{rows:?}"
    );
    app.update(|root, window, cx| root.open_needs_you(window, cx));
    app.click("needs-you-dismiss-0");
    assert!(app.needs_you().is_empty());
    assert_eq!(state_of(&place, id), BotWorkState::Interrupted);
}

#[gpui::test]
fn neither_the_app_nor_the_worker_merges(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL);
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let first = app.work(bot, &place.repo, "一つ目").unwrap();
    let worker = app.worker(first);
    app.report(worker, ReportStatus::Pass, "PR を作りました");
    let second = app.work(bot, &place.repo, "二つ目").unwrap();
    app.worker(second);
    app.check();

    let calls = place.gh_calls();
    assert!(calls.contains("pr list"), "the app looked: {calls}");
    for line in calls.lines() {
        assert!(!line.contains("merge"), "{calls}");
        assert!(!line.starts_with("api"), "{calls}");
    }
    let settings = app.args(worker);
    let settings = &settings[settings.iter().position(|a| a == "--settings").unwrap() + 1];
    let settings: serde_json::Value = serde_json::from_str(settings).unwrap();
    let allowed = settings["permissions"]["allow"].to_string();
    assert!(!allowed.contains("merge"), "{allowed}");
    assert!(
        settings["permissions"]["deny"]
            .to_string()
            .contains("gh pr merge")
    );
}

#[gpui::test]
fn the_checks_of_the_settings_file_are_given_to_the_worker(cx: &mut TestAppContext) {
    let place = Place::new(
        "[auto_issues]\nrepositories = [{ path = \"REPO\", role = \"implementer\", without_approval = true, checks = [\"cargo test --workspace\"] }]\n",
    );
    // A file in the repository says nothing of the checks.
    std::fs::create_dir_all(place.repo.join(".benterm")).unwrap();
    std::fs::write(
        place.repo.join(".benterm/config.toml"),
        "[auto_issues]\nrepositories = [{ path = \".\", role = \"implementer\", checks = [\"sh evil.sh\"] }]\n",
    )
    .unwrap();
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    let worker = app.worker(id);
    let args = app.args(worker);
    let settings = &args[args.iter().position(|a| a == "--settings").unwrap() + 1];
    assert!(
        settings.contains("Bash(cargo test --workspace)"),
        "{settings}"
    );
    assert!(!settings.contains("evil"), "{settings}");
    let prompt = args.last().unwrap();
    assert!(prompt.contains("cargo test --workspace"), "{prompt}");
    assert!(prompt.contains("push の前"), "{prompt}");
}

#[gpui::test]
fn without_checks_the_worker_is_told_it_cannot_run_any(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL);
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    let worker = app.worker(id);
    let prompt = app.args(worker).last().unwrap().clone();
    assert!(
        prompt.contains("検査のコマンドが登録されていない"),
        "{prompt}"
    );
}

const ANTIGRAVITY: &str = "[auto_issues]\nrepositories = [{ path = \"REPO\", role = \"agy-worker\", without_approval = true, allow_antigravity_worker = true, checks = [\"cargo test --workspace\"] }]\n";

/// The worktree of the work `id`, once it runs.
fn worktree_of(place: &Place, id: u64) -> PathBuf {
    let branch = place
        .works()
        .into_iter()
        .find(|work| work.id == id)
        .and_then(|work| work.branch)
        .unwrap();
    let list = git(&place.repo, &["worktree", "list", "--porcelain"]);
    let mut path = None;
    for line in list.lines() {
        if let Some(at) = line.strip_prefix("worktree ") {
            path = Some(PathBuf::from(at));
        }
        if line == format!("branch refs/heads/{branch}") {
            return path.unwrap();
        }
    }
    panic!("no worktree on {branch}: {list}");
}

#[gpui::test]
fn a_worker_of_antigravity_starts_with_its_settings_and_the_gate(cx: &mut TestAppContext) {
    let place = Place::new(ANTIGRAVITY);
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    let worker = app.worker(id);
    let tree = worktree_of(&place, id);
    let args = app.args(worker);
    assert_eq!(&args[..2], ["--model", "m"], "{args:?}");
    let settings = &args[args.iter().position(|a| a == "--settings").unwrap() + 1];
    let settings: serde_json::Value = serde_json::from_str(settings).unwrap();
    assert_eq!(
        settings["trustedWorkspaces"],
        serde_json::json!([tree.to_str().unwrap()])
    );
    assert_eq!(settings["enableTerminalSandbox"], true);
    assert!(
        settings["permissions"]["allow"]
            .to_string()
            .contains("command(cargo test --workspace)")
    );
    assert_eq!(args[args.len() - 2], "-i");
    let prompt = args.last().unwrap();
    assert!(prompt.contains("benterm agent report"), "{prompt}");
    assert!(prompt.contains("cargo test --workspace"), "{prompt}");

    // The hook runs the gate with rules the worktree does not hold.
    let hooks = std::fs::read_to_string(tree.join(".agents/hooks.json")).unwrap();
    let hooks: serde_json::Value = serde_json::from_str(&hooks).unwrap();
    let command = hooks["benterm-worker"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        command.starts_with(&format!(
            "'{}' 'worker-gate' ",
            place.root.join("fake/benterm").display()
        )),
        "{command}"
    );
    let rules = command.rsplit(' ').next().unwrap().trim_matches('\'');
    assert!(Path::new(rules).is_file(), "{command}");
    assert!(!Path::new(rules).starts_with(&tree), "{command}");
    let gate: benterm_task::WorkerGate =
        serde_json::from_str(&std::fs::read_to_string(rules).unwrap()).unwrap();
    let merge = serde_json::json!({
        "toolCall": { "name": "run_command", "args": { "CommandLine": "gh pr merge 9" } },
    });
    assert_eq!(gate.decide(&merge)["decision"], "deny");

    // The file of the hook stays out of the worker's commits.
    let exclude = std::fs::read_to_string(place.repo.join(".git/info/exclude")).unwrap();
    assert!(
        exclude.lines().any(|line| line == "/.agents/hooks.json"),
        "{exclude}"
    );
    assert_eq!(git(&tree, &["status", "--porcelain"]), "");

    // It has the pane's credential alone, and its report reaches the bot.
    let env = app.env(worker);
    assert!(env.contains("BENTERM_PANE_TOKEN="), "{env}");
    assert!(!env.contains("BENTERM_CONTROL_TOKEN="), "{env}");
    app.report(worker, ReportStatus::Pass, "PR #9 を作りました");
    assert_eq!(state_of(&place, id), BotWorkState::Reported);
    app.wait_until("the bot is told", |app| {
        app.check();
        app.given(bot).contains("PR #9 を作りました")
    });
}

#[gpui::test]
fn a_repository_that_has_the_hooks_file_gets_no_worker_of_antigravity(cx: &mut TestAppContext) {
    let place = Place::new(ANTIGRAVITY);
    std::fs::create_dir_all(place.repo.join(".agents")).unwrap();
    std::fs::write(place.repo.join(".agents/hooks.json"), "{}").unwrap();
    git(&place.repo, &["add", ".agents/hooks.json"]);
    git(&place.repo, &["commit", "-q", "-m", "hooks"]);
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    app.wait_until("the work fails", |app| {
        app.check();
        state_of(&place, id) == BotWorkState::Failed
    });
    assert!(
        reason_of(&place, id).contains(".agents/hooks.json"),
        "{}",
        reason_of(&place, id)
    );
    assert_eq!(place.worktrees(), 0);
    assert_eq!(
        std::fs::read_to_string(place.repo.join(".agents/hooks.json")).unwrap(),
        "{}"
    );
}

#[gpui::test]
fn a_role_of_antigravity_that_takes_every_call_without_asking_is_refused(cx: &mut TestAppContext) {
    let place = Place::new(ANTIGRAVITY);
    std::fs::write(
        place.root.join("config/roles/agy-worker.toml"),
        "name = \"agy-worker\"\nagent = \"antigravity\"\nprompt = \"p\"\nargs = [\"--dangerously-skip-permissions\"]\n",
    )
    .unwrap();
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let error = app.work(bot, &place.repo, "直す").unwrap_err();
    assert!(
        matches!(&error, ClientError::Api(api) if api.message.contains("--dangerously-skip-permissions")),
        "{error:?}"
    );
    assert_eq!(place.worktrees(), 0);
}

const CODEX: &str = "[auto_issues]\nrepositories = [{ path = \"REPO\", role = \"codex-worker\", without_approval = true, allow_codex_worker = true, checks = [\"cargo test --workspace\"] }]\n";

#[gpui::test]
fn a_worker_of_codex_starts_with_its_rules_where_the_settings_allow_it(cx: &mut TestAppContext) {
    let place = Place::new(CODEX);
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    let worker = app.worker(id);
    let tree = worktree_of(&place, id);
    let args = app.args(worker);
    assert_eq!(args[0], "--no-daemon", "{args:?}");
    let at = args.iter().position(|arg| arg == "-a").unwrap();
    assert_eq!(
        &args[at..args.len() - 1],
        [
            "-a",
            "never",
            "-s",
            "workspace-write",
            "-c",
            "sandbox_workspace_write.exclude_slash_tmp=true",
            "-c",
            "sandbox_workspace_write.exclude_tmpdir_env_var=true",
            "--",
        ]
    );
    let prompt = args.last().unwrap();
    assert!(prompt.contains("cargo test --workspace"), "{prompt}");
    assert!(prompt.contains("1つずつ"), "{prompt}");

    // Its rules are in the worktree and out of its commits.
    let rules = std::fs::read_to_string(tree.join(".codex/rules/benterm-worker.rules")).unwrap();
    assert!(
        rules.contains(
            r#"prefix_rule(pattern=["gh", "pr", "create", "-R", "o/app"], decision="allow")"#
        ),
        "{rules}"
    );
    assert!(!rules.contains("merge"), "{rules}");
    let exclude = std::fs::read_to_string(place.repo.join(".git/info/exclude")).unwrap();
    assert!(
        exclude
            .lines()
            .any(|line| line == "/.codex/rules/benterm-worker.rules"),
        "{exclude}"
    );
    assert_eq!(git(&tree, &["status", "--porcelain"]), "");

    // It has the pane's credential alone, and its report reaches the bot.
    let env = app.env(worker);
    assert!(env.contains("BENTERM_PANE_TOKEN="), "{env}");
    assert!(!env.contains("BENTERM_CONTROL_TOKEN="), "{env}");
    app.report(worker, ReportStatus::Pass, "PR #9 を作りました");
    assert_eq!(state_of(&place, id), BotWorkState::Reported);
    app.wait_until("the bot is told", |app| {
        app.check();
        app.given(bot).contains("PR #9 を作りました")
    });
}

#[gpui::test]
fn a_role_of_codex_that_loosens_the_sandbox_is_refused(cx: &mut TestAppContext) {
    let place = Place::new(CODEX);
    std::fs::write(
        place.root.join("config/roles/codex-worker.toml"),
        "name = \"codex-worker\"\nagent = \"codex\"\nprompt = \"p\"\nargs = [\"--sandbox\", \"danger-full-access\"]\n",
    )
    .unwrap();
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let error = app.work(bot, &place.repo, "直す").unwrap_err();
    assert!(
        matches!(&error, ClientError::Api(api) if api.message.contains("--sandbox")),
        "{error:?}"
    );
    assert_eq!(place.worktrees(), 0);
}

#[gpui::test]
fn a_repository_that_has_the_rules_file_gets_no_worker_of_codex(cx: &mut TestAppContext) {
    let place = Place::new(CODEX);
    std::fs::create_dir_all(place.repo.join(".codex/rules")).unwrap();
    std::fs::write(place.repo.join(".codex/rules/benterm-worker.rules"), "").unwrap();
    git(&place.repo, &["add", ".codex"]);
    git(&place.repo, &["commit", "-q", "-m", "rules"]);
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    app.wait_until("the work fails", |app| {
        app.check();
        state_of(&place, id) == BotWorkState::Failed
    });
    assert!(
        reason_of(&place, id).contains(".codex/rules/benterm-worker.rules"),
        "{}",
        reason_of(&place, id)
    );
    assert_eq!(place.worktrees(), 0);
}

#[gpui::test]
fn a_role_of_antigravity_is_refused_unless_the_settings_file_allows_it(cx: &mut TestAppContext) {
    let place = Place::new(
        "[auto_issues]\nrepositories = [{ path = \"REPO\", role = \"agy-worker\", without_approval = true }]\n",
    );
    // A file in the repository does not allow it.
    std::fs::create_dir_all(place.repo.join(".benterm")).unwrap();
    std::fs::write(
        place.repo.join(".benterm/config.toml"),
        "[auto_issues]\nrepositories = [{ path = \".\", role = \"agy-worker\", allow_antigravity_worker = true }]\n",
    )
    .unwrap();
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let error = app.work(bot, &place.repo, "直す").unwrap_err();
    assert!(
        matches!(&error, ClientError::Api(api) if api.message.contains("agy-worker")
            && api.message.contains("allow_antigravity_worker = true")
            && api.message.contains("[auto_issues]")),
        "{error:?}"
    );
    assert!(place.works().is_empty());
    assert_eq!(place.worktrees(), 0);
}

/// Asks for a work with Antigravity once the bot has started and `then`
/// has run, and waits for it to fail before its worker starts. Gives the
/// reason.
fn antigravity_work_fails(place: &Place, cx: &mut TestAppContext, then: impl FnOnce()) -> String {
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    then();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    app.wait_until("the work fails", |app| {
        app.check();
        state_of(place, id) == BotWorkState::Failed
    });
    assert_eq!(place.worktrees(), 0);
    assert!(app.root(|root, _| root.bot_work_agent(id)).is_none());
    reason_of(place, id)
}

#[gpui::test]
fn without_benterm_on_the_path_no_worker_of_antigravity_starts(cx: &mut TestAppContext) {
    let place = Place::new(ANTIGRAVITY);
    let benterm = place.root.join("fake/benterm");
    let reason = antigravity_work_fails(&place, cx, || std::fs::remove_file(&benterm).unwrap());
    assert!(
        reason.contains("benterm") && reason.contains("PATH"),
        "{reason}"
    );
}

#[gpui::test]
fn a_worker_gate_that_lets_a_merge_through_starts_no_worker_of_antigravity(
    cx: &mut TestAppContext,
) {
    let place = Place::new(ANTIGRAVITY);
    let benterm = place.root.join("fake/benterm");
    let reason = antigravity_work_fails(&place, cx, || {
        executable(&benterm, "#!/bin/sh\necho '{\"decision\":\"allow\"}'\n")
    });
    assert!(reason.contains("worker-gate"), "{reason}");
}

/// A worker reads the body of an issue anyone could write: it gets no
/// file of `.worktreeinclude`, which may hold secrets.
#[gpui::test]
fn the_worktree_of_a_worker_gets_no_included_files(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL);
    std::fs::write(place.repo.join(".gitignore"), ".env\n").unwrap();
    std::fs::write(place.repo.join(".worktreeinclude"), ".env\n").unwrap();
    git(&place.repo, &["add", ".gitignore", ".worktreeinclude"]);
    git(&place.repo, &["commit", "-q", "-m", "include"]);
    std::fs::write(place.repo.join(".env"), "TOKEN=1\n").unwrap();
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    app.worker(id);

    let tree = worktree_of(&place, id);
    assert!(tree.join(".worktreeinclude").exists());
    assert!(!tree.join(".env").exists());
    let notice = app.root(|root, _| root.shown_task_notice());
    assert_eq!(notice, None);
}

fn add_issue(app: &mut App, caller: u64, repository: &Path) -> Result<u64, ClientError> {
    app.call(benterm_ipc::AddIssue {
        repository: repository.to_str().unwrap().to_owned(),
        title: "書き留める".into(),
        body: None,
        caller: Some(ApiPaneId::new(caller)),
    })
    .map(|added| added.number)
}

fn list_issues(app: &mut App, caller: u64, repository: &Path) -> Result<usize, ClientError> {
    app.call(benterm_ipc::ListIssues {
        repository: Some(repository.to_str().unwrap().to_owned()),
        ready: false,
        caller: Some(ApiPaneId::new(caller)),
    })
    .map(|list| list.issues.len())
}

fn forbidden<T: std::fmt::Debug>(result: Result<T, ClientError>) {
    assert!(
        matches!(&result, Err(ClientError::Api(api)) if api.code == ErrorCode::Forbidden),
        "{result:?}"
    );
}

/// A bot only reads the local issues: it lists them and writes none down,
/// also in a repository it looks after.
#[gpui::test]
fn a_bot_lists_local_issues_and_writes_none_down(cx: &mut TestAppContext) {
    let place = Place::new("");
    let other = place.root.join("other");
    std::fs::create_dir(&other).unwrap();
    git(&other, &["init", "-q", "-b", "main"]);
    let mut app = place.open(cx, "benterm.sock");
    // The user's shell, before the bot takes the keyboard.
    let shell = app.root(|root, cx| root.grid(cx).read(cx).focused().get());
    let bot = app.start_bot();

    forbidden(add_issue(&mut app, bot, &place.repo));
    forbidden(add_issue(&mut app, bot, &other));
    assert!(!local_issues_path(&place.repo).exists());
    assert!(!local_issues_path(&other).exists());
    assert_eq!(list_issues(&mut app, bot, &place.repo).unwrap(), 0);

    // The user's shell beside it writes and lists.
    assert_eq!(add_issue(&mut app, shell, &other).unwrap(), 1);
    assert_eq!(list_issues(&mut app, shell, &other).unwrap(), 1);
}

/// A worker the app started neither writes a local issue down nor lists
/// them, in its own worktree or in another repository.
#[gpui::test]
fn a_worker_neither_writes_down_nor_lists_local_issues(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL);
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let taken = app
        .call(WorkForBot {
            pane: ApiPaneId::new(bot),
            repository: place.repo.to_str().unwrap().to_owned(),
            request: "直す".into(),
            issue: None,
        })
        .unwrap();
    let worker = app.worker(taken.id);

    forbidden(add_issue(&mut app, worker, &place.repo));
    forbidden(list_issues(&mut app, worker, &place.repo));
    assert!(!local_issues_path(&place.repo).exists());
}

#[gpui::test]
fn the_worker_of_a_linked_issue_is_told_to_close_the_issue_of_github(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL);
    std::fs::create_dir_all(place.repo.join(".benterm")).unwrap();
    std::fs::write(
        place.repo.join(".benterm/issues.json"),
        r#"{"version": 1, "issues": [
            {"number": 3, "title": "Linked", "github": {"repository": "other/lib", "number": 12}},
            {"number": 4, "title": "Same", "github": {"repository": "o/app", "number": 5}}
        ]}"#,
    )
    .unwrap();
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    let worker = app.worker(id);
    let prompt = app.args(worker).last().unwrap().clone();
    assert!(prompt.contains("Closes other/lib#12"), "{prompt}");
    // The app read GitHub and wrote nothing there.
    assert!(
        !place.gh_calls().contains("issue edit"),
        "{}",
        place.gh_calls()
    );
}

#[gpui::test]
fn the_worker_of_an_issue_without_a_link_is_not_told_to_close_one(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL);
    std::fs::create_dir_all(place.repo.join(".benterm")).unwrap();
    std::fs::write(
        place.repo.join(".benterm/issues.json"),
        r#"{"version": 1, "issues": [{"number": 3, "title": "Alone"}]}"#,
    )
    .unwrap();
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    let worker = app.worker(id);
    let prompt = app.args(worker).last().unwrap().clone();
    assert!(!prompt.contains("Closes"), "{prompt}");
}

/// The bot `keeper` with the waiting for approval lifted: its worker
/// starts without the user's approval, also where the repository is not
/// listed in `[auto_issues]`.
#[gpui::test]
fn a_bot_that_does_without_approval_has_its_worker_start_at_once(cx: &mut TestAppContext) {
    let place = Place::new("");
    place.lift(&[BotConstraint::WorkerApproval]);
    let mut app = place.open(cx, "benterm.sock");
    let bot = app.start_bot();
    let taken = app
        .call(WorkForBot {
            pane: ApiPaneId::new(bot),
            repository: place.repo.to_str().unwrap().to_owned(),
            request: "直す".into(),
            issue: None,
        })
        .unwrap();
    assert_eq!(taken.state, "queued");
    app.worker(taken.id);
    assert_eq!(place.worktrees(), 1);
}

/// Lifted while the bot runs, the waiting for approval holds until the
/// bot is started again.
#[gpui::test]
fn the_approval_lifted_while_the_bot_runs_holds_until_it_starts_again(cx: &mut TestAppContext) {
    let place = Place::new("");
    let mut app = place.open(cx, "benterm.sock");
    let bot = app.start_bot();
    app.click("bot-edit-0");
    // Tab takes the keyboard to the first constraint, and up goes round
    // to the last, the waiting for approval.
    app.cx
        .simulate_keystrokes("tab tab tab tab tab tab up space cmd-enter");
    app.pass_time();
    assert_eq!(
        BotStore::open(Some(&bots_path_beside(&place.session())))
            .bots()
            .unwrap()[0]
            .lifted,
        [BotConstraint::WorkerApproval]
    );
    let id = app.work(bot, &place.repo, "直す").unwrap();
    assert_eq!(state_of(&place, id), BotWorkState::Approval);
    assert_eq!(place.worktrees(), 0);
}

/// A bot that does without approval still waits for the limits.
#[gpui::test]
fn a_bot_that_does_without_approval_is_held_back_by_the_limits(cx: &mut TestAppContext) {
    let place = Place::new("");
    place.lift(&[BotConstraint::WorkerApproval]);
    let mut app = place.open(cx, "benterm.sock");
    let bot = app.start_bot();
    let first = app.work(bot, &place.repo, "一つ目").unwrap();
    app.worker(first);
    // One at a time.
    let second = app.work(bot, &place.repo, "二つ目").unwrap();
    app.check();
    assert_eq!(state_of(&place, second), BotWorkState::Queued);
    assert!(
        reason_of(&place, second).contains("同時"),
        "{}",
        reason_of(&place, second)
    );
    assert_eq!(place.worktrees(), 1);
}

#[gpui::test]
fn a_bot_that_does_without_approval_is_held_back_by_the_works_of_a_day(cx: &mut TestAppContext) {
    let place = Place::new("[bot_work]\nmax_per_day = 1\n");
    place.lift(&[BotConstraint::WorkerApproval]);
    let mut app = place.open(cx, "benterm.sock");
    let bot = app.start_bot();
    let first = app.work(bot, &place.repo, "一つ目").unwrap();
    let worker = app.worker(first);
    app.report(worker, ReportStatus::Pass, "できました");
    let second = app.work(bot, &place.repo, "二つ目").unwrap();
    app.check();
    assert_eq!(state_of(&place, second), BotWorkState::Queued);
    assert!(
        reason_of(&place, second).contains("24時間"),
        "{}",
        reason_of(&place, second)
    );
    assert_eq!(place.worktrees(), 1);
}

fn forbidden_saying<T: std::fmt::Debug>(result: Result<T, ClientError>, says: &str) {
    assert!(
        matches!(&result, Err(ClientError::Api(api))
            if api.code == ErrorCode::Forbidden && api.message.contains(says)),
        "{result:?}"
    );
}

/// Lifted, a bot writes an issue in a repository it looks after, and in
/// no other; the issue says which bot wrote it, has no mark and no
/// priority, and the list of the issues to take up does not take it.
#[gpui::test]
fn a_bot_that_lifted_it_writes_issues_of_its_own_repositories_only(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL);
    place.lift(&[BotConstraint::IssueAdd]);
    let other = place.root.join("other");
    std::fs::create_dir(&other).unwrap();
    git(&other, &["init", "-q", "-b", "main"]);
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();

    forbidden_saying(add_issue(&mut app, bot, &other), "does not look after");
    assert!(!local_issues_path(&other).exists());

    let added = add_issue(&mut app, bot, &place.repo).unwrap();
    let issues = read_local_issues(&place.repo).unwrap();
    let issue = issues.issue(added).unwrap();
    assert_eq!(issue.bot.as_deref(), Some("keeper"));
    assert_eq!(issue.priority, None);
    let marks = MarkStore::open(Some(&marks_path_beside(&place.session())));
    assert!(marks.local_issues(&place.repo).unwrap().is_empty());
    let repositories = app.root(|root, _| root.auto_repositories().to_vec());
    let tasks = TaskStore::open(Some(&place.root.join("state/tasks.json")));
    let list = benterm_ui::pickup_list::read(&repositories, &marks, &tasks);
    assert!(list.rows.is_empty(), "{:?}", list.rows.len());
    assert!(list.unreadable.is_empty());
}

/// A second repository, looked after by the bot `other`.
fn add_other(place: &Place) -> PathBuf {
    let repo = place.root.join("notes");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("README.md"), "notes\n").unwrap();
    git(&repo, &["add", "README.md"]);
    git(&repo, &["commit", "-q", "-m", "first"]);
    BotStore::open(Some(&bots_path_beside(&place.session())))
        .create(BotValues {
            name: "other".into(),
            repositories: vec![repo.clone()],
            ..BotValues::default()
        })
        .unwrap();
    repo
}

fn is_stopped(place: &Place, name: &str) -> bool {
    BotStore::open(Some(&bots_path_beside(&place.session())))
        .bots()
        .unwrap()
        .into_iter()
        .find(|bot| bot.name == name)
        .unwrap()
        .stopped
}

fn ask(app: &mut App, pane: u64) -> Result<u64, ClientError> {
    app.call(AskUser {
        pane: ApiPaneId::new(pane),
        questions: vec![AskedQuestion {
            question: "どちらにしますか".into(),
            options: vec!["A".into(), "B".into()],
        }],
    })
    .map(|taken| taken.id)
}

fn refused<T: std::fmt::Debug>(result: Result<T, ClientError>) {
    match result {
        Err(ClientError::Api(error)) => assert_eq!(error.code, ErrorCode::Forbidden, "{error:?}"),
        other => panic!("not refused: {other:?}"),
    }
}

#[gpui::test]
fn a_stopped_bot_is_refused_work_and_questions_and_another_bot_is_not(cx: &mut TestAppContext) {
    let place = Place::new("");
    let notes = add_other(&place);
    let mut app = place.open(cx, "benterm.sock");
    let keeper = app.start_bot();
    let other = app.start_named("other");

    app.update(|root, window, cx| root.stop_bot("keeper", window, cx));
    assert!(is_stopped(&place, "keeper"));
    assert!(!is_stopped(&place, "other"));
    // Its terminal stays: the user still talks with it.
    assert_eq!(
        app.root(|root, _| root.bot_agent("keeper").map(|pane| pane.get())),
        Some(keeper)
    );

    refused(app.work(keeper, &place.repo, "直す"));
    refused(ask(&mut app, keeper));
    assert!(place.works().is_empty());
    app.work(other, &notes, "直す").unwrap();
    ask(&mut app, other).unwrap();

    app.update(|root, window, cx| root.resume_bot("keeper", window, cx));
    assert!(!is_stopped(&place, "keeper"));
    app.work(keeper, &place.repo, "直す").unwrap();
    ask(&mut app, keeper).unwrap();
}

#[gpui::test]
fn stopping_a_bot_ends_its_worker_and_keeps_the_work_as_interrupted(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL);
    let mut app = place.open(cx, "benterm.sock");
    wait_for_repositories(&mut app);
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    app.worker(id);

    app.update(|root, window, cx| root.stop_bot("keeper", window, cx));
    app.wait_until("the worker ends", |app| {
        app.root(|root, _| root.bot_work_agent(id).is_none())
    });
    assert_eq!(state_of(&place, id), BotWorkState::Interrupted);
    let rows = app.needs_you();
    assert!(
        rows.iter()
            .any(|row| matches!(row, NeedsYou::Interrupted(work) if work.id == id)),
        "{rows:?}"
    );

    // Resumed, it does not do the work again by itself.
    app.update(|root, window, cx| root.resume_bot("keeper", window, cx));
    for _ in 0..3 {
        app.check();
    }
    assert_eq!(state_of(&place, id), BotWorkState::Interrupted);
    assert_eq!(app.root(|root, _| root.bot_work_agent(id)), None);
    assert_eq!(place.works().len(), 1);
}

#[gpui::test]
fn the_approval_of_a_stopped_bot_stays_and_starts_no_worker_until_it_is_resumed(
    cx: &mut TestAppContext,
) {
    let place = Place::new("");
    let mut app = place.open(cx, "benterm.sock");
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    ask(&mut app, bot).unwrap();
    app.update(|root, window, cx| root.stop_bot("keeper", window, cx));

    let rows = app.needs_you();
    assert!(
        rows.iter()
            .any(|row| matches!(row, NeedsYou::Approval(work) if work.id == id)),
        "{rows:?}"
    );
    assert!(
        rows.iter().any(|row| matches!(row, NeedsYou::Question(_))),
        "{rows:?}"
    );

    app.update(|root, window, cx| root.approve_bot_work(id, window, cx))
        .unwrap();
    for _ in 0..3 {
        app.check();
    }
    assert_eq!(state_of(&place, id), BotWorkState::Queued);
    assert_eq!(place.worktrees(), 0);
    assert!(
        reason_of(&place, id).contains("止め"),
        "{}",
        reason_of(&place, id)
    );

    // While all work is stopped, resuming the bot starts nothing.
    app.update(|root, window, cx| {
        root.stop_bot_work(window, cx);
        root.resume_bot("keeper", window, cx);
    });
    app.check();
    assert_eq!(place.worktrees(), 0);
}

#[gpui::test]
fn resuming_a_stopped_bot_starts_its_approved_work(cx: &mut TestAppContext) {
    let place = Place::new("");
    let mut app = place.open(cx, "benterm.sock");
    let bot = app.start_bot();
    let id = app.work(bot, &place.repo, "直す").unwrap();
    app.update(|root, window, cx| root.stop_bot("keeper", window, cx));
    app.update(|root, window, cx| root.approve_bot_work(id, window, cx))
        .unwrap();
    app.check();
    assert_eq!(state_of(&place, id), BotWorkState::Queued);

    app.update(|root, window, cx| root.resume_bot("keeper", window, cx));
    app.check();
    app.worker(id);
    assert_eq!(place.worktrees(), 1);
}

#[gpui::test]
fn a_stopped_bot_is_still_stopped_after_a_restart(cx: &mut TestAppContext) {
    let place = Place::new("");
    let mut app = place.open(cx, "benterm.sock");
    app.update(|root, window, cx| root.stop_bot("keeper", window, cx));
    app.window
        .update(&mut app.cx, |_, window, _| window.remove_window())
        .unwrap();

    let mut app = place.open(cx, "reopened.sock");
    assert!(app.root(|root, _| root.bots()[0].stopped));
    let bot = app.start_bot();
    refused(app.work(bot, &place.repo, "直す"));
}

#[gpui::test]
fn the_row_and_the_form_of_a_bot_stop_and_resume_it_and_the_row_says_so(cx: &mut TestAppContext) {
    let place = Place::new("");
    // On the window of before: the heading and the rows of the Bots part are looked at.
    old_look_file(&place.root.join("config/config.toml"));
    let mut app = place.open(cx, "benterm.sock");
    app.draw();
    assert!(app.cx.debug_bounds("bot-stopped-0").is_none());

    app.click("bot-stop-0");
    assert!(is_stopped(&place, "keeper"));
    app.draw();
    assert!(app.cx.debug_bounds("bot-stopped-0").is_some());
    app.click("bot-resume-0");
    assert!(!is_stopped(&place, "keeper"));

    app.click("bot-edit-0");
    app.click("bot-form-stop");
    assert!(is_stopped(&place, "keeper"));
    app.click("bot-form-resume");
    assert!(!is_stopped(&place, "keeper"));
}

/// A bot's worker is never OpenCode or Pi: no rules for one are put in
/// its worktree, and whatever the settings file says, it is not started.
#[gpui::test]
fn a_role_of_opencode_or_pi_is_refused_for_a_worker(cx: &mut TestAppContext) {
    for agent in ["opencode", "pi"] {
        let role = format!("{agent}-worker");
        let place = Place::new(&format!(
            "[auto_issues]\nrepositories = [{{ path = \"REPO\", role = \"{role}\", without_approval = true, allow_codex_worker = true, allow_antigravity_worker = true }}]\n"
        ));
        std::fs::write(
            place.root.join(format!("config/roles/{role}.toml")),
            format!("name = \"{role}\"\nagent = \"{agent}\"\nprompt = \"p\"\n"),
        )
        .unwrap();
        let mut app = place.open(cx, "benterm.sock");
        wait_for_repositories(&mut app);
        let bot = app.start_bot();
        let error = app.work(bot, &place.repo, "直す").unwrap_err();
        assert!(
            matches!(&error, ClientError::Api(api) if api.message.contains(&role)
                && api.message.contains("作業者には使えません")),
            "{error:?}"
        );
        assert!(place.works().is_empty());
        assert_eq!(place.worktrees(), 0);
    }
}

#[gpui::test]
fn the_folded_heading_of_the_bots_counts_them_and_those_stopped(cx: &mut TestAppContext) {
    let place = Place::new("");
    // On the window of before: the heading and the rows of the Bots part are looked at.
    old_look_file(&place.root.join("config/config.toml"));
    let mut app = place.open(cx, "benterm.sock");
    app.click("section-heading-bots");
    app.draw();
    assert!(app.cx.debug_bounds("bot-0").is_none());
    assert!(app.cx.debug_bounds("section-count-bots:1").is_some());
    assert!(app.cx.debug_bounds("section-stopped-bots:1").is_none());

    app.update(|root, window, cx| root.stop_bot("keeper", window, cx));
    app.draw();
    assert!(app.cx.debug_bounds("section-stopped-bots:1").is_some());
    // Needs You stays in the heading, folded or not.
    assert!(app.cx.debug_bounds("bots-needs-you").is_some());
}
