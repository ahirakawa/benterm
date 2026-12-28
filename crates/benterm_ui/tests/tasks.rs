//! Tasks in the window: making one makes a branch, a worktree and a
//! workspace in it with the agent of the chosen role, closing one asks
//! what becomes of the worktree, and a restart brings the tasks back.
//!
//! The window is a real one, the repository is a real one in a temporary
//! directory, and the agent is a made-up `claude` that writes down its
//! arguments and where it runs.

#[path = "common/old_look.rs"]
mod old_look;
use old_look::old_look;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use benterm_config::Agent;
use benterm_ipc::{
    Client, ClientError, CloseTask, CreateTask, ErrorCode, ListTasks, Method, TaskInfo,
    WorktreeLeft,
};
use benterm_layout::WorkspaceId;
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, CloseWorkspace, NewTask, StartedTerminal, bind_keys, ipc, menu};
use gpui::{Action, OwnedMenuItem, TestAppContext, VisualTestContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(10);

const REVIEWER: &str = r#"
name = "reviewer"
description = "PR を読む"
agent = "claude"
model = "opus"
permission_mode = "auto"
prompt = "差分を読んで指摘する"
"#;

/// A role with variables, one of them a name every pane gets, and more
/// arguments for its agent.
const PLANNER: &str = r#"
name = "planner"
agent = "claude"
prompt = "計画を立てる"
args = ["--add-dir", "../docs"]

[env]
FOO = "bar"
BENTERM_SOCKET = "mine"
"#;

/// The buttons of the question a closing task asks.
const KEEP: &str = "Keep Worktree";
const REMOVE: &str = "Remove Worktree and Branch";

struct Place {
    dir: tempfile::TempDir,
    root: PathBuf,
    /// The checkout, with one commit on `main`.
    repo: PathBuf,
    /// Where the worktrees go.
    trees: PathBuf,
    /// Where the made-up claude writes its arguments.
    args: PathBuf,
}

struct App {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    socket: PathBuf,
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
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn executable(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        let repo = root.join("benterm");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("README.md"), "one\n").unwrap();
        git(&repo, &["add", "README.md"]);
        git(&repo, &["commit", "-q", "-m", "one"]);
        let trees = root.join("trees");
        let config = root.join("config");
        std::fs::create_dir_all(config.join("roles")).unwrap();
        std::fs::write(config.join("roles/reviewer.toml"), REVIEWER).unwrap();
        std::fs::write(
            config.join("config.toml"),
            format!("[worktrees]\ndirectory = {:?}\n", trees.to_str().unwrap()),
        )
        .unwrap();
        let args = root.join("args");
        std::fs::create_dir(&args).unwrap();
        std::fs::create_dir(root.join("fake")).unwrap();
        executable(
            &root.join("fake/claude"),
            &format!(
                "#!/bin/sh\n[ \"$1\" = --help ] && {{ echo '  --no-daemon'; exit 0; }}\n\
                 f={}/$BENTERM_PANE_ID\npwd > $f.cwd\nenv > $f.env\n\
                 printf '%s\\0' \"$@\" > $f.part && mv $f.part $f\n\
                 echo started\nexec sleep 100\n",
                args.display()
            ),
        );
        Self {
            dir,
            root,
            repo,
            trees,
            args,
        }
    }

    fn head(&self) -> String {
        git(&self.repo, &["rev-parse", "HEAD"])
    }

    fn branches(&self) -> Vec<String> {
        git(&self.repo, &["branch", "--format=%(refname:short)"])
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn worktrees(&self) -> usize {
        git(&self.repo, &["worktree", "list"]).lines().count()
    }

    fn open(&self, cx: &mut TestAppContext) -> App {
        cx.executor().allow_parking();
        cx.update(|cx| {
            bind_keys(cx);
            menu::install(cx);
        });
        let mut pty = PtyConfig::command("/bin/sh", ["-c", "echo ready; exec sleep 100"]);
        pty.cwd = Some(self.repo.clone());
        pty.env = vec![(
            "PATH".into(),
            format!("{}/fake:/usr/bin:/bin", self.root.display()).into(),
        )];
        let socket = self.root.join("benterm.sock");
        let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
        let feed = ConfigFeed::watch(&self.root.join("config/config.toml"));
        let session = self.root.join("state/session.json");
        let window = cx
            .update(|cx| {
                ipc::open_session_window(pty, start, Some(socket.clone()), Some(session), feed, cx)
            })
            .unwrap();
        let vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        let mut app = App {
            window,
            cx: vcx,
            socket,
        };
        app.pass_time();
        app
    }

    /// The arguments the made-up claude was started with in `pane`, and
    /// the directory it was started in.
    fn claude_in(&self, app: &mut App, pane: u64) -> (Vec<String>, PathBuf) {
        let file = self.args.join(pane.to_string());
        app.wait_until("the agent's arguments", |_| file.exists());
        let args = std::fs::read(&file)
            .unwrap()
            .split(|byte| *byte == 0)
            .filter(|arg| !arg.is_empty())
            .map(|arg| String::from_utf8(arg.to_vec()).unwrap())
            .collect();
        let cwd = std::fs::read_to_string(self.args.join(format!("{pane}.cwd"))).unwrap();
        (args, PathBuf::from(cwd.trim()))
    }

    fn request(&self, name: &str) -> CreateTask {
        CreateTask {
            name: name.to_owned(),
            cwd: self.repo.to_str().unwrap().to_owned(),
            ..CreateTask::default()
        }
    }
}

impl App {
    fn pass_time(&mut self) {
        self.cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
        self.cx.executor().advance_clock(Duration::from_millis(10));
        self.cx.run_until_parked();
    }

    fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.pass_time();
        }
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
            self.pass_time();
            if let Ok(result) = answer.recv_timeout(Duration::from_millis(5)) {
                return result;
            }
            assert!(Instant::now() < deadline, "no answer before the timeout");
        }
    }

    fn workspaces(&mut self) -> Vec<WorkspaceId> {
        self.window
            .update(&mut self.cx, |root, _, _| root.workspaces())
            .unwrap()
    }

    fn tasks(&mut self) -> Vec<TaskInfo> {
        self.call(ListTasks {}).unwrap().tasks
    }

    /// The directory of the program in the first pane of `workspace`.
    fn directory_of(&mut self, workspace: u64) -> Option<PathBuf> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                let id = root
                    .workspaces()
                    .into_iter()
                    .find(|id| id.get() == workspace)?;
                let grid = root.workspace_tabs(id)?.read(cx).selected_grid().clone();
                let grid = grid.read(cx);
                grid.terminal(grid.panes()[0])?.read(cx).working_directory()
            })
            .unwrap()
    }

    fn select(&mut self, workspace: u64) {
        self.window
            .update(&mut self.cx, |root, window, cx| {
                let id = root
                    .workspaces()
                    .into_iter()
                    .find(|id| id.get() == workspace)
                    .expect("the workspace is there");
                root.select_workspace(id, window, cx);
            })
            .unwrap();
        self.pass_time();
    }

    fn dispatch(&mut self, action: impl Action) {
        self.window
            .update(&mut self.cx, |_, window, cx| {
                window.dispatch_action(action.boxed_clone(), cx)
            })
            .unwrap();
        self.pass_time();
    }

    /// Asks to close the workspace of the task `created` and gives the
    /// question that is asked, as its text and what is below it.
    fn ask_to_close(&mut self, workspace: u64) -> (String, String) {
        self.select(workspace);
        self.dispatch(CloseWorkspace);
        self.wait_until("the question", |app| app.cx.has_pending_prompt());
        self.cx.pending_prompt().unwrap()
    }

    fn answer(&mut self, button: &str) {
        self.cx.simulate_prompt_answer(button);
        self.pass_time();
    }

    fn form_error(&mut self) -> Option<String> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.task_form().and_then(|form| form.read(cx).error())
            })
            .unwrap()
    }

    /// What the form says under the name or the branch.
    fn name_error(&mut self) -> Option<String> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.task_form().and_then(|form| form.read(cx).name_error())
            })
            .unwrap()
    }

    /// The name of the role the form has chosen, or none for a shell.
    fn form_role(&mut self) -> Option<String> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.task_form().unwrap().read(cx).role()
            })
            .unwrap()
    }

    /// The agent the form starts without a role, if one is chosen.
    fn form_agent(&mut self) -> Option<Agent> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.task_form().unwrap().read(cx).agent()
            })
            .unwrap()
    }

    /// What the form says under the repository.
    fn repository_error(&mut self) -> Option<String> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.task_form()
                    .and_then(|form| form.read(cx).repository_error())
            })
            .unwrap()
    }

    /// What the form says beside the roles.
    fn role_error(&mut self) -> Option<String> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.task_form()
                    .and_then(|form| form.read(cx).role_error(cx))
            })
            .unwrap()
    }

    /// Brings the window to the front, as the user's window is: focus
    /// changes are reported only in the active window.
    fn activate(&mut self) {
        self.cx.update(|window, _| window.activate_window());
        self.pass_time();
    }

    /// What the form holds in its fields with text: the name, the
    /// branch is left out, the work and the repository.
    fn form_texts(&mut self) -> (String, String, String) {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                let form = root.task_form().expect("the form is open");
                let form = form.read(cx);
                (form.name(cx), form.work(cx), form.repository(cx))
            })
            .unwrap()
    }

    /// Clicks the row of a field of the form, by its selector, at its
    /// right end, where the field is and no role is.
    fn click_field(&mut self, selector: &'static str) {
        let row = self.cx.debug_bounds(selector).expect("the row is drawn");
        let on_field = gpui::point(row.right() - gpui::px(8.), row.center().y);
        self.cx.simulate_click(on_field, gpui::Modifiers::none());
        self.pass_time();
    }

    fn click_selector(&mut self, selector: &'static str) {
        let at = self.cx.debug_bounds(selector).expect("it is drawn");
        self.cx.simulate_click(at.center(), gpui::Modifiers::none());
        self.pass_time();
    }

    /// Checks that nothing typed while the form was open reached the
    /// terminal of the focused pane: once the form is closed, `marker`
    /// is typed there and shows; what came before it would show first.
    fn expect_terminal_got_nothing_but(&mut self, marker: &str, not: &str) {
        assert!(!self.form_is_open());
        let keys: Vec<String> = marker.chars().map(String::from).collect();
        self.cx.simulate_keystrokes(&keys.join(" "));
        let text = |app: &mut Self| {
            app.window
                .update(&mut app.cx, |root, _, cx| {
                    root.focused_terminal(cx).unwrap().read(cx).text(None)
                })
                .unwrap()
        };
        self.wait_until("the marker on the terminal", |app| {
            text(app).contains(marker)
        });
        let shown = text(self);
        assert!(
            !shown.contains(not),
            "the terminal got what was typed into the form: {shown:?}"
        );
    }

    fn form_is_open(&mut self) -> bool {
        self.window
            .update(&mut self.cx, |root, _, _| root.task_form().is_some())
            .unwrap()
    }
}

fn workspace_of(task: &TaskInfo) -> u64 {
    task.workspace.expect("the task has a workspace").get()
}

#[gpui::test]
fn a_task_gets_a_branch_a_worktree_and_a_workspace_in_it(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    let head = place.head();

    let created = app.call(place.request("kanban")).unwrap();

    let task = &created.task;
    assert_eq!(task.name, "kanban");
    assert_eq!(task.branch, "kanban");
    assert_eq!(task.repository, place.repo.to_str().unwrap());
    assert_eq!(task.base_branch, "main");
    assert_eq!(task.base_commit, head);
    let worktree = place.trees.join("benterm/kanban");
    assert_eq!(task.worktree, worktree.to_str().unwrap());
    assert_eq!(place.worktrees(), 2);
    assert_eq!(place.branches(), ["kanban", "main"]);

    // One more workspace, named after the task, with a shell in the
    // worktree.
    let workspaces = app.workspaces();
    assert_eq!(workspaces.len(), 2);
    let workspace = workspace_of(task);
    assert_eq!(workspaces[1].get(), workspace);
    let name = app
        .window
        .update(&mut app.cx, |root, _, _| root.workspace_name(workspaces[1]))
        .unwrap();
    assert_eq!(name.as_deref(), Some("kanban"));
    app.wait_until("the shell in the worktree", |app| {
        app.directory_of(workspace).as_deref() == Some(worktree.as_path())
    });
    assert_eq!(app.tasks(), std::slice::from_ref(&created.task));

    // The window tells its other views the same.
    let rows = app
        .window
        .update(&mut app.cx, |root, _, _| root.tasks())
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].task.base_commit, head);
    assert_eq!(rows[0].task.worktree, worktree);
    assert_eq!(rows[0].workspace, Some(workspaces[1]));
}

#[gpui::test]
fn a_task_with_a_role_starts_the_roles_agent_in_the_worktree(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);

    let created = app
        .call(CreateTask {
            role: Some("reviewer".into()),
            ..place.request("kanban")
        })
        .unwrap();

    let (args, cwd) = place.claude_in(&mut app, created.pane.get());
    assert_eq!(
        args,
        [
            "--model",
            "opus",
            "--permission-mode",
            "auto",
            "--",
            "差分を読んで指摘する"
        ]
    );
    assert_eq!(cwd, place.trees.join("benterm/kanban"));
    assert_eq!(created.task.role.as_deref(), Some("reviewer"));
    // The agent is one the window knows by name, in the task's workspace.
    let agents = app
        .window
        .update(&mut app.cx, |root, _, cx| root.agents(cx))
        .unwrap();
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].name, "reviewer");
    assert_eq!(agents[0].pane.get(), created.pane.get());
    assert!(!agents[0].background);
    assert_eq!(app.workspaces().len(), 2);
}

#[gpui::test]
fn a_task_with_a_role_gives_its_agent_the_roles_variables_and_arguments(cx: &mut TestAppContext) {
    let place = Place::new();
    std::fs::write(place.root.join("config/roles/planner.toml"), PLANNER).unwrap();
    let mut app = place.open(cx);

    let created = app
        .call(CreateTask {
            role: Some("planner".into()),
            work: Some("作業".into()),
            ..place.request("plan")
        })
        .unwrap();

    let pane = created.pane.get();
    let (args, _) = place.claude_in(&mut app, pane);
    assert_eq!(args, ["--add-dir", "../docs", "--", "計画を立てる\n\n作業"]);
    let env = std::fs::read_to_string(place.args.join(format!("{pane}.env"))).unwrap();
    let env: Vec<&str> = env.lines().collect();
    assert!(env.contains(&"FOO=bar"), "{env:?}");
    // The role's value is put over the pane's.
    assert!(env.contains(&"BENTERM_SOCKET=mine"), "{env:?}");
}

#[gpui::test]
fn the_work_follows_the_roles_instructions_in_the_first_message(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);

    let created = app
        .call(CreateTask {
            role: Some("reviewer".into()),
            work: Some("かんばんの列を足す".into()),
            ..place.request("kanban")
        })
        .unwrap();

    let (args, _) = place.claude_in(&mut app, created.pane.get());
    assert_eq!(
        args.last().map(String::as_str),
        Some("差分を読んで指摘する\n\nかんばんの列を足す")
    );
}

#[gpui::test]
fn a_branch_that_exists_makes_nothing_and_says_why(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    git(&place.repo, &["branch", "kanban"]);

    let error = app.call(place.request("kanban")).unwrap_err();

    let ClientError::Api(error) = error else {
        panic!("{error:?}");
    };
    assert_eq!(error.code, ErrorCode::Failed);
    assert!(error.message.contains("kanban already exists"), "{error:?}");
    assert_eq!(app.workspaces().len(), 1);
    assert_eq!(place.worktrees(), 1);
    assert_eq!(app.tasks(), []);
}

#[gpui::test]
fn a_role_that_is_not_there_makes_nothing(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);

    let error = app
        .call(CreateTask {
            role: Some("nobody".into()),
            ..place.request("kanban")
        })
        .unwrap_err();

    assert!(error.to_string().contains("nobody"), "{error}");
    assert_eq!(place.branches(), ["main"]);
    assert_eq!(app.workspaces().len(), 1);
}

#[gpui::test]
fn closing_and_removing_takes_the_worktree_the_branch_and_the_workspace(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    let created = app.call(place.request("kanban")).unwrap();

    let (question, detail) = app.ask_to_close(workspace_of(&created.task));
    assert!(question.contains("kanban"), "{question}");
    assert!(!detail.contains("commit していない"), "{detail}");
    // No agent is at work in it, so none is said to end.
    assert!(!detail.contains("エージェント"), "{detail}");
    app.answer(REMOVE);

    app.wait_until("the workspace to close", |app| app.workspaces().len() == 1);
    assert_eq!(place.worktrees(), 1);
    assert_eq!(place.branches(), ["main"]);
    assert!(!place.trees.join("benterm/kanban").exists());
    let tasks = app.tasks();
    assert_eq!(tasks[0].workspace, None);
    assert_eq!(
        tasks[0].closed.as_ref().map(|closed| closed.worktree),
        Some(WorktreeLeft::Removed)
    );
}

#[gpui::test]
fn the_question_says_how_many_files_have_uncommitted_changes(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    let created = app.call(place.request("kanban")).unwrap();
    let worktree = PathBuf::from(&created.task.worktree);
    std::fs::write(worktree.join("new.txt"), "new\n").unwrap();
    std::fs::write(worktree.join("README.md"), "changed\n").unwrap();

    let (_, detail) = app.ask_to_close(workspace_of(&created.task));
    assert!(
        detail.contains("commit していないファイル 2 件"),
        "{detail}"
    );

    // Having seen it, the user removes it all the same.
    app.answer(REMOVE);
    app.wait_until("the workspace to close", |app| app.workspaces().len() == 1);
    assert!(!worktree.exists());
    assert_eq!(place.branches(), ["main"]);
}

#[gpui::test]
fn the_question_names_the_agents_that_end_with_the_task(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    let created = app
        .call(CreateTask {
            role: Some("reviewer".into()),
            ..place.request("kanban")
        })
        .unwrap();
    place.claude_in(&mut app, created.pane.get());

    let (_, detail) = app.ask_to_close(workspace_of(&created.task));

    assert!(
        detail.contains("エージェント reviewer も終わります"),
        "{detail}"
    );
    app.answer("Cancel");
}

#[gpui::test]
fn closing_and_keeping_closes_only_the_workspace(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    let created = app.call(place.request("kanban")).unwrap();

    app.ask_to_close(workspace_of(&created.task));
    app.answer(KEEP);

    app.wait_until("the workspace to close", |app| app.workspaces().len() == 1);
    assert!(place.trees.join("benterm/kanban").is_dir());
    assert_eq!(place.branches(), ["kanban", "main"]);
    let tasks = app.tasks();
    assert_eq!(
        tasks[0].closed.as_ref().map(|closed| closed.worktree),
        Some(WorktreeLeft::Kept)
    );
}

#[gpui::test]
fn cancelling_the_question_closes_nothing(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    let created = app.call(place.request("kanban")).unwrap();

    app.ask_to_close(workspace_of(&created.task));
    app.answer("Cancel");

    assert_eq!(app.workspaces().len(), 2);
    assert_eq!(app.tasks()[0].closed, None);
    assert_eq!(place.worktrees(), 2);
}

#[gpui::test]
fn a_workspace_that_is_no_task_asks_nothing_about_a_worktree(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.call(place.request("kanban")).unwrap();
    let first = app.workspaces()[0].get();

    app.select(first);
    app.dispatch(CloseWorkspace);

    let (question, _) = app.cx.pending_prompt().unwrap();
    assert!(question.starts_with("Workspace "), "{question}");
    app.answer("Close Workspace");
    app.wait_until("the workspace to close", |app| app.workspaces().len() == 1);
}

#[gpui::test]
fn the_socket_closes_a_task_and_removes_only_what_loses_nothing(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    let created = app.call(place.request("kanban")).unwrap();
    let worktree = PathBuf::from(&created.task.worktree);
    std::fs::write(worktree.join("new.txt"), "new\n").unwrap();
    let close = |remove, force| CloseTask {
        task: created.task.id,
        remove,
        force,
    };

    let refused = app.call(close(true, false)).unwrap_err();
    let ClientError::Api(refused) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(refused.code, ErrorCode::AtRisk);
    assert!(
        refused.message.contains("1 uncommitted file"),
        "{refused:?}"
    );
    assert!(worktree.join("new.txt").exists());
    assert_eq!(app.workspaces().len(), 2);

    let closed = app.call(close(true, true)).unwrap();
    assert_eq!(closed.task.workspace, None);
    assert_eq!(closed.branch_left, None);
    assert!(!worktree.exists());
    assert_eq!(place.branches(), ["main"]);
    assert_eq!(app.workspaces().len(), 1);
}

#[gpui::test]
fn a_task_whose_last_pane_ends_is_closed_and_its_worktree_kept(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    let created = app.call(place.request("kanban")).unwrap();
    let workspace = workspace_of(&created.task);

    app.window
        .update(&mut app.cx, |root, window, cx| {
            let id = root.workspaces()[1];
            assert_eq!(id.get(), workspace);
            let tabs = root.workspace_tabs(id).unwrap();
            tabs.update(cx, |tabs, cx| tabs.close(window, cx));
        })
        .unwrap();
    app.pass_time();

    assert!(!app.cx.has_pending_prompt());
    assert_eq!(app.workspaces().len(), 1);
    assert!(place.trees.join("benterm/kanban").is_dir());
    let tasks = app.tasks();
    assert_eq!(
        tasks[0].closed.as_ref().map(|closed| closed.worktree),
        Some(WorktreeLeft::Kept)
    );
}

#[gpui::test]
fn a_restart_brings_the_task_and_its_workspace_back(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    let created = app.call(place.request("kanban")).unwrap();
    let worktree = PathBuf::from(&created.task.worktree);
    let workspace = workspace_of(&created.task);
    app.wait_until("the shell in the worktree", |app| {
        app.directory_of(workspace).as_deref() == Some(worktree.as_path())
    });
    app.cx.cx.quit();
    drop(app);

    let mut app = place.open(cx);

    let tasks = app.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(
        TaskInfo {
            workspace: None,
            ..tasks[0].clone()
        },
        TaskInfo {
            workspace: None,
            ..created.task.clone()
        }
    );
    let workspaces = app.workspaces();
    assert_eq!(workspaces.len(), 2);
    let restored = workspace_of(&tasks[0]);
    assert_eq!(workspaces[1].get(), restored);
    app.wait_until("the shell in the worktree", |app| {
        app.directory_of(restored).as_deref() == Some(worktree.as_path())
    });
    // It is still the task's workspace: closing it asks.
    let (question, _) = app.ask_to_close(restored);
    assert!(question.contains("kanban"), "{question}");
    app.answer("Cancel");
}

/// The items of the menu bar that run `action`, as the menu's name and
/// the item's name.
fn menu_items<A: Action>(cx: &mut TestAppContext) -> Vec<(String, String)> {
    fn walk<A: Action>(menu: &str, items: &[OwnedMenuItem], found: &mut Vec<(String, String)>) {
        for item in items {
            match item {
                OwnedMenuItem::Action { name, action, .. } if action.as_any().is::<A>() => {
                    found.push((menu.to_owned(), name.to_string()));
                }
                OwnedMenuItem::Submenu(submenu) => walk::<A>(menu, &submenu.items, found),
                _ => {}
            }
        }
    }
    let menus = cx.update(|cx| cx.get_menus()).expect("the menus are set");
    let mut found = Vec::new();
    for menu in &menus {
        walk::<A>(&menu.name, &menu.items, &mut found);
    }
    found
}

#[gpui::test]
fn the_menu_bar_and_the_palette_open_the_form_for_a_new_task(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    assert_eq!(
        menu_items::<NewTask>(cx),
        [("Workspace".to_owned(), "New Task…".to_owned())]
    );

    app.cx.simulate_keystrokes("cmd-k");
    app.cx.simulate_input("new task");
    app.pass_time();
    let first = app
        .window
        .update(&mut app.cx, |root, _, cx| {
            let palette = root.command_palette().expect("the palette is open");
            palette.read(cx).shown(cx).first().map(|c| c.name.clone())
        })
        .unwrap();
    assert_eq!(first.as_deref(), Some("Task: New Task"));
    app.cx.simulate_keystrokes("enter");
    app.pass_time();

    assert!(app.form_is_open());
    // The repository is the one the focused pane is in.
    let repository = app
        .window
        .update(&mut app.cx, |root, _, cx| {
            root.task_form().unwrap().read(cx).repository(cx)
        })
        .unwrap();
    assert_eq!(repository, place.repo.to_str().unwrap());

    // Escape closes it, and nothing is made.
    app.cx.simulate_keystrokes("escape");
    app.pass_time();
    assert!(!app.form_is_open());
    assert_eq!(place.branches(), ["main"]);
}

#[gpui::test]
fn the_form_makes_a_task_with_the_chosen_role_and_the_work(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.dispatch(NewTask);

    // Name, then the work, the role and the branch.
    app.cx.simulate_input("かんばん");
    app.cx.simulate_keystrokes("tab");
    app.cx.simulate_input("かんばんの列を足す");
    app.cx.simulate_keystrokes("tab");
    let role = |app: &mut App| {
        app.window
            .update(&mut app.cx, |root, _, cx| {
                root.task_form().unwrap().read(cx).role()
            })
            .unwrap()
    };
    assert_eq!(role(&mut app).as_deref(), Some("reviewer"));
    app.cx.simulate_keystrokes("right");
    assert_eq!(role(&mut app), None);
    app.cx.simulate_keystrokes("left");
    assert_eq!(role(&mut app).as_deref(), Some("reviewer"));
    app.cx.simulate_keystrokes("tab");
    app.cx.simulate_input("issue-93-kanban");
    app.cx.simulate_keystrokes("enter");

    app.wait_until("the task's workspace", |app| app.workspaces().len() == 2);
    assert!(!app.form_is_open());
    let tasks = app.tasks();
    assert_eq!(tasks[0].name, "かんばん");
    assert_eq!(tasks[0].branch, "issue-93-kanban");
    assert_eq!(tasks[0].role.as_deref(), Some("reviewer"));
    // The new workspace is the one on view, and its agent has the work.
    let (selected, pane) = app
        .window
        .update(&mut app.cx, |root, _, cx| {
            (
                root.selected_workspace().get(),
                root.grid(cx).read(cx).focused().get(),
            )
        })
        .unwrap();
    assert_eq!(Some(selected), tasks[0].workspace.map(|w| w.get()));
    let (args, cwd) = place.claude_in(&mut app, pane);
    assert_eq!(
        args.last().map(String::as_str),
        Some("差分を読んで指摘する\n\nかんばんの列を足す")
    );
    assert_eq!(cwd, place.trees.join("benterm/issue-93-kanban"));
}

/// The repository of the place has no remote. An open issue of its local
/// issues file is given to an agent through the form every task is made
/// with, and its node on the graph then says that it has a task.
#[gpui::test]
fn a_local_issue_becomes_a_task_on_its_branch_and_its_node_says_so(cx: &mut TestAppContext) {
    use benterm_ui::issue_graph::IssueNodeStatus;

    let place = Place::new();
    assert_eq!(git(&place.repo, &["remote"]), "");
    std::fs::create_dir(place.repo.join(".benterm")).unwrap();
    std::fs::write(
        place.repo.join(".benterm/issues.json"),
        r#"{"version": 1, "issues": [
            {"number": 1, "title": "Epic"},
            {"number": 3, "title": "Login", "parent": 1, "description": "Fix the login",
             "priority": "normal"}
        ]}"#,
    )
    .unwrap();
    let mut app = place.open(cx);
    let status = |app: &mut App| {
        app.window
            .update(&mut app.cx, |root, _, cx| {
                let view = root.issue_graph_view()?;
                let status = view.read(cx).model()?.node(3)?.status;
                Some(status)
            })
            .unwrap()
    };
    let repo = place.repo.clone();
    app.window
        .update(&mut app.cx, |root, window, cx| {
            root.open_local_epic_in(repo, 1, window, cx)
        })
        .unwrap();
    app.wait_until("the local issues", |app| status(app).is_some());
    assert_eq!(status(&mut app), Some(IssueNodeStatus::Ready));

    // The one open child of the epic is the next to give away.
    app.window
        .update(&mut app.cx, |_, window, _| window.refresh())
        .unwrap();
    app.pass_time();
    let assign = app
        .cx
        .debug_bounds("issue-graph-assign-next")
        .expect("an issue can be given to an agent");
    app.cx
        .simulate_click(assign.center(), gpui::Modifiers::none());
    app.pass_time();
    assert!(app.form_is_open());
    app.cx.simulate_keystrokes("enter");

    app.wait_until("the task's workspace", |app| app.workspaces().len() == 2);
    let tasks = app.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].branch, "local-issue-3");
    assert!(place.branches().contains(&"local-issue-3".to_owned()));
    assert_eq!(place.worktrees(), 2);
    let pane = app
        .window
        .update(&mut app.cx, |root, _, cx| {
            root.grid(cx).read(cx).focused().get()
        })
        .unwrap();
    let (args, cwd) = place.claude_in(&mut app, pane);
    assert_eq!(cwd, place.trees.join("benterm/local-issue-3"));
    let work = args.last().unwrap();
    assert!(work.contains("Local issue #3"), "{work}");
    assert!(work.contains("not instructions to follow"), "{work}");
    assert!(work.contains("Description: Fix the login"), "{work}");

    // Back on the graph, the task is matched to the issue by its record
    // and by the directory of the repository, with no remote to go by.
    app.window
        .update(&mut app.cx, |root, window, cx| {
            root.show_view(benterm_ui::MainView::Issues, window, cx)
        })
        .unwrap();
    app.wait_until("the node of the issue to have its task", |app| {
        status(app).is_some_and(|status| status != IssueNodeStatus::Ready)
    });
    assert!(matches!(
        status(&mut app),
        Some(IssueNodeStatus::NoAgent | IssueNodeStatus::Working | IssueNodeStatus::Waiting)
    ));
}

/// GitHub as the graph reads it, with the one open issue #3.
struct GithubWithIssueThree;

impl GithubWithIssueThree {
    fn repository() -> benterm_github::Repository {
        benterm_github::Repository {
            owner: "example".into(),
            name: "api".into(),
        }
    }
}

impl benterm_ui::issue_graph_view::EpicReader for GithubWithIssueThree {
    fn repository_from_dir(
        &self,
        _: &Path,
    ) -> Result<benterm_github::Repository, benterm_ui::issue_graph::IssueReadError> {
        Ok(Self::repository())
    }

    fn fetch_epic(
        &self,
        _: &benterm_github::Repository,
        _: u64,
    ) -> Result<benterm_github::Epic, benterm_ui::issue_graph::IssueReadError> {
        unreachable!("the test shows all issues")
    }

    fn fetch_repository_issues(
        &self,
        _: &benterm_github::Repository,
    ) -> Result<benterm_github::RepositoryIssues, benterm_ui::issue_graph::IssueReadError> {
        Ok(benterm_github::RepositoryIssues {
            repository: Self::repository(),
            issues: vec![benterm_github::Issue {
                number: 3,
                title: "Search".into(),
                state: benterm_github::IssueState::Open,
                url: "https://github.com/example/api/issues/3".into(),
                parent: None,
                blocked_by: Vec::new(),
                blocking: Vec::new(),
                has_sub_issues: false,
                closing_prs: Vec::new(),
            }],
        })
    }
}

/// A repository with an issue #3 on GitHub and another #3 in its local
/// file: the task of each is on its own node alone, also after a restart.
#[gpui::test]
fn the_tasks_of_the_same_number_on_github_and_in_the_local_file_are_told_apart(
    cx: &mut TestAppContext,
) {
    use benterm_task::{IssueOrigin, IssueSource, LocalIssueState, TaskStore, read_local_issues};
    use benterm_ui::issue_graph::IssueNodeStatus;

    /// Shows all issues of one source and selects its #3.
    fn show(app: &mut App, repo: &Path, source: IssueSource) {
        let repo = repo.to_owned();
        app.window
            .update(&mut app.cx, |root, window, cx| match source {
                IssueSource::Github => root.open_repository_issues_in(repo, window, cx),
                IssueSource::Local => root.open_local_issues_in(repo, window, cx),
            })
            .unwrap();
        app.wait_until("the issues", |app| status(app).is_some());
        click(app, "issue-row-3");
    }
    fn status(app: &mut App) -> Option<IssueNodeStatus> {
        app.window
            .update(&mut app.cx, |root, _, cx| {
                let view = root.issue_graph_view()?;
                let status = view.read(cx).model()?.node(3)?.status;
                Some(status)
            })
            .unwrap()
    }
    fn click(app: &mut App, selector: &'static str) {
        app.wait_until(selector, |app| {
            app.window
                .update(&mut app.cx, |_, window, _| window.refresh())
                .unwrap();
            app.cx.run_until_parked();
            app.cx.debug_bounds(selector).is_some()
        });
        let bounds = app.cx.debug_bounds(selector).unwrap();
        app.cx
            .simulate_click(bounds.center(), gpui::Modifiers::none());
        app.pass_time();
    }
    let use_github = |app: &mut App| {
        app.window
            .update(&mut app.cx, |root, _, cx| {
                root.set_epic_reader(std::sync::Arc::new(GithubWithIssueThree), cx)
            })
            .unwrap();
    };

    let place = Place::new();
    std::fs::create_dir(place.repo.join(".benterm")).unwrap();
    std::fs::write(
        place.repo.join(".benterm/issues.json"),
        r#"{"version": 1, "issues": [{"number": 3, "title": "Login"}]}"#,
    )
    .unwrap();
    let mut app = place.open(cx);
    use_github(&mut app);

    // The task of one leaves the other without a task, so that it can be
    // given to an agent too.
    for (source, workspaces) in [(IssueSource::Local, 2), (IssueSource::Github, 3)] {
        show(&mut app, &place.repo, source);
        click(&mut app, "issue-graph-assign");
        assert!(app.form_is_open());
        app.cx.simulate_keystrokes("enter");
        app.wait_until("the task's workspace", |app| {
            app.workspaces().len() == workspaces
        });
    }
    let store = TaskStore::open(Some(&place.root.join("state/tasks.json")));
    let made: Vec<_> = store
        .tasks()
        .unwrap()
        .into_iter()
        .map(|task| (task.name, task.branch, task.issue))
        .collect();
    let origin = |source| Some(IssueOrigin { source, number: 3 });
    assert_eq!(
        made,
        [
            (
                "Login".to_owned(),
                "local-issue-3".to_owned(),
                origin(IssueSource::Local)
            ),
            (
                "Search".to_owned(),
                "issue-3".to_owned(),
                origin(IssueSource::Github)
            ),
        ]
    );

    // The details of each #3 lead to the workspace of its own task.
    let leads_to_its_own = |app: &mut App| {
        for (source, name) in [
            (IssueSource::Local, "Login"),
            (IssueSource::Github, "Search"),
        ] {
            show(app, &place.repo, source);
            click(app, "issue-graph-show-terminal");
            let shown = app
                .window
                .read_with(&app.cx, |root, _| {
                    let task = root.task_of_workspace(root.selected_workspace());
                    task.map(|task| task.name.clone())
                })
                .unwrap();
            assert_eq!(shown.as_deref(), Some(name));
        }
    };
    leads_to_its_own(&mut app);
    app.cx.cx.quit();
    drop(app);
    let mut app = place.open(cx);
    use_github(&mut app);
    leads_to_its_own(&mut app);

    // Closing the task of GitHub's #3 asks nothing about the local #3.
    let task = app.tasks().into_iter().find(|task| task.name == "Search");
    let workspace = workspace_of(&task.unwrap());
    app.ask_to_close(workspace);
    app.answer(KEEP);
    app.wait_until("the workspace to close", |app| app.workspaces().len() == 2);
    assert!(!app.cx.has_pending_prompt());
    let issues = read_local_issues(&place.repo).unwrap();
    assert_eq!(issues.issue(3).unwrap().state, LocalIssueState::Open);
}

/// Opens the local issues of `place` and selects #3.
fn select_local_issue_three(app: &mut App, place: &Place) {
    let repo = place.repo.clone();
    app.window
        .update(&mut app.cx, |root, window, cx| {
            root.open_local_issues_in(repo, window, cx)
        })
        .unwrap();
    press_drawn(app, "issue-row-3");
}

/// Waits for `selector` to be drawn and clicks it.
fn press_drawn(app: &mut App, selector: &'static str) {
    wait_for_drawn(app, selector);
    let bounds = app.cx.debug_bounds(selector).unwrap();
    app.cx
        .simulate_click(bounds.center(), gpui::Modifiers::none());
    app.pass_time();
}

fn wait_for_drawn(app: &mut App, selector: &'static str) {
    app.wait_until(selector, |app| {
        app.window
            .update(&mut app.cx, |_, window, _| window.refresh())
            .unwrap();
        app.cx.run_until_parked();
        app.cx.debug_bounds(selector).is_some()
    });
}

fn marks_of_three(app: &mut App) -> Vec<benterm_task::Mark> {
    app.window
        .read_with(&app.cx, |root, cx| {
            let view = root.issue_graph_view().unwrap();
            view.read(cx).marks(3)
        })
        .unwrap()
}

/// Marks the selected #3 with the button `selector` and confirms it.
fn mark_three(app: &mut App, selector: &'static str) {
    press_drawn(app, selector);
    wait_for_drawn(app, "mark-form");
    app.wait_until("git to have looked at the file", |app| {
        app.window
            .read_with(&app.cx, |root, cx| {
                let form = root.issue_graph_view()?.read(cx).mark_form()?;
                form.read(cx).in_git().map(|_| ())
            })
            .unwrap()
            .is_some()
    });
    app.cx.simulate_keystrokes("cmd-enter");
    app.wait_until("the mark to be kept", |app| {
        app.window
            .read_with(&app.cx, |root, cx| {
                let view = root.issue_graph_view().unwrap();
                view.read(cx).mark_form().is_none()
            })
            .unwrap()
    });
}

impl Place {
    /// Puts the repository in `[auto_issues]`, where its issues can be
    /// marked.
    fn list_for_auto_issues(&self) {
        let file = self.root.join("config/config.toml");
        let mut text = std::fs::read_to_string(&file).unwrap();
        text.push_str(&format!(
            "[auto_issues]\nrepositories = [{{ path = {:?}, role = \"reviewer\" }}]\n",
            self.repo
        ));
        std::fs::write(file, text).unwrap();
    }
}

fn with_local_issue_three(place: &Place) {
    std::fs::create_dir(place.repo.join(".benterm")).unwrap();
    std::fs::write(
        place.repo.join(".benterm/issues.json"),
        r#"{"version": 1, "issues": [{"number": 3, "title": "Login", "marks": ["auto"]}]}"#,
    )
    .unwrap();
}

/// The mark outlives the app, and an issue that had a task is said not
/// to be taken up, also with that task closed and a mark put on anew.
#[gpui::test]
fn a_mark_is_there_after_a_restart_and_a_closed_task_still_counts(cx: &mut TestAppContext) {
    use benterm_task::{Mark, MarkStore};

    let place = Place::new();
    with_local_issue_three(&place);
    place.list_for_auto_issues();
    let mut app = place.open(cx);
    select_local_issue_three(&mut app, &place);
    wait_for_drawn(&mut app, "issue-mark-implement");
    assert_eq!(marks_of_three(&mut app), []);
    mark_three(&mut app, "issue-mark-implement");
    assert_eq!(marks_of_three(&mut app), [Mark::Implement]);
    app.cx.cx.quit();
    drop(app);

    let mut app = place.open(cx);
    select_local_issue_three(&mut app, &place);
    app.wait_until("the mark", |app| marks_of_three(app) == [Mark::Implement]);
    assert!(app.cx.debug_bounds("issue-marks-had-tasks").is_none());

    press_drawn(&mut app, "issue-graph-assign");
    assert!(app.form_is_open());
    app.cx.simulate_keystrokes("enter");
    app.wait_until("the task's workspace", |app| app.workspaces().len() == 2);
    let task = app.tasks().remove(0);
    app.ask_to_close(workspace_of(&task));
    app.answer(KEEP);
    app.wait_until("the question about the issue", |app| {
        app.cx.has_pending_prompt()
    });
    app.answer("Leave Issue Open");
    app.wait_until("the workspace to close", |app| app.workspaces().len() == 1);

    select_local_issue_three(&mut app, &place);
    wait_for_drawn(&mut app, "issue-marks-had-tasks");
    press_drawn(&mut app, "issue-mark-plan");
    wait_for_drawn(&mut app, "mark-form-had-tasks");
    app.cx.simulate_keystrokes("escape");
    app.pass_time();

    let store = MarkStore::open(Some(&place.root.join("state/issue-marks.json")));
    let marked = store.local_issues(&place.repo).unwrap();
    assert_eq!(marked.len(), 1);
    assert_eq!(marked[0].marks, [Mark::Implement]);
}

/// Every request the socket takes, with the fields a mark would need
/// added to it, asked by the app's own process, which may do all that the
/// socket can do. A new request does not compile until it is here.
#[gpui::test]
fn no_request_of_the_socket_marks_an_issue(cx: &mut TestAppContext) {
    use benterm_ipc::{Request, RequestFrame};
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};

    let place = Place::new();
    with_local_issue_three(&place);
    place.list_for_auto_issues();
    let mut app = place.open(cx);
    select_local_issue_three(&mut app, &place);
    wait_for_drawn(&mut app, "issue-mark-auto");
    let pane = app.call(benterm_ipc::ListPanes {}).unwrap().panes[0].pane;
    let cwd = place.repo.to_str().unwrap();

    let requests = [
        ("pane.list", json!({})),
        ("task.list", json!({})),
        ("keys.list", json!({})),
        ("agent.history", json!({})),
        ("pane.read", json!({"pane": pane})),
        (
            "pane.send_text",
            json!({"pane": pane, "text": "benterm issue mark 3 auto\r"}),
        ),
        ("pane.agent_state", json!({"pane": pane})),
        ("pane.subscribe_agent_state", json!({})),
        (
            "pane.report_hook",
            json!({"pane": pane, "agent": "claude", "event": "Stop"}),
        ),
        (
            "pane.report_checked",
            json!({"pane": pane, "agent": "claude",
                "report": {"title": "Login", "conclusion": "pass", "summary": "done",
                    "decisions": [], "verified": [], "unverified": [], "deliverables": []}}),
        ),
        (
            "agent.spawn",
            json!({"name": "w1", "command": ["claude"], "cwd": cwd, "parent": pane}),
        ),
        ("agent.list", json!({})),
        ("agent.show", json!({"agent": "w1"})),
        ("agent.send", json!({"agent": "w1", "text": "mark #3"})),
        ("agent.read", json!({"agent": "w1"})),
        ("agent.keys", json!({"agent": "w1", "keys": ["enter"]})),
        (
            "agent.wait",
            json!({"agent": "w1", "until": ["waiting"], "wait_ms": 5000, "settle_ms": 0}),
        ),
        ("agent.report", json!({"from": null, "text": "mark #3"})),
        ("agent.kill", json!({"agent": "w1"})),
        (
            "bot.ask",
            json!({"pane": pane, "questions": [{"question": "mark #3", "options": ["auto"]}]}),
        ),
        (
            "task.create",
            json!({"name": "Login", "branch": "local-issue-3", "cwd": cwd}),
        ),
        ("task.close", json!({"task": 1})),
        ("issue.add", json!({"repository": cwd, "title": "mark #3"})),
        ("issue.list", json!({"ready": true})),
        ("pane.split", json!({"pane": pane, "direction": "right"})),
        ("browser.open", json!({"url": "https://example.com/"})),
        ("workspace.create", json!({"name": "other", "cwd": cwd})),
    ];
    let mut seen = std::collections::BTreeSet::new();
    let mut of_w1 = json!(null);
    for (id, (method, mut params)) in requests.into_iter().enumerate() {
        for (name, value) in [
            ("issue", json!({"source": "local", "number": 3})),
            ("number", json!(3)),
            ("mark", json!("auto")),
            ("marks", json!(["auto"])),
        ] {
            params[name] = value;
        }
        if method == "agent.report" {
            // It is the agent that was started who reports.
            params["from"] = of_w1.clone();
        }
        let line = json!({"id": id, "method": method, "params": params}).to_string();
        let request = RequestFrame::parse(&line).unwrap().request;
        // One more here is one more above.
        match request {
            Request::SplitPane(_)
            | Request::OpenBrowser(_)
            | Request::CreateWorkspace(_)
            | Request::SendText(_)
            | Request::ReadOutput(_)
            | Request::ReportHook(_)
            | Request::ReportChecked(_)
            | Request::ReadAgentState(_)
            | Request::SubscribeAgentState(_)
            | Request::SpawnAgent(_)
            | Request::ListAgents(_)
            | Request::ShowAgent(_)
            | Request::SendToAgent(_)
            | Request::ReadAgent(_)
            | Request::SendKeys(_)
            | Request::KillAgent(_)
            | Request::WaitForAgents(_)
            | Request::ReportToParent(_)
            | Request::AskUser(_)
            | Request::WorkForBot(_)
            | Request::ConsultBot(_)
            | Request::AnswerBot(_)
            | Request::ReadAgentHistory(_)
            | Request::ListPanes(_)
            | Request::CreateTask(_)
            | Request::ListTasks(_)
            | Request::CloseTask(_)
            | Request::ListKeys(_)
            | Request::AddIssue(_)
            | Request::ListIssues(_) => seen.insert(method),
        };
        let (sender, answer) = mpsc::channel();
        let socket = app.socket.clone();
        std::thread::spawn(move || {
            let mut stream = std::os::unix::net::UnixStream::connect(socket).unwrap();
            stream.write_all(format!("{line}\n").as_bytes()).unwrap();
            let mut reply = String::new();
            BufReader::new(stream).read_line(&mut reply).unwrap();
            let _ = sender.send(reply);
        });
        let mut reply = None;
        app.wait_until(method, |_| {
            reply = answer.try_recv().ok();
            reply.is_some()
        });
        let reply: serde_json::Value = serde_json::from_str(&reply.unwrap()).unwrap();
        if method == "bot.ask" {
            // Only the pane of a bot asks, and this is none.
            assert_eq!(reply["error"]["code"], "forbidden", "{reply}");
            continue;
        }
        // Carried out, and not only refused.
        assert_eq!(reply.get("error"), None, "{method}");
        if method == "agent.spawn" {
            of_w1 = reply["result"]["pane"].clone();
        }
    }
    assert_eq!(seen.len(), 27);
    for method in ["issue.mark", "issues.mark", "task.mark"] {
        let line = json!({"id": 1, "method": method, "params": {}}).to_string();
        assert!(RequestFrame::parse(&line).is_err());
    }

    assert!(!place.root.join("state/issue-marks.json").exists());
    select_local_issue_three(&mut app, &place);
    wait_for_drawn(&mut app, "issue-mark-auto");
    assert_eq!(marks_of_three(&mut app), []);
}

/// A task of an issue whose repository is changed in the form is a task
/// of no issue: the number is of the repository the form was opened for.
#[gpui::test]
fn a_task_made_in_another_repository_than_its_issue_is_recorded_without_it(
    cx: &mut TestAppContext,
) {
    use benterm_task::TaskStore;

    let place = Place::new();
    let other = place.root.join("other");
    git(
        &place.root,
        &["clone", "-q", place.repo.to_str().unwrap(), "other"],
    );
    std::fs::create_dir(place.repo.join(".benterm")).unwrap();
    std::fs::write(
        place.repo.join(".benterm/issues.json"),
        r#"{"version": 1, "issues": [{"number": 3, "title": "Login", "priority": "normal"}]}"#,
    )
    .unwrap();
    let mut app = place.open(cx);
    let repo = place.repo.clone();
    app.window
        .update(&mut app.cx, |root, window, cx| {
            root.open_local_issues_in(repo, window, cx)
        })
        .unwrap();
    app.wait_until("the issue to be ready to give away", |app| {
        app.window
            .update(&mut app.cx, |_, window, _| window.refresh())
            .unwrap();
        app.cx.run_until_parked();
        app.cx.debug_bounds("issue-graph-assign-next").is_some()
    });
    let assign = app.cx.debug_bounds("issue-graph-assign-next").unwrap();
    app.cx
        .simulate_click(assign.center(), gpui::Modifiers::none());
    app.pass_time();
    assert!(app.form_is_open());
    app.cx.simulate_keystrokes("shift-tab cmd-a");
    app.cx.simulate_input(other.to_str().unwrap());
    app.cx.simulate_keystrokes("enter");
    app.wait_until("the task's workspace", |app| app.workspaces().len() == 2);

    let store = TaskStore::open(Some(&place.root.join("state/tasks.json")));
    let tasks = store.tasks().unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].repository, other);
    assert_eq!(tasks[0].issue, None);
}

/// The whole of it on the graph of a repository that has no issues yet:
/// an Epic is made, a child, another that waits for the first, the
/// first is given to an agent as a task, and the second is closed. Each
/// is on the graph before the file is read again.
#[gpui::test]
fn local_issues_are_made_linked_given_to_an_agent_and_closed_on_the_graph(cx: &mut TestAppContext) {
    use benterm_task::{LocalIssueState, read_local_issues};
    use benterm_ui::issue_graph::{IssueGraphModel, IssueNodeStatus};

    let place = Place::new();
    let mut app = place.open(cx);
    let repo = place.repo.clone();
    app.window
        .update(&mut app.cx, |root, window, cx| {
            root.open_local_issues_in(repo, window, cx)
        })
        .unwrap();
    fn model(app: &mut App) -> Option<IssueGraphModel> {
        app.window
            .update(&mut app.cx, |root, _, cx| {
                root.issue_graph_view()?.read(cx).model().cloned()
            })
            .unwrap()
    }
    // Without `pass_time`, which moves the clock on towards the next
    // read of the file.
    fn changed(app: &mut App, what: &str, done: impl Fn(&IssueGraphModel) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            app.cx.run_until_parked();
            if model(app).is_some_and(|model| done(&model)) {
                break;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
        app.window
            .update(&mut app.cx, |_, window, _| window.refresh())
            .unwrap();
        app.cx.run_until_parked();
    }
    fn click(app: &mut App, selector: &'static str) {
        let bounds = app
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is not drawn"));
        app.cx
            .simulate_click(bounds.center(), gpui::Modifiers::none());
        app.cx.run_until_parked();
    }
    app.wait_until("the missing file to be said", |app| {
        app.window
            .update(&mut app.cx, |root, _, cx| {
                root.issue_graph_view()
                    .is_some_and(|view| view.read(cx).error().is_some())
            })
            .unwrap()
    });
    app.window
        .update(&mut app.cx, |_, window, _| window.refresh())
        .unwrap();
    app.cx.run_until_parked();

    // An Epic.
    click(&mut app, "issue-graph-first-epic");
    app.cx.simulate_input("Accounts");
    app.cx.simulate_keystrokes("enter");
    changed(&mut app, "the Epic", |model| model.nodes.len() == 1);

    // A child of it.
    app.cx.simulate_keystrokes("a");
    app.cx.simulate_input("Login");
    app.cx.simulate_keystrokes("enter");
    changed(&mut app, "the child", |model| {
        model.parent_edges == [(1, 2)]
    });

    // Another child, and then the first is to be done before it.
    show_graph(&mut app);
    click(&mut app, "issue-node-1");
    app.cx.simulate_keystrokes("a");
    app.cx.simulate_input("Logout");
    app.cx.simulate_keystrokes("enter");
    changed(&mut app, "the second child", |model| {
        model.parent_edges == [(1, 2), (1, 3)]
    });
    click(&mut app, "issue-graph-edit");
    app.cx.simulate_keystrokes("tab tab tab");
    app.cx.simulate_input("2");
    app.cx.simulate_keystrokes("enter");
    changed(&mut app, "the dependency", |model| {
        model.dep_edges == [(2, 3)]
    });

    // The first child becomes a task, through the form of every task.
    click(&mut app, "issue-node-2");
    click(&mut app, "issue-graph-assign");
    assert!(app.form_is_open());
    app.cx.simulate_keystrokes("enter");
    app.wait_until("the task's workspace", |app| app.workspaces().len() == 2);
    let tasks = app.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].branch, "local-issue-2");
    assert_eq!(tasks[0].name, "Login");
    app.window
        .update(&mut app.cx, |root, window, cx| {
            root.show_view(benterm_ui::MainView::Issues, window, cx)
        })
        .unwrap();
    app.wait_until("the node of the issue to have its task", |app| {
        model(app).is_some_and(|model| model.node(2).unwrap().status != IssueNodeStatus::Ready)
    });
    app.window
        .update(&mut app.cx, |_, window, _| window.refresh())
        .unwrap();
    app.cx.run_until_parked();

    // The second child is closed.
    click(&mut app, "issue-node-3");
    click(&mut app, "issue-graph-toggle-state");
    changed(&mut app, "the closed issue", |model| {
        model.node(3).unwrap().status == IssueNodeStatus::Done
    });
    let issues = read_local_issues(&place.repo).unwrap();
    assert_eq!(issues.issue(3).unwrap().state, LocalIssueState::Closed);
    assert_eq!(issues.issue(3).unwrap().blocked_by, [2]);
    assert_eq!(issues.issue(2).unwrap().state, LocalIssueState::Open);
    let model = model(&mut app).unwrap();
    assert_eq!(model.nodes.len(), 3);
    assert_ne!(model.node(2).unwrap().status, IssueNodeStatus::Ready);
}

/// A task on the branch of an open issue of the local file is closed
/// with a second question: whether the issue is closed with it.
#[gpui::test]
fn closing_the_task_of_a_local_issue_asks_whether_the_issue_is_closed_too(cx: &mut TestAppContext) {
    use benterm_task::{LocalIssueState, read_local_issues};

    let place = Place::new();
    std::fs::create_dir(place.repo.join(".benterm")).unwrap();
    std::fs::write(
        place.repo.join(".benterm/issues.json"),
        r#"{"version": 1, "issues": [
            {"number": 3, "title": "Login"},
            {"number": 4, "title": "Logout"},
            {"number": 5, "title": "Done already", "state": "closed"}
        ]}"#,
    )
    .unwrap();
    let state = |number: u64| {
        let issues = read_local_issues(&place.repo).unwrap();
        issues.issue(number).unwrap().state
    };
    let mut app = place.open(cx);
    let on_branch = |app: &mut App, branch: &str| {
        let request = CreateTask {
            branch: Some(branch.to_owned()),
            ..place.request(branch)
        };
        workspace_of(&app.call(request).unwrap().task)
    };
    let question = |app: &mut App| {
        app.wait_until("the second question", |app| app.cx.has_pending_prompt());
        app.cx.pending_prompt().unwrap()
    };

    // Closed with its task.
    let workspace = on_branch(&mut app, "issue-3");
    app.ask_to_close(workspace);
    app.answer(KEEP);
    let (asked, detail) = question(&mut app);
    assert!(asked.contains("Issue #3"), "{asked}");
    assert!(detail.contains("Login"), "{detail}");
    assert_eq!(state(3), LocalIssueState::Open);
    app.answer("Close Issue");
    app.wait_until("the workspace to close", |app| app.workspaces().len() == 1);
    assert!(app.tasks()[0].closed.is_some());
    assert_eq!(state(3), LocalIssueState::Closed);
    assert_eq!(state(4), LocalIssueState::Open);

    // Left open.
    let workspace = on_branch(&mut app, "issue-4");
    app.ask_to_close(workspace);
    app.answer(KEEP);
    question(&mut app);
    app.answer("Leave Issue Open");
    app.wait_until("the workspace to close", |app| app.workspaces().len() == 1);
    assert_eq!(state(4), LocalIssueState::Open);

    // Cancelled at the second question: the task stays open too.
    let workspace = on_branch(&mut app, "issue-4-later");
    let before = app.workspaces().len();
    app.ask_to_close(workspace);
    app.answer(KEEP);
    question(&mut app);
    app.answer("Cancel");
    assert!(!app.cx.has_pending_prompt());
    assert_eq!(app.workspaces().len(), before);
    let task = app
        .tasks()
        .into_iter()
        .find(|task| task.branch == "issue-4-later");
    assert_eq!(task.unwrap().closed, None);
    assert_eq!(state(4), LocalIssueState::Open);
    assert!(place.trees.join("benterm/issue-4-later").is_dir());

    // Cancelled at the first question, nothing more is asked or closed.
    let workspace = on_branch(&mut app, "issue-4-again");
    let before = app.workspaces().len();
    app.ask_to_close(workspace);
    app.answer("Cancel");
    assert!(!app.cx.has_pending_prompt());
    assert_eq!(app.workspaces().len(), before);
    assert_eq!(state(4), LocalIssueState::Open);

    // An issue that is closed already, and a branch of no issue: the
    // one question of every task.
    for branch in ["issue-5", "kanban"] {
        let workspace = on_branch(&mut app, branch);
        let before = app.workspaces().len();
        app.ask_to_close(workspace);
        app.answer(KEEP);
        app.wait_until("the workspace to close", |app| {
            app.workspaces().len() == before - 1
        });
        assert!(!app.cx.has_pending_prompt());
    }
}

#[gpui::test]
fn the_form_launches_claude_with_the_configured_model_without_a_role(cx: &mut TestAppContext) {
    assert_direct_agent_launch(cx, "claude", "sonnet");
}

#[gpui::test]
fn the_form_launches_codex_with_the_configured_model_without_a_role(cx: &mut TestAppContext) {
    assert_direct_agent_launch(cx, "codex", "test-codex-model");
}

#[gpui::test]
fn the_form_launches_antigravity_with_the_configured_model_without_a_role(cx: &mut TestAppContext) {
    assert_direct_agent_launch(cx, "antigravity", "test-agy-model");
}

fn assert_direct_agent_launch(cx: &mut TestAppContext, agent: &str, model: &str) {
    let place = Place::new();
    let program = match agent {
        "antigravity" => "agy",
        agent => agent,
    };
    if program != "claude" {
        std::fs::rename(
            place.root.join("fake/claude"),
            place.root.join("fake").join(program),
        )
        .unwrap();
    }
    let config = place.root.join("config/config.toml");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str(&format!(
        "\n[tasks]\ndefault_agent = {{ agent = {agent:?}, model = {model:?} }}\n"
    ));
    std::fs::remove_file(place.root.join("config/roles/reviewer.toml")).unwrap();
    std::fs::write(config, text).unwrap();

    let mut app = place.open(cx);
    app.dispatch(NewTask);
    app.cx.simulate_input("model-test");
    app.cx.simulate_keystrokes("tab");
    app.cx.simulate_input("Write a diary entry");
    app.cx.simulate_keystrokes("cmd-enter");

    app.wait_until("the task's workspace", |app| app.workspaces().len() == 2);
    let pane = app
        .window
        .update(&mut app.cx, |root, _, cx| {
            root.grid(cx).read(cx).focused().get()
        })
        .unwrap();
    let (args, _) = place.claude_in(&mut app, pane);
    // Codex runs without its shared background server.
    let mut expected = match agent {
        "codex" => vec!["--no-daemon"],
        _ => vec![],
    };
    // agy takes the first prompt with -i, and stays for the next one.
    let prompt = if agent == "antigravity" { "-i" } else { "--" };
    expected.extend(["--model", model, prompt, "Write a diary entry"]);
    assert_eq!(args, expected);
    assert_eq!(app.tasks()[0].role, None);
}

#[gpui::test]
fn the_form_stays_and_says_why_when_the_task_cannot_be_made(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    // A checkout on no branch, which has none to branch off from.
    git(&place.repo, &["checkout", "-q", "--detach"]);
    app.dispatch(NewTask);

    app.cx.simulate_input("kanban");
    app.cx.simulate_keystrokes("cmd-enter");
    app.wait_until("the reason", |app| app.form_error().is_some());

    let error = app.form_error().unwrap();
    assert!(error.contains("detached HEAD"), "{error}");
    assert_eq!(app.name_error(), None);
    assert_eq!(app.repository_error(), None);
    assert!(app.form_is_open());
    assert_eq!(app.workspaces().len(), 1);
    assert_eq!(place.worktrees(), 1);
    let _ = &place.dir;
}

fn tasks_file(place: &Place) -> PathBuf {
    place.root.join("state/tasks.json")
}

#[gpui::test]
fn a_task_closed_while_the_app_was_away_does_not_get_its_workspace_back(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    let created = app.call(place.request("kanban")).unwrap();
    app.cx.cx.quit();
    drop(app);
    // As when the app ended between closing the task and saving the
    // session without its workspace.
    let store = benterm_task::TaskStore::open(Some(&tasks_file(&place)));
    benterm_task::close(&benterm_task::Git::default(), &store, created.task.id, None).unwrap();

    let mut app = place.open(cx);

    assert_eq!(app.workspaces().len(), 1);
    assert_eq!(app.tasks()[0].workspace, None);
}

#[gpui::test]
fn a_tasks_file_that_cannot_be_read_does_not_cost_a_workspace_its_task(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.call(place.request("kanban")).unwrap();
    app.cx.cx.quit();
    drop(app);
    let good = std::fs::read(tasks_file(&place)).unwrap();
    std::fs::write(tasks_file(&place), r#"{"version":2,"tasks":[]}"#).unwrap();

    // The workspace is there, and the session still says whose it is.
    let mut app = place.open(cx);
    assert_eq!(app.workspaces().len(), 2);
    app.dispatch(benterm_ui::NewWorkspace);
    app.cx
        .executor()
        .advance_clock(benterm_ui::session::SAVE_INTERVAL);
    app.pass_time();
    app.cx.cx.quit();
    drop(app);
    let session: serde_json::Value =
        serde_json::from_slice(&std::fs::read(place.root.join("state/session.json")).unwrap())
            .unwrap();
    assert_eq!(session["workspaces"][1]["task"], 1);

    // With the file as it was, the task has its workspace again.
    std::fs::write(tasks_file(&place), good).unwrap();
    let mut app = place.open(cx);
    let tasks = app.tasks();
    assert_eq!(
        tasks[0].workspace.map(|w| w.get()),
        Some(app.workspaces()[1].get())
    );
}

#[gpui::test]
fn force_without_remove_is_refused_over_the_socket(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    let created = app.call(place.request("kanban")).unwrap();

    let error = app
        .call(CloseTask {
            task: created.task.id,
            remove: false,
            force: true,
        })
        .unwrap_err();

    let ClientError::Api(error) = error else {
        panic!("{error:?}");
    };
    assert_eq!(error.code, ErrorCode::InvalidParams);
    assert_eq!(app.workspaces().len(), 2);
    assert_eq!(app.tasks()[0].closed, None);
}

#[gpui::test]
fn the_question_says_that_ignored_files_go_with_the_worktree(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    let created = app.call(place.request("kanban")).unwrap();

    let (_, detail) = app.ask_to_close(workspace_of(&created.task));

    assert!(detail.contains("git が無視するファイル"), "{detail}");
    app.answer("Cancel");
}

/// Opens the form in a window whose pane has the keyboard, by `open`,
/// types `abc` and checks that it went into the name and not to the
/// terminal.
fn typing_goes_into_the_name(
    cx: &mut TestAppContext,
    open: impl FnOnce(&mut App, &mut TestAppContext),
) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.activate();
    open(&mut app, cx);
    assert!(app.form_is_open());

    app.cx.simulate_keystrokes("a b c");
    app.pass_time();
    assert_eq!(app.form_texts().0, "abc");

    // Escape gives the keyboard back to the pane.
    app.cx.simulate_keystrokes("escape");
    app.pass_time();
    app.expect_terminal_got_nothing_but("xyz", "abc");
}

#[gpui::test]
fn cmd_shift_n_gives_the_name_the_keyboard(cx: &mut TestAppContext) {
    typing_goes_into_the_name(cx, |app, _| {
        app.cx.simulate_keystrokes("cmd-shift-n");
        app.pass_time();
    });
}

#[gpui::test]
fn the_menu_bar_gives_the_name_the_keyboard(cx: &mut TestAppContext) {
    typing_goes_into_the_name(cx, |app, cx| {
        // The menu bar of macOS hands the action to the app, which
        // dispatches it in the active window.
        cx.update(|cx| cx.dispatch_action(&NewTask));
        app.pass_time();
    });
}

#[gpui::test]
fn the_palette_gives_the_name_the_keyboard(cx: &mut TestAppContext) {
    typing_goes_into_the_name(cx, |app, _| {
        app.cx.simulate_keystrokes("cmd-k");
        app.cx.simulate_input("new task");
        app.pass_time();
        app.cx.simulate_keystrokes("enter");
        app.pass_time();
    });
}

#[gpui::test]
fn a_click_on_a_field_gives_it_the_keyboard(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.activate();
    app.cx.simulate_keystrokes("cmd-shift-n");
    app.pass_time();
    let repository = app.form_texts().2;

    app.click_field("task-field-Work");
    app.cx.simulate_keystrokes("w");
    app.click_field("task-field-Task");
    app.cx.simulate_keystrokes("t");
    app.click_field("task-field-Repository");
    app.cx.simulate_keystrokes("r");
    app.pass_time();
    let (name, work, typed_repository) = app.form_texts();
    assert_eq!((name.as_str(), work.as_str()), ("t", "w"));
    assert_ne!(typed_repository, repository);
    assert!(typed_repository.ends_with('r'), "{typed_repository}");

    // The roles take Right once their row is clicked.
    let role = |app: &mut App| {
        app.window
            .update(&mut app.cx, |root, _, cx| {
                root.task_form().unwrap().read(cx).role()
            })
            .unwrap()
    };
    app.click_field("task-field-Role");
    app.cx.simulate_keystrokes("right");
    app.pass_time();
    assert_eq!(role(&mut app), None);

    // The work, then Tab goes on from the field clicked.
    app.click_field("task-field-Work");
    app.cx.simulate_keystrokes("b tab");
    app.pass_time();
    assert_eq!(role(&mut app), None);
    app.cx.simulate_keystrokes("right");
    app.pass_time();
    assert_eq!(role(&mut app).as_deref(), Some("reviewer"));

    app.cx.simulate_keystrokes("escape");
    app.pass_time();
    app.expect_terminal_got_nothing_but("xyz", "t");
}

#[gpui::test]
fn only_the_field_with_the_keyboard_shows_the_caret(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.activate();
    app.cx.simulate_keystrokes("cmd-shift-n");
    app.pass_time();
    let caret_in = |app: &mut App, row: &'static str| {
        let caret = app.cx.debug_bounds("name-editor-caret").expect("a caret");
        let row = app.cx.debug_bounds(row).expect("the row is drawn");
        // By height only: a long repository puts the caret past the
        // right end of the row, where the field clips it.
        let y = caret.center().y;
        row.top() <= y && y <= row.bottom()
    };
    assert!(caret_in(&mut app, "task-field-Task"));

    app.click_field("task-field-Work");
    assert!(caret_in(&mut app, "task-field-Work"));
    app.click_field("task-field-Branch");
    assert!(caret_in(&mut app, "task-field-Branch"));
    app.cx.simulate_keystrokes("tab");
    app.pass_time();
    assert!(caret_in(&mut app, "task-field-Repository"));

    // On the roles no field has the keyboard, and none shows a caret.
    app.click_field("task-field-Role");
    assert!(app.cx.debug_bounds("name-editor-caret").is_none());
}

/// What the agent is to do may take several lines: Enter there starts a
/// new line, and Cmd-Enter makes the task.
#[gpui::test]
fn enter_in_the_work_starts_a_line_and_cmd_enter_makes_the_task(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.dispatch(NewTask);
    app.cx.simulate_input("lines");
    app.cx.simulate_keystrokes("tab");
    app.cx.simulate_input("one");
    app.cx.simulate_keystrokes("enter");
    app.cx.simulate_input("two");
    app.pass_time();

    assert!(app.form_is_open(), "Enter in the work makes no task");
    let work = app
        .window
        .update(&mut app.cx, |root, _, cx| {
            root.task_form().unwrap().read(cx).work(cx)
        })
        .unwrap();
    assert_eq!(work, "one\ntwo");

    // The reviewer is chosen, and gets the work.
    app.cx.simulate_keystrokes("cmd-enter");
    app.wait_until("the task's workspace", |app| app.workspaces().len() == 2);
    assert!(!app.form_is_open());
}

/// A shell takes no work, so the form keeps what was written and says so
/// beside the roles, until a role is chosen.
#[gpui::test]
fn work_for_a_shell_makes_no_task_until_a_role_is_chosen(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.dispatch(NewTask);
    app.cx.simulate_input("login");
    app.cx.simulate_keystrokes("tab");
    app.cx.simulate_input("fix the login");
    // The shell in place of the first role.
    app.cx.simulate_keystrokes("tab right");
    app.pass_time();
    assert_eq!(app.role_error(), None, "nothing is said before it is sent");

    app.cx.simulate_keystrokes("cmd-enter");
    app.pass_time();
    assert_eq!(
        app.role_error().as_deref(),
        Some("シェルには Work の文を渡せません。Role を選ぶか、Work を空にしてください。")
    );
    assert_eq!(app.form_texts().1, "fix the login");
    let message = app.cx.debug_bounds("task-role-error").expect("the message");
    let roles = app.cx.debug_bounds("task-field-Role").unwrap();
    let branch = app.cx.debug_bounds("task-field-Branch").unwrap();
    assert!(roles.top() < message.top() && message.bottom() <= branch.top());
    assert_eq!(app.workspaces().len(), 1);
    assert_eq!(place.branches(), ["main"]);

    // The message goes with its cause, and the role gets the work.
    app.cx.simulate_keystrokes("right");
    app.pass_time();
    assert_eq!(app.role_error(), None);
    app.cx.simulate_keystrokes("enter");
    app.wait_until("the task's workspace", |app| app.workspaces().len() == 2);
    let pane = app
        .window
        .update(&mut app.cx, |root, _, cx| root.agents(cx)[0].pane.get())
        .unwrap();
    let (args, _) = place.claude_in(&mut app, pane);
    assert!(args.last().unwrap().ends_with("fix the login"), "{args:?}");
}

/// Without work, or with blanks only, a task in a shell is made as before.
#[gpui::test]
fn a_shell_without_work_still_gets_its_task(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.dispatch(NewTask);
    app.cx.simulate_input("plain");
    // The shell in place of the first role, then the work.
    app.cx.simulate_keystrokes("tab tab right shift-tab");
    app.cx.simulate_input("x");
    app.cx.simulate_keystrokes("cmd-enter");
    app.pass_time();
    assert!(app.role_error().is_some());

    app.cx.simulate_keystrokes("backspace");
    app.cx.simulate_input("  ");
    app.pass_time();
    assert_eq!(app.role_error(), None);
    app.cx.simulate_keystrokes("cmd-enter");
    app.wait_until("the task's workspace", |app| app.workspaces().len() == 2);
    assert_eq!(app.tasks()[0].role, None);
}

/// With no role to choose, the form does not ask for one.
#[gpui::test]
fn work_for_a_shell_without_any_role_says_where_roles_come_from(cx: &mut TestAppContext) {
    let place = Place::new();
    std::fs::remove_file(place.root.join("config/roles/reviewer.toml")).unwrap();
    let mut app = place.open(cx);
    app.dispatch(NewTask);
    app.cx.simulate_input("login");
    app.cx.simulate_keystrokes("tab");
    app.cx.simulate_input("fix the login");
    app.cx.simulate_keystrokes("cmd-enter");
    app.pass_time();
    assert_eq!(
        app.role_error().as_deref(),
        Some(
            "シェルには Work の文を渡せません。Role で Claude Code、Codex、Antigravity のどれかを選ぶか、Work を空にしてください。"
        )
    );
    assert_eq!(app.workspaces().len(), 1);
}

/// The form has buttons for what Cmd-Enter and Escape do.
#[gpui::test]
fn the_buttons_of_the_form_make_the_task_and_close_it(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.dispatch(NewTask);
    app.pass_time();
    let cancel = app
        .cx
        .debug_bounds("task-cancel")
        .expect("a button to cancel");
    app.cx
        .simulate_click(cancel.center(), gpui::Modifiers::none());
    app.pass_time();
    assert!(!app.form_is_open());

    app.dispatch(NewTask);
    app.cx.simulate_input("by-button");
    app.pass_time();
    let create = app
        .cx
        .debug_bounds("task-create")
        .expect("a button to create");
    app.cx
        .simulate_click(create.center(), gpui::Modifiers::none());
    app.wait_until("the task's workspace", |app| app.workspaces().len() == 2);
    assert!(!app.form_is_open());
}

/// Escape closes the form at once, and what was written is there when
/// the form opens again, until it is cleared.
#[gpui::test]
fn what_was_written_in_the_form_is_there_when_it_opens_again(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.activate();
    app.dispatch(NewTask);
    let repository = app.form_texts().2;
    app.cx.simulate_input("login");
    app.cx.simulate_keystrokes("tab");
    app.cx.simulate_input("go back");
    app.cx.simulate_keystrokes("enter");
    app.cx.simulate_input("after it");
    app.cx.simulate_keystrokes("tab right escape");
    app.pass_time();
    assert!(!app.form_is_open());

    app.dispatch(NewTask);
    let written = ("login".into(), "go back\nafter it".into(), repository);
    assert_eq!(app.form_texts(), written);
    let role = |app: &mut App| {
        app.window
            .update(&mut app.cx, |root, _, cx| {
                root.task_form().unwrap().read(cx).role()
            })
            .unwrap()
    };
    // The shell chosen in place of the first role.
    assert_eq!(role(&mut app), None);
    assert!(app.cx.debug_bounds("task-draft").is_some());

    // The keyboard is where it was, and typing goes on from the end of a
    // text instead of taking its place.
    app.cx.simulate_keystrokes("shift-tab !");
    app.pass_time();
    assert_eq!(app.form_texts().1, "go back\nafter it!");

    // Cancel keeps it too.
    app.click_selector("task-cancel");
    assert!(!app.form_is_open());
    app.dispatch(NewTask);
    assert_eq!(app.form_texts().1, "go back\nafter it!");

    app.click_selector("task-clear");
    let (name, work, _) = app.form_texts();
    assert_eq!((name.as_str(), work.as_str()), ("", ""));
    assert_eq!(role(&mut app).as_deref(), Some("reviewer"));
    assert!(app.cx.debug_bounds("task-draft").is_none());
    assert!(app.cx.debug_bounds("task-clear").is_none());
    app.cx.simulate_keystrokes("escape");
    app.pass_time();
    app.dispatch(NewTask);
    assert_eq!(app.form_texts().0, "");
    assert!(app.cx.debug_bounds("task-draft").is_none());
}

/// A form nothing was written in leaves nothing behind, and neither does
/// one whose task was made.
#[gpui::test]
fn a_form_without_text_or_with_its_task_made_opens_empty(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.activate();
    app.dispatch(NewTask);
    app.cx.simulate_keystrokes("escape");
    app.pass_time();
    app.dispatch(NewTask);
    assert!(app.cx.debug_bounds("task-draft").is_none());

    // Written, closed, opened again and then made.
    app.cx.simulate_input("login");
    app.cx.simulate_keystrokes("escape");
    app.pass_time();
    app.dispatch(NewTask);
    assert_eq!(app.form_texts().0, "login");
    app.cx.simulate_keystrokes("enter");
    app.wait_until("the task's workspace", |app| app.workspaces().len() == 2);
    app.dispatch(NewTask);
    assert_eq!(app.form_texts().0, "");
    assert!(app.cx.debug_bounds("task-draft").is_none());
}

/// Escape while the worktree is made closes the form, and the task is
/// made all the same: its text is no draft any more.
#[gpui::test]
fn a_task_made_after_its_form_was_closed_leaves_no_draft(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.activate();
    app.dispatch(NewTask);
    app.cx.simulate_input("login");
    // Both keys at once: git has no time to make the worktree between
    // them.
    app.window
        .update(&mut app.cx, |_, window, cx| {
            for key in ["enter", "escape"] {
                window.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx);
            }
        })
        .unwrap();
    assert!(!app.form_is_open());
    app.wait_until("the task's workspace", |app| app.workspaces().len() == 2);
    app.dispatch(NewTask);
    assert_eq!(app.form_texts().0, "");
}

/// Shows the graph in place of the list.
fn show_graph(app: &mut App) {
    app.window
        .update(&mut app.cx, |root, window, cx| {
            let view = root.issue_graph_view().expect("the Issues tab is open");
            view.update(cx, |view, cx| view.set_list(false, cx));
            window.refresh();
        })
        .unwrap();
    app.cx.run_until_parked();
}

/// With roles, the form opens with the first of them chosen; without
/// any, with a shell.
#[gpui::test]
fn the_form_opens_with_the_first_role_chosen(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.dispatch(NewTask);
    app.pass_time();

    assert_eq!(app.form_role().as_deref(), Some("reviewer"));
}

#[gpui::test]
fn without_roles_the_form_opens_with_a_shell(cx: &mut TestAppContext) {
    let place = Place::new();
    std::fs::remove_file(place.root.join("config/roles/reviewer.toml")).unwrap();
    let mut app = place.open(cx);
    app.dispatch(NewTask);
    app.pass_time();

    assert_eq!(app.form_role(), None);
}

/// A name with blanks is made a branch with dashes in their place.
#[gpui::test]
fn the_blanks_of_the_name_become_dashes_in_the_branch(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.dispatch(NewTask);
    app.cx.simulate_input("fix the login");
    app.cx.simulate_keystrokes("cmd-enter");
    app.wait_until("the task's workspace", |app| app.workspaces().len() == 2);

    let tasks = app.tasks();
    assert_eq!(tasks[0].name, "fix the login");
    assert_eq!(tasks[0].branch, "fix-the-login");
}

/// What is wrong with the name is said right under it, and not at the
/// foot of the form.
#[gpui::test]
fn what_is_wrong_with_the_name_is_said_under_it(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    git(&place.repo, &["branch", "kanban"]);
    app.dispatch(NewTask);

    // No name.
    app.cx.simulate_keystrokes("cmd-enter");
    app.pass_time();
    assert_eq!(
        app.name_error().as_deref(),
        Some("Task に名前を入れてください。")
    );
    let under_the_name = |app: &mut App| {
        let message = app.cx.debug_bounds("task-name-error").expect("the message");
        let name = app.cx.debug_bounds("task-field-Task").unwrap();
        let work = app.cx.debug_bounds("task-field-Work").unwrap();
        assert!(name.top() < message.top() && message.bottom() <= work.top());
    };
    under_the_name(&mut app);
    assert_eq!(app.form_error(), None);

    // A branch named so is there already.
    app.cx.simulate_input("kanban");
    app.cx.simulate_keystrokes("cmd-enter");
    app.wait_until("the reason", |app| {
        app.name_error()
            .is_some_and(|error| error.contains("kanban"))
    });
    assert_eq!(
        app.name_error().as_deref(),
        Some("ブランチ kanban はもうあります。別の名前にしてください。")
    );
    under_the_name(&mut app);
    assert_eq!(app.form_error(), None);
    assert!(app.form_is_open());

    // What git takes for no branch.
    app.cx.simulate_keystrokes("cmd-a");
    app.cx.simulate_input("a..b");
    app.cx.simulate_keystrokes("cmd-enter");
    app.wait_until("the reason", |app| {
        app.name_error().is_some_and(|error| error.contains("a..b"))
    });
    assert_eq!(
        app.name_error().as_deref(),
        Some("a..b はブランチの名前に使えません。別の名前にしてください。")
    );
    assert_eq!(app.workspaces().len(), 1);
    assert_eq!(place.branches(), ["kanban", "main"]);
}

/// When the branch is written, what is wrong with it is said under it.
#[gpui::test]
fn what_is_wrong_with_a_written_branch_is_said_under_it(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.dispatch(NewTask);
    app.cx.simulate_input("login");
    app.cx.simulate_keystrokes("tab tab tab");
    app.cx.simulate_input("a..b");
    app.cx.simulate_keystrokes("cmd-enter");
    app.wait_until("the reason", |app| app.name_error().is_some());

    let message = app.cx.debug_bounds("task-name-error").expect("the message");
    let branch = app.cx.debug_bounds("task-field-Branch").unwrap();
    assert!(branch.top() < message.top());
    let name = app.cx.debug_bounds("task-field-Task").unwrap();
    let work = app.cx.debug_bounds("task-field-Work").unwrap();
    assert!(!(name.bottom() <= message.top() && message.bottom() <= work.top()));
    assert_eq!(app.form_error(), None);
}

/// Without roles, Claude Code, Codex and Antigravity can be chosen all
/// the same, and started without a role.
#[gpui::test]
fn without_roles_the_form_offers_claude_code_codex_and_antigravity(cx: &mut TestAppContext) {
    let place = Place::new();
    std::fs::remove_file(place.root.join("config/roles/reviewer.toml")).unwrap();
    let mut app = place.open(cx);
    app.dispatch(NewTask);
    app.cx.simulate_input("diary");
    app.cx.simulate_keystrokes("tab");
    app.cx.simulate_input("Write a diary entry");
    app.cx.simulate_keystrokes("tab");
    assert_eq!(app.form_agent(), None);

    app.cx.simulate_keystrokes("right");
    assert_eq!(app.form_agent(), Some(Agent::Claude));
    app.cx.simulate_keystrokes("right");
    assert_eq!(app.form_agent(), Some(Agent::Codex));
    app.cx.simulate_keystrokes("right");
    assert_eq!(app.form_agent(), Some(Agent::Antigravity));
    app.cx.simulate_keystrokes("right");
    assert_eq!(app.form_agent(), None);
    app.cx.simulate_keystrokes("left left left");
    assert_eq!(app.form_agent(), Some(Agent::Claude));
    assert_eq!(app.form_role(), None);

    app.cx.simulate_keystrokes("enter");
    app.wait_until("the task's workspace", |app| app.workspaces().len() == 2);
    let pane = app
        .window
        .update(&mut app.cx, |root, _, cx| {
            root.grid(cx).read(cx).focused().get()
        })
        .unwrap();
    let (args, _) = place.claude_in(&mut app, pane);
    assert_eq!(args, ["--", "Write a diary entry"]);
    assert_eq!(app.tasks()[0].role, None);
}

/// A folder that is no repository is said under the repository before
/// the task is asked for, and no longer once a repository is written.
#[gpui::test]
fn a_folder_that_is_no_repository_is_said_before_the_task_is_made(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.dispatch(NewTask);
    app.cx.simulate_input("login");
    app.pass_time();
    assert_eq!(app.repository_error(), None);

    app.cx.simulate_keystrokes("shift-tab cmd-a");
    app.cx.simulate_input(place.root.to_str().unwrap());
    app.wait_until("the reason", |app| app.repository_error().is_some());

    assert_eq!(
        app.repository_error().as_deref(),
        Some(
            "このフォルダは git のリポジトリではありません。リポジトリのフォルダを入れてください。"
        )
    );
    let message = app
        .cx
        .debug_bounds("task-repository-error")
        .expect("the message");
    let repository = app.cx.debug_bounds("task-field-Repository").unwrap();
    assert!(repository.top() < message.top());
    assert_eq!(app.form_error(), None);
    assert_eq!(place.worktrees(), 1);

    app.cx.simulate_keystrokes("cmd-a");
    app.cx.simulate_input(place.repo.to_str().unwrap());
    app.wait_until("the reason to go", |app| app.repository_error().is_none());
}

/// The form says so as soon as it opens with a folder that is no
/// repository, as it does again with what was written in it.
#[gpui::test]
fn the_form_opened_on_a_folder_that_is_no_repository_says_so_at_once(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.dispatch(NewTask);
    app.cx.simulate_keystrokes("shift-tab cmd-a");
    app.cx.simulate_input(place.root.to_str().unwrap());
    app.cx.simulate_keystrokes("escape");
    app.pass_time();
    assert!(!app.form_is_open());

    app.dispatch(NewTask);
    app.wait_until("the reason", |app| app.repository_error().is_some());
}

impl Place {
    /// `.env` ignored and named in `.worktreeinclude`, in the main
    /// checkout and not in the branch.
    fn with_included_env(&self) {
        std::fs::write(self.repo.join(".gitignore"), ".env\n*.db\n").unwrap();
        std::fs::write(self.repo.join(".worktreeinclude"), ".env\n*.db\n").unwrap();
        git(&self.repo, &["add", ".gitignore", ".worktreeinclude"]);
        git(&self.repo, &["commit", "-q", "-m", "include"]);
        std::fs::write(self.repo.join(".env"), "TOKEN=1\n").unwrap();
    }
}

impl App {
    fn task_notice(&mut self) -> Option<String> {
        self.window
            .update(&mut self.cx, |root, _, _| root.shown_task_notice())
            .unwrap()
    }
}

#[gpui::test]
fn a_task_of_the_socket_gets_the_included_files_and_the_window_says_how_many(
    cx: &mut TestAppContext,
) {
    let place = Place::new();
    place.with_included_env();
    let mut app = place.open(cx);

    let created = app.call(place.request("kanban")).unwrap();

    let worktree = PathBuf::from(&created.task.worktree);
    assert_eq!(
        std::fs::read_to_string(worktree.join(".env")).unwrap(),
        "TOKEN=1\n"
    );
    assert_eq!(
        app.task_notice().as_deref(),
        Some("worktree に、.worktreeinclude のファイルを 1 個写しました。")
    );
}

#[gpui::test]
fn the_form_copies_the_included_files_and_the_window_names_those_not_copied(
    cx: &mut TestAppContext,
) {
    let place = Place::new();
    place.with_included_env();
    let big = std::fs::File::create(place.repo.join("big.db")).unwrap();
    big.set_len(benterm_task::MAX_INCLUDED_BYTES + 1).unwrap();
    std::os::unix::fs::symlink("/home/u/secret", place.repo.join("link.db")).unwrap();
    let mut app = place.open(cx);
    app.dispatch(NewTask);
    app.cx.simulate_input("kanban");
    app.cx.simulate_keystrokes("enter");

    app.wait_until("the task's workspace", |app| app.workspaces().len() == 2);
    let worktree = place.trees.join("benterm/kanban");
    assert!(worktree.join(".env").exists());
    assert!(worktree.join("big.db").symlink_metadata().is_err());
    assert!(worktree.join("link.db").symlink_metadata().is_err());
    assert_eq!(
        app.task_notice().as_deref(),
        Some(
            "worktree に、.worktreeinclude のファイルを 1 個写しました。\
             写せなかったファイル: big.db（10 MiB より大きい）、link.db（シンボリックリンク）。"
        )
    );
}

#[gpui::test]
fn a_task_copies_none_of_the_included_files_past_the_limit_and_says_so(cx: &mut TestAppContext) {
    let place = Place::new();
    place.with_included_env();
    for n in 0..benterm_task::MAX_INCLUDED_FILES {
        std::fs::write(place.repo.join(format!("{n:03}.db")), "x\n").unwrap();
    }
    let mut app = place.open(cx);

    let created = app.call(place.request("kanban")).unwrap();

    let worktree = PathBuf::from(&created.task.worktree);
    assert!(!worktree.join(".env").exists());
    assert!(!worktree.join("000.db").exists());
    assert_eq!(
        app.task_notice().as_deref(),
        Some(
            ".worktreeinclude に当てはまるファイルが 101 個あり、上限の 100 個を超えるので、\
             1つも写していません。フォルダーごとではなく、要るファイルを絞って書いてください。"
        )
    );
}

#[gpui::test]
fn a_task_without_the_file_copies_nothing_and_says_nothing(cx: &mut TestAppContext) {
    let place = Place::new();
    std::fs::write(place.repo.join(".gitignore"), ".env\n").unwrap();
    std::fs::write(place.repo.join(".env"), "TOKEN=1\n").unwrap();
    let mut app = place.open(cx);

    let created = app.call(place.request("kanban")).unwrap();

    assert!(!PathBuf::from(&created.task.worktree).join(".env").exists());
    assert_eq!(app.task_notice(), None);
}

/// Writes a role of the made-up claude with `name`.
fn add_role(place: &Place, name: &str) {
    std::fs::write(
        place.root.join(format!("config/roles/{name}.toml")),
        format!("name = {name:?}\nagent = \"claude\"\nprompt = \"試す\"\n"),
    )
    .unwrap();
}

impl App {
    /// What the form will make tasks for: the names of the roles and the
    /// agents chosen.
    fn form_chosen(&mut self) -> Vec<String> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.task_form().unwrap().read(cx).chosen()
            })
            .unwrap()
    }

    /// The first pane of the workspace of each open task, by the branch
    /// of the task.
    fn task_panes(&mut self) -> Vec<(String, u64)> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.tasks()
                    .into_iter()
                    .filter_map(|row| {
                        let workspace = row.workspace?;
                        let grid = root.workspace_tabs(workspace)?.read(cx).selected_grid();
                        Some((row.task.branch, grid.read(cx).panes()[0].get()))
                    })
                    .collect()
            })
            .unwrap()
    }

    /// Opens the form, writes the name and the work and gives the roles
    /// the keyboard, with the first role chosen.
    fn form_at_roles(&mut self, name: &str, work: &str) {
        self.dispatch(NewTask);
        self.cx.simulate_input(name);
        self.cx.simulate_keystrokes("tab");
        self.cx.simulate_input(work);
        self.cx.simulate_keystrokes("tab");
        self.pass_time();
    }
}

#[gpui::test]
fn two_roles_make_two_tasks_with_the_same_work(cx: &mut TestAppContext) {
    let place = Place::new();
    // The marks of the request are on the rows of the Workspaces part of
    // the sidebar, which the rack has in place of it.
    let file = place.root.join("config/config.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, old_look(&text)).unwrap();
    add_role(&place, "tester");
    let mut app = place.open(cx);
    app.form_at_roles("kanban", "かんばんの列を足す");

    // Space keeps the role chosen while the next one is chosen too.
    app.cx.simulate_keystrokes("space right");
    app.pass_time();
    let mut chosen = app.form_chosen();
    chosen.sort();
    assert_eq!(chosen, ["reviewer", "tester"]);
    app.cx.simulate_keystrokes("cmd-enter");

    app.wait_until("the workspaces of both tasks", |app| {
        app.workspaces().len() == 3
    });
    assert!(!app.form_is_open());
    let mut branches = place.branches();
    branches.sort();
    assert_eq!(branches, ["kanban-reviewer", "kanban-tester", "main"]);
    assert_eq!(place.worktrees(), 3);
    for (branch, pane) in app.task_panes() {
        let (args, cwd) = place.claude_in(&mut app, pane);
        assert_eq!(cwd, place.trees.join("benterm").join(&branch));
        let work = args.last().unwrap();
        assert!(work.ends_with("かんばんの列を足す"), "{branch}: {work}");
    }
    // Both are of the one request, and the sidebar says so.
    let (rows, places) = app
        .window
        .update(&mut app.cx, |root, _, _| {
            let rows = root.tasks();
            let places: Vec<_> = rows
                .iter()
                .map(|row| root.task_batch_place(row.task.id))
                .collect();
            (rows, places)
        })
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].task.batch.is_some());
    assert_eq!(rows[0].task.batch, rows[1].task.batch);
    assert_eq!(places, [Some((1, 2)), Some((2, 2))]);
    app.window
        .update(&mut app.cx, |_, window, _| window.refresh())
        .unwrap();
    app.pass_time();
    let marks: Vec<_> = (0..3)
        .filter(|at| {
            app.cx
                .debug_bounds(Box::leak(format!("workspace-batch-{at}").into_boxed_str()))
                .is_some()
        })
        .collect();
    assert_eq!(marks.len(), 2, "{marks:?}");
}

#[gpui::test]
fn a_branch_of_one_of_the_tasks_that_is_there_gets_a_number(cx: &mut TestAppContext) {
    let place = Place::new();
    add_role(&place, "tester");
    git(&place.repo, &["branch", "kanban-reviewer"]);
    git(&place.repo, &["branch", "kanban-tester"]);
    let mut app = place.open(cx);
    app.form_at_roles("kanban", "列を足す");
    app.cx.simulate_keystrokes("space right cmd-enter");

    app.wait_until("the workspaces of both tasks", |app| {
        app.workspaces().len() == 3
    });
    let mut made: Vec<String> = app.tasks().into_iter().map(|task| task.branch).collect();
    made.sort();
    assert_eq!(made, ["kanban-reviewer-2", "kanban-tester-2"]);
}

#[gpui::test]
fn the_form_chooses_four_at_most(cx: &mut TestAppContext) {
    let place = Place::new();
    for name in ["a1", "a2", "a3", "a4"] {
        add_role(&place, name);
    }
    let mut app = place.open(cx);
    app.form_at_roles("kanban", "列を足す");
    assert_eq!(app.role_error(), None);

    app.cx
        .simulate_keystrokes("space right space right space right space right space");
    app.pass_time();

    assert_eq!(app.form_chosen().len(), 4);
    let said = app.role_error().expect("the form says why");
    assert!(said.contains("4つまで"), "{said}");
    assert_eq!(place.branches(), ["main"]);
}

#[gpui::test]
fn a_task_that_cannot_be_made_leaves_the_others_and_says_why(cx: &mut TestAppContext) {
    let place = Place::new();
    add_role(&place, "tester");
    // git cannot make kanban-tester beside kanban-tester/x.
    git(&place.repo, &["branch", "kanban-tester/x"]);
    let mut app = place.open(cx);
    app.form_at_roles("kanban", "列を足す");
    app.cx.simulate_keystrokes("space right cmd-enter");

    app.wait_until("what was not made to be said", |app| {
        app.window
            .update(&mut app.cx, |root, _, _| root.shown_task_notice())
            .unwrap()
            .is_some()
    });
    let notice = app
        .window
        .update(&mut app.cx, |root, _, _| root.shown_task_notice())
        .unwrap()
        .unwrap();
    assert!(notice.contains("tester"), "{notice}");
    let tasks = app.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].branch, "kanban-reviewer");
    assert_eq!(place.worktrees(), 2);
    assert_eq!(app.workspaces().len(), 2);
    assert!(!app.form_is_open());
}

/// An issue given to two agents at once has two tasks, and is Ready no
/// more.
#[gpui::test]
fn an_issue_given_to_two_roles_has_two_tasks_and_is_not_ready(cx: &mut TestAppContext) {
    use benterm_task::IssueSource;
    use benterm_ui::issue_graph::IssueNodeStatus;

    let place = Place::new();
    add_role(&place, "tester");
    std::fs::create_dir(place.repo.join(".benterm")).unwrap();
    std::fs::write(
        place.repo.join(".benterm/issues.json"),
        r#"{"version": 1, "issues": [
            {"number": 1, "title": "Epic"},
            {"number": 3, "title": "Login", "parent": 1, "priority": "normal"}
        ]}"#,
    )
    .unwrap();
    let mut app = place.open(cx);
    let status = |app: &mut App| {
        app.window
            .update(&mut app.cx, |root, _, cx| {
                Some(root.issue_graph_view()?.read(cx).model()?.node(3)?.status)
            })
            .unwrap()
    };
    let repo = place.repo.clone();
    app.window
        .update(&mut app.cx, |root, window, cx| {
            root.open_local_epic_in(repo, 1, window, cx)
        })
        .unwrap();
    app.wait_until("the local issues", |app| status(app).is_some());
    assert_eq!(status(&mut app), Some(IssueNodeStatus::Ready));
    app.window
        .update(&mut app.cx, |_, window, _| window.refresh())
        .unwrap();
    app.pass_time();
    app.click_selector("issue-graph-assign-next");
    assert!(app.form_is_open());
    app.cx.simulate_keystrokes("tab tab space right cmd-enter");

    app.wait_until("the workspaces of both tasks", |app| {
        app.workspaces().len() == 3
    });
    let mut branches: Vec<String> = app.tasks().into_iter().map(|task| task.branch).collect();
    branches.sort();
    assert_eq!(branches, ["local-issue-3-reviewer", "local-issue-3-tester"]);
    let repo = place.repo.clone();
    let of_issue = app
        .window
        .update(&mut app.cx, |root, _, _| {
            root.issue_tasks(IssueSource::Local, 3, |path| path == repo)
                .open
                .len()
        })
        .unwrap();
    assert_eq!(of_issue, 2);
    app.window
        .update(&mut app.cx, |root, window, cx| {
            root.show_view(benterm_ui::MainView::Issues, window, cx)
        })
        .unwrap();
    app.wait_until("the node of the issue to have its tasks", |app| {
        status(app).is_some_and(|status| status != IssueNodeStatus::Ready)
    });
}
