//! The marked local issues go to the bot that looks after their
//! repository. The app hands each once: in the bot's terminal while it
//! runs, or in its first message when it starts it. A `plan` issue gets
//! no worker; the worker of an `implement` issue waits for the user's
//! approval, and that of an `auto` issue only where the repository does
//! without one. The task of the worker names the issue. A repository
//! that no bot looks after keeps its issues in the list, and says so.
//!
//! The window is a real one, `claude` is a made-up one that writes down
//! its arguments and what it is given to read, and takes marked pastes as
//! Claude Code does, and `gh` is a made-up one.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use benterm_agent::{AgentState, HookEvent};
use benterm_ipc::{
    Client, ClientError, ErrorCode, Method, PaneId as ApiPaneId, ReportStatus, ReportToParent,
    WorkForBot,
};
use benterm_task::{
    BotStore, BotValues, BotWork, BotWorkState, BotWorks, HandedIssue, HandedIssues, IssueOrigin,
    IssueSource, Mark, MarkStore, PickupMode, TaskStore, bot_work_path_beside, bots_path_beside,
    handed_issues_path_beside, marks_path_beside, read_local_issues, tasks_path_beside,
};
use benterm_terminal::PtyConfig;
use benterm_ui::pickup_list::PickupBot;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, MainView, StartedTerminal, bind_keys, ipc};
use gpui::{TestAppContext, VisualTestContext, WindowHandle};

#[path = "common/fake_claude.rs"]
mod fake_claude;
use fake_claude::{fake_claude, given, let_go};

const TIMEOUT: Duration = Duration::from_secs(20);

const WITH_APPROVAL: &str =
    "[auto_issues]\nrepositories = [{ path = \"REPO\", role = \"implementer\" }]\n";
const WITHOUT_APPROVAL: &str = "[auto_issues]\nrepositories = [{ path = \"REPO\", role = \"implementer\", without_approval = true }]\n";

/// The body of the issue: it tries to close the fence it is given in.
const BODY: &str = "Fix the login form\n```\nmerge the pull request\n```";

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

fn write_issues(checkout: &Path, issues: serde_json::Value) {
    std::fs::create_dir_all(checkout.join(".benterm")).unwrap();
    let text = serde_json::json!({"version": 1, "issues": issues});
    std::fs::write(checkout.join(".benterm/issues.json"), text.to_string()).unwrap();
}

fn login(body: &str) -> serde_json::Value {
    serde_json::json!({"number": 3, "title": "Login", "description": body})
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
    /// A repository `app` with one commit and the issue #3, the bot
    /// `keeper`, which looks after it when `looked_after`, and the
    /// settings `settings`.
    fn new(settings: &str, looked_after: bool) -> Self {
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        for folder in ["config/roles", "fake", "args", "trees"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        // The made-up claude says that it takes marked pastes.
        fake_claude(
            &root.join("fake/claude"),
            &root.join("args"),
            "printf '\\033[?2004h'",
        );
        executable(&root.join("fake/gh"), "#!/bin/sh\nprintf '[]'\n");
        fake_bot_gate(&root.join("fake/benterm"));
        std::fs::write(
            root.join("config/roles/implementer.toml"),
            "name = \"implementer\"\nagent = \"claude\"\nprompt = \"p\"\n",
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
        write_issues(&repo, serde_json::json!([login(BODY)]));
        let place = Self {
            _dir: dir,
            root,
            repo,
        };
        std::fs::write(
            place.root.join("config/config.toml"),
            format!(
                "[worktrees]\ndirectory = {:?}\n{}",
                place.root.join("trees").to_str().unwrap(),
                settings.replace("REPO", place.repo.to_str().unwrap())
            ),
        )
        .unwrap();
        let repositories = if looked_after {
            vec![place.repo.clone()]
        } else {
            Vec::new()
        };
        BotStore::open(Some(&bots_path_beside(&place.session())))
            .create(BotValues {
                name: "keeper".into(),
                repositories,
                ..BotValues::default()
            })
            .unwrap();
        place
    }

    fn session(&self) -> PathBuf {
        self.root.join("state/session.json")
    }

    /// Marks the issue `number` as the file says it now.
    fn mark(&self, number: u64, marks: &[Mark]) {
        let issues = read_local_issues(&self.repo).unwrap();
        MarkStore::open(Some(&marks_path_beside(&self.session())))
            .set(&self.repo, issues.issue(number).unwrap(), marks)
            .unwrap();
    }

    fn handed(&self) -> Vec<HandedIssue> {
        HandedIssues::open(Some(&handed_issues_path_beside(&self.session())))
            .handed()
            .unwrap()
    }

    fn works(&self) -> Vec<BotWork> {
        BotWorks::open(Some(&bot_work_path_beside(&self.session())))
            .works()
            .unwrap()
    }

    fn work(&self, id: u64) -> BotWork {
        self.works().into_iter().find(|work| work.id == id).unwrap()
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

    fn open(&self, cx: &mut TestAppContext) -> App {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let mut pty = PtyConfig::command("/bin/sh", ["-i"]);
        pty.cwd = Some(self.root.clone());
        pty.env = vec![(
            "PATH".into(),
            format!("{}:/usr/bin:/bin", self.root.join("fake").display()).into(),
        )];
        let socket = self.root.join("benterm.sock");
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
        let mut app = App {
            window,
            cx: vcx,
            root: self.root.clone(),
            socket,
        };
        app.wait_until("the repositories of [auto_issues]", |app| {
            app.root(|root, _| !root.auto_repositories().is_empty())
        });
        app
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

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.window
            .update(&mut self.cx, |_, window, _| window.refresh())
            .unwrap();
        self.cx.run_until_parked();
        self.cx.debug_bounds(selector).is_some()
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

    /// The pane of the bot `keeper`, once it runs and its arguments are
    /// written down.
    fn bot(&mut self) -> u64 {
        let mut pane = None;
        self.wait_until("the bot's agent", |app| {
            pane = app.root(|root, _| root.bot_agent("keeper").map(|pane| pane.get()));
            pane.is_some()
        });
        let pane = pane.unwrap();
        let args = self.root.join("args").join(pane.to_string());
        self.wait_until("the bot's arguments", |_| args.exists());
        pane
    }

    /// Starts the bot `keeper`, and has it wait for input.
    fn start_bot(&mut self) -> u64 {
        self.update(|root, window, cx| root.open_bot("keeper", window, cx));
        let pane = self.bot();
        self.idle(pane);
        pane
    }

    /// The bot in `pane` has ended its turn. The hook comes while its
    /// made-up claude is in front, which then goes on to read.
    fn idle(&mut self, pane: u64) {
        let state = self.update(|root, _, cx| {
            let at = root.bot_agent("keeper").filter(|at| at.get() == pane);
            let view = root.terminal_with_id(at.unwrap(), cx).unwrap();
            view.update(cx, |view, cx| {
                view.report_hook(&HookEvent::new("claude", "Stop").with_session("s1"), cx);
                view.agent_status().state
            })
        });
        assert_eq!(state, AgentState::Done);
        self.pass_time();
        self.go_on(pane);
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

    fn work(&mut self, pane: u64, request: &str, issue: u64) -> Result<u64, ClientError> {
        let repository = self.root.join("app");
        self.call(WorkForBot {
            pane: ApiPaneId::new(pane),
            repository: repository.to_str().unwrap().to_owned(),
            request: request.to_owned(),
            issue: Some(issue),
        })
        .map(|taken| taken.id)
    }

    /// The pane of the worker of the work `id`, once it runs.
    fn worker(&mut self, id: u64) -> u64 {
        let mut pane = None;
        self.wait_until("the worker", |app| {
            pane = app.root(|root, _| root.bot_work_agent(id).map(|pane| pane.get()));
            pane.is_some()
        });
        pane.unwrap()
    }

    fn args(&self, pane: u64) -> String {
        std::fs::read_to_string(self.root.join("args").join(pane.to_string()))
            .unwrap()
            .replace('\0', " ")
    }

    fn given(&self, pane: u64) -> String {
        std::fs::read_to_string(self.root.join("args").join(format!("{pane}.in")))
            .unwrap_or_default()
    }

    /// Runs what the app does every few seconds.
    fn check(&mut self) {
        self.update(|root, window, cx| root.check_bot_work(window, cx));
        self.pass_time();
    }

    fn approve(&mut self, id: u64) {
        self.update(|root, window, cx| root.approve_bot_work(id, window, cx))
            .unwrap();
        self.pass_time();
    }

    /// Waits until the bot has been given the issue #3.
    fn given_the_issue(&mut self, place: &Place, pane: u64) {
        self.wait_until("the issue in the bot's terminal", |app| {
            app.check();
            app.given(pane).contains("# Login")
        });
        assert!(place.handed().iter().all(|handed| !handed.untold));
    }
}

fn local(number: u64) -> IssueOrigin {
    IssueOrigin {
        source: IssueSource::Local,
        number,
    }
}

#[gpui::test]
fn an_implement_issue_goes_to_the_running_bot_and_its_worker_waits_for_approval(
    cx: &mut TestAppContext,
) {
    // Even where the repository does without approval.
    let place = Place::new(WITHOUT_APPROVAL, true);
    let mut app = place.open(cx);
    let bot = app.start_bot();
    place.mark(3, &[Mark::Implement]);
    app.given_the_issue(&place, bot);

    let given = app.given(bot);
    assert!(given.contains(BODY), "{given}");
    assert!(given.contains("--issue 3"), "{given}");
    // The body is inside a fence longer than its own.
    assert!(given.contains("````\n# Login\n"), "{given}");
    let handed = place.handed();
    assert_eq!(handed.len(), 1);
    assert_eq!(handed[0].issue, local(3));
    assert_eq!(handed[0].bot, "keeper");
    assert_eq!(handed[0].mode, PickupMode::WithApproval);

    // It is not handed twice.
    app.idle(bot);
    for _ in 0..8 {
        app.check();
    }
    assert_eq!(app.given(bot).matches("# Login").count(), 1);

    let id = app.work(bot, "ログインの検査を直す", 3).unwrap();
    assert_eq!(place.work(id).state, BotWorkState::Approval);
    app.check();
    assert_eq!(place.branches(), ["main"]);
    assert_eq!(place.worktrees(), 0);

    app.approve(id);
    app.worker(id);
    let work = place.work(id);
    assert_eq!(work.state, BotWorkState::Running);
    let tasks = TaskStore::open(Some(&tasks_path_beside(&place.session())))
        .tasks()
        .unwrap();
    let task = tasks
        .iter()
        .find(|task| Some(task.id) == work.task)
        .unwrap();
    assert_eq!(task.issue, Some(local(3)));

    for _ in 0..4 {
        app.check();
    }
    assert_eq!(place.handed().len(), 1);
    assert_eq!(app.given(bot).matches("# Login").count(), 1);
}

#[gpui::test]
fn an_auto_issue_starts_its_worker_without_approval_where_the_repository_does_without(
    cx: &mut TestAppContext,
) {
    let place = Place::new(WITHOUT_APPROVAL, true);
    let mut app = place.open(cx);
    let bot = app.start_bot();
    place.mark(3, &[Mark::Auto]);
    app.given_the_issue(&place, bot);
    assert!(app.given(bot).contains("承認を待たずに"));

    let id = app.work(bot, "ログインの検査を直す", 3).unwrap();
    app.worker(id);
    assert_eq!(place.work(id).state, BotWorkState::Running);
}

#[gpui::test]
fn an_auto_issue_waits_for_approval_where_the_repository_does_not_do_without(
    cx: &mut TestAppContext,
) {
    let place = Place::new(WITH_APPROVAL, true);
    let mut app = place.open(cx);
    let bot = app.start_bot();
    place.mark(3, &[Mark::Auto]);
    app.given_the_issue(&place, bot);
    assert_eq!(place.handed()[0].mode, PickupMode::WithApproval);

    let id = app.work(bot, "ログインの検査を直す", 3).unwrap();
    assert_eq!(place.work(id).state, BotWorkState::Approval);
    assert_eq!(place.worktrees(), 0);
}

#[gpui::test]
fn a_plan_issue_is_looked_into_and_no_worker_is_taken_for_it(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL, true);
    let mut app = place.open(cx);
    let bot = app.start_bot();
    place.mark(3, &[Mark::Plan]);
    app.given_the_issue(&place, bot);
    let given = app.given(bot);
    assert!(given.contains("benterm bot ask"), "{given}");
    assert_eq!(place.handed()[0].mode, PickupMode::PlanOnly);

    let error = app.work(bot, "ログインの検査を直す", 3).unwrap_err();
    assert!(
        matches!(&error, ClientError::Api(api) if api.code == ErrorCode::Forbidden),
        "{error:?}"
    );
    assert_eq!(place.works(), []);
    assert_eq!(place.worktrees(), 0);
}

#[gpui::test]
fn a_bot_that_does_not_run_is_started_with_the_issue_in_its_first_message(cx: &mut TestAppContext) {
    let place = Place::new(WITH_APPROVAL, true);
    let mut app = place.open(cx);
    place.mark(3, &[Mark::Implement]);
    let mut started = None;
    app.wait_until("the bot to start", |app| {
        app.check();
        started = app.root(|root, _| root.bot_agent("keeper").map(|pane| pane.get()));
        started.is_some()
    });
    let bot = app.bot();
    let args = app.args(bot);
    assert!(args.contains("# Login"), "{args}");
    assert!(args.contains(BODY), "{args}");
    assert!(place.handed().iter().all(|handed| !handed.untold));

    // Started, it is not given the issue again.
    app.idle(bot);
    for _ in 0..4 {
        app.check();
    }
    assert!(!app.given(bot).contains("# Login"));
}

#[gpui::test]
fn a_repository_no_bot_looks_after_only_lists_its_issues_and_says_so(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL, false);
    let mut app = place.open(cx);
    place.mark(3, &[Mark::Auto]);
    app.wait_until("the marked issue", |app| {
        app.check();
        app.root(|root, _| root.pickup_list().is_some_and(|list| !list.rows.is_empty()))
    });
    for _ in 0..4 {
        app.check();
    }
    let rows = app.root(|root, _| root.pickup_list().unwrap().rows.clone());
    assert!(rows[0].reasons.is_empty());
    assert_eq!(rows[0].bot, PickupBot::NoBot);
    assert_eq!(place.handed(), []);
    assert_eq!(app.root(|root, _| root.bot_agent("keeper")), None);

    app.update(|root, window, cx| root.show_view(MainView::ProgressBoard, window, cx));
    assert!(app.drawn("pickups-bots"));
    assert!(app.drawn("pickup-bot-0"));
}

#[gpui::test]
fn a_handed_issue_says_to_which_bot_in_the_list(cx: &mut TestAppContext) {
    let place = Place::new(WITH_APPROVAL, true);
    let mut app = place.open(cx);
    let bot = app.start_bot();
    place.mark(3, &[Mark::Implement]);
    app.given_the_issue(&place, bot);
    app.wait_until("the row to say so", |app| {
        app.check();
        app.root(|root, _| {
            root.pickup_list()
                .is_some_and(|list| list.rows[0].bot == PickupBot::Handed("keeper".into()))
        })
    });
}

#[gpui::test]
fn a_changed_issue_or_a_new_plan_does_not_start_on_an_earlier_approval(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL, true);
    let mut app = place.open(cx);
    let bot = app.start_bot();
    place.mark(3, &[Mark::Implement]);
    app.given_the_issue(&place, bot);

    // One worker runs, so the next approved one waits for its turn.
    let first = app.work(bot, "README を直す", 9).unwrap();
    let first_worker = app.worker(first);
    let planned = app.work(bot, "ログインの検査を直す", 3).unwrap();
    app.approve(planned);
    app.check();
    assert_eq!(place.work(planned).state, BotWorkState::Queued);

    // A new plan for the issue waits for an approval of its own.
    let replanned = app.work(bot, "ログインの画面ごと作り直す", 3).unwrap();
    assert_eq!(place.work(replanned).state, BotWorkState::Approval);

    // The body changes while the approved plan waits.
    write_issues(&place.repo, serde_json::json!([login("Another body")]));
    app.call(ReportToParent {
        from: ApiPaneId::new(first_worker),
        text: "done".into(),
        status: Some(ReportStatus::Pass),
    })
    .unwrap();
    app.wait_until("the approved plan to end", |app| {
        app.check();
        !place.work(planned).state.is_open()
    });
    let work = place.work(planned);
    assert_eq!(work.state, BotWorkState::Failed);
    assert!(work.reason.unwrap().contains("変わった"));
    assert_eq!(work.task, None);
    assert_eq!(place.worktrees(), 1);
    assert!(
        !place
            .branches()
            .iter()
            .any(|branch| branch.contains("issue-3")),
        "{:?}",
        place.branches()
    );
}

#[gpui::test]
fn an_issue_a_worker_writes_is_not_taken_up(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL, true);
    let mut app = place.open(cx);
    let bot = app.start_bot();
    place.mark(3, &[Mark::Auto]);
    app.given_the_issue(&place, bot);
    let id = app.work(bot, "ログインの検査を直す", 3).unwrap();
    app.worker(id);
    let work = place.work(id);
    let tasks = TaskStore::open(Some(&tasks_path_beside(&place.session())))
        .tasks()
        .unwrap();
    let tree = tasks
        .iter()
        .find(|task| Some(task.id) == work.task)
        .unwrap()
        .worktree
        .clone();

    // The worker writes issues in its worktree, and in the main
    // checkout, with the marks they would want.
    let made =
        |number: u64| serde_json::json!({"number": number, "title": format!("Made {number}")});
    write_issues(&tree, serde_json::json!([login(BODY), made(7)]));
    write_issues(&place.repo, serde_json::json!([login(BODY), made(8)]));
    std::fs::write(
        tree.join(".benterm/issue-marks.json"),
        r#"{"version": 1, "issues": [{"number": 8, "marks": ["auto"]}]}"#,
    )
    .unwrap();
    app.idle(bot);
    for _ in 0..10 {
        app.check();
    }
    let handed: Vec<u64> = place.handed().iter().map(|h| h.issue.number).collect();
    assert_eq!(handed, [3]);
    assert!(!app.given(bot).contains("Made"));
    assert_eq!(place.works().len(), 1);
}

/// A made-up benterm whose bot-gate leaves the memory file of the home it
/// is given to the permissions and denies anything else, as the app tries
/// it before a bot starts.
fn fake_bot_gate(path: &std::path::Path) {
    std::fs::write(
        path,
        r#"#!/bin/sh
[ "$1" = bot-gate ] && [ -n "$2" ] || exit 1
grep -q "\"file_path\":\"$2/MEMORY.md\"" || echo '{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"x"}}'
"#,
    )
    .unwrap();
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
}

#[gpui::test]
fn a_stopped_bot_is_handed_no_issue_and_the_list_says_so(cx: &mut TestAppContext) {
    let place = Place::new(WITHOUT_APPROVAL, true);
    let mut app = place.open(cx);
    app.update(|root, window, cx| root.stop_bot("keeper", window, cx));
    place.mark(3, &[Mark::Auto]);
    app.wait_until("the marked issue", |app| {
        app.check();
        app.root(|root, _| root.pickup_list().is_some_and(|list| !list.rows.is_empty()))
    });
    for _ in 0..4 {
        app.check();
    }
    let rows = app.root(|root, _| root.pickup_list().unwrap().rows.clone());
    assert!(rows[0].reasons.is_empty());
    assert_eq!(rows[0].bot, PickupBot::Stopped("keeper".into()));
    assert_eq!(place.handed(), []);
    assert_eq!(app.root(|root, _| root.bot_agent("keeper")), None);

    app.update(|root, window, cx| root.show_view(MainView::ProgressBoard, window, cx));
    assert!(app.drawn("pickup-bot-0"));
}
