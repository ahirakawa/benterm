//! The kanban of the progress board in a window: a task made through the
//! socket moves through the columns as its agent reports, and when it is
//! closed. The repository and the window are real.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use benterm_ipc::{Client, ClientError, CloseTask, CreateTask, Method, PaneId, ReportHook};
use benterm_terminal::PtyConfig;
use benterm_ui::kanban::{Card, Column};
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, MainView, StartedTerminal, bind_keys, ipc};
use gpui::{TestAppContext, VisualTestContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(10);

fn git(dir: &Path, args: &[&str]) {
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
    assert!(output.status.success(), "git {args:?}");
}

struct Benterm {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    socket: PathBuf,
    repo: PathBuf,
    dir: Rc<tempfile::TempDir>,
}

/// A window with a session, a socket, and a place for worktrees of its
/// own, and a repository to make tasks in.
fn open(cx: &mut TestAppContext) -> Benterm {
    let dir = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let root = dir.path().canonicalize().unwrap();
    let repo = root.join("api");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("README.md"), "one\n").unwrap();
    git(&repo, &["add", "README.md"]);
    git(&repo, &["commit", "-q", "-m", "one"]);
    let config = root.join("config/config.toml");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    let trees = root.join("trees");
    std::fs::write(
        &config,
        format!("[worktrees]\ndirectory = {:?}\n", trees.to_str().unwrap()),
    )
    .unwrap();
    open_in(Rc::new(dir), "benterm.sock", cx)
}

/// A window on the session, the config and the repository that are in
/// `dir` already, with a socket of the name `socket`.
fn open_in(dir: Rc<tempfile::TempDir>, socket: &str, cx: &mut TestAppContext) -> Benterm {
    open_on(dir, socket, None, cx)
}

/// As [`open_in`], with the panes' `PATH` set to `path`.
fn open_on(
    dir: Rc<tempfile::TempDir>,
    socket: &str,
    path: Option<String>,
    cx: &mut TestAppContext,
) -> Benterm {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let root = dir.path().canonicalize().unwrap();
    let repo = root.join("api");
    let config = root.join("config/config.toml");
    let socket = root.join(socket);
    let session = Some(root.join("state/session.json"));
    let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
    let mut pty = PtyConfig::command("/bin/sh", ["-c", "sleep 100"]);
    pty.cwd = Some(repo.clone());
    if let Some(path) = path {
        pty.env = vec![("PATH".into(), path.into())];
    }
    let feed = ConfigFeed::watch(&config);
    let window = cx
        .update(|cx| ipc::open_session_window(pty, start, Some(socket.clone()), session, feed, cx))
        .unwrap();
    let cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    Benterm {
        window,
        cx,
        socket,
        repo,
        dir,
    }
}

impl Benterm {
    /// Closes the window as the user does, which saves its session.
    fn close(mut self) -> Rc<tempfile::TempDir> {
        let _ = self.cx.simulate_close();
        // The test window stays until it is removed, and with it the
        // lock of the session.
        self.window
            .update(&mut self.cx, |_, window, _| window.remove_window())
            .unwrap();
        self.cx.run_until_parked();
        self.dir
    }

    fn root<T>(&mut self, read: impl FnOnce(&BentermWindow, &gpui::App) -> T) -> T {
        self.window.read_with(&self.cx, read).unwrap()
    }

    fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.cx.run_until_parked();
            if done(self) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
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
            self.cx.run_until_parked();
            if let Ok(result) = answer.recv_timeout(Duration::from_millis(5)) {
                return result;
            }
            assert!(Instant::now() < deadline, "no answer before the timeout");
        }
    }

    fn hook(&mut self, pane: PaneId, event: &str) {
        let hook = ReportHook {
            pane,
            agent: "claude".into(),
            event: event.into(),
            tool_name: None,
            notification_type: None,
            session_id: Some("s1".into()),
            agent_id: None,
            tool_input: None,
            tool_response: None,
            ask: None,
        };
        self.call(hook).unwrap();
    }

    fn cards(&mut self) -> Vec<Card> {
        let Some(board) = self.root(|root, _| root.progress_board()) else {
            return Vec::new();
        };
        board.read_with(&self.cx, |board, _| board.cards().to_vec())
    }

    fn column_of(&mut self, task: u64) -> Option<Column> {
        let cards = self.cards();
        cards
            .iter()
            .find(|card| card.task == task)
            .map(|card| card.column)
    }

    fn wait_for_column(&mut self, task: u64, column: Column) {
        self.wait_until(&format!("{column:?}"), |benterm| {
            benterm.column_of(task) == Some(column)
        });
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        let _ = self
            .window
            .update(&mut self.cx, |_, window, _| window.refresh());
        self.cx.run_until_parked();
        self.cx.debug_bounds(selector).is_some()
    }
}

#[gpui::test]
fn a_task_moves_through_the_columns_as_its_agent_reports(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let created = benterm
        .call(CreateTask {
            name: "add-export-csv".into(),
            cwd: benterm.repo.to_str().unwrap().into(),
            ..CreateTask::default()
        })
        .unwrap();
    let task = created.task.id;
    let pane = created.pane;

    benterm.cx.simulate_keystrokes("cmd-shift-b");
    assert_eq!(
        benterm.root(|root, _| root.main_view()),
        MainView::ProgressBoard
    );
    benterm.wait_for_column(task, Column::NotStarted);
    let card = benterm.cards().into_iter().find(|card| card.task == task);
    assert_eq!(card.map(|card| card.meta), Some("api".into()));
    for column in ["kanban-column-0", "kanban-column-1"] {
        assert!(benterm.drawn(column), "{column}");
    }
    assert!(benterm.drawn("kanban-column-2"));
    assert!(!benterm.drawn("kanban-column-3"));
    assert!(benterm.drawn("kanban-card-0-0"), "the card in not started");

    benterm.hook(pane, "UserPromptSubmit");
    benterm.wait_for_column(task, Column::AgentWorking);
    assert!(benterm.drawn("kanban-card-1-0"));
    assert!(!benterm.drawn("kanban-card-0-0"));
    assert!(benterm.drawn("kanban-state-1-0:Working"));

    benterm.hook(pane, "StopFailure");
    benterm.wait_until("the error on the card", |benterm| {
        benterm.drawn("kanban-state-1-0:Error")
    });
    benterm.hook(pane, "UserPromptSubmit");

    benterm.hook(pane, "Stop");
    benterm.wait_for_column(task, Column::AwaitingReview);
    assert!(benterm.drawn("kanban-card-2-0"));
    assert!(benterm.drawn("kanban-state-2-0:Awaiting review"));
    assert!(benterm.drawn("board-band-0:Awaiting review"));
    assert!(!benterm.drawn("board-band-0:Done"));

    benterm
        .call(CloseTask {
            task,
            remove: false,
            force: false,
        })
        .unwrap();
    benterm.wait_for_column(task, Column::Done);
    assert!(!benterm.drawn("kanban-card-3-0"));
    assert!(benterm.drawn("toggle-completed-tasks"));
    let toggle = benterm.cx.debug_bounds("toggle-completed-tasks").unwrap();
    benterm
        .cx
        .simulate_click(toggle.center(), gpui::Modifiers::none());
    assert!(benterm.drawn("kanban-card-3-0"));
    assert!(benterm.drawn("kanban-state-3-0:Done"));
    // The lane of its agent is done from now on.
    benterm.wait_until("the band of the closed task", |benterm| {
        benterm.drawn("board-band-0:Done")
    });
}

#[gpui::test]
fn the_band_of_a_closed_task_is_done_after_a_restart(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let created = benterm
        .call(CreateTask {
            name: "add-export-csv".into(),
            cwd: benterm.repo.to_str().unwrap().into(),
            ..CreateTask::default()
        })
        .unwrap();
    let task = created.task.id;
    benterm.hook(created.pane, "UserPromptSubmit");
    benterm.hook(created.pane, "Stop");
    benterm
        .call(CloseTask {
            task,
            remove: false,
            force: false,
        })
        .unwrap();
    let dir = benterm.close();

    let mut benterm = open_in(dir, "again.sock", cx);
    benterm.cx.simulate_keystrokes("cmd-shift-b");
    benterm.wait_for_column(task, Column::Done);
    benterm.wait_until("the band of the closed task", |benterm| {
        benterm.drawn("board-band-0:Done")
    });
}

#[gpui::test]
fn the_kanban_stays_under_the_graph_of_the_agents(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    benterm.cx.simulate_keystrokes("cmd-shift-b r");
    assert!(benterm.drawn("kanban-column-0"));
}

#[gpui::test]
fn switching_workspaces_shows_only_tasks_of_that_repository(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let first = benterm.repo.clone();
    let second = first.with_file_name("other");
    std::fs::create_dir(&second).unwrap();
    git(&second, &["init", "-q", "-b", "main"]);
    git(&second, &["commit", "-q", "--allow-empty", "-m", "initial"]);

    let mut make = |repo: &Path, name: &str| {
        benterm
            .call(CreateTask {
                name: name.into(),
                cwd: repo.to_str().unwrap().into(),
                ..CreateTask::default()
            })
            .unwrap()
            .task
            .id
    };
    let a = make(&first, "a");
    let b = make(&first, "b");
    let c = make(&second, "c");

    benterm.cx.simulate_keystrokes("cmd-shift-b");
    let ids = |benterm: &mut Benterm| {
        benterm
            .cards()
            .into_iter()
            .map(|card| card.task)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&mut benterm), [a, b]);
    let workspace = benterm.root(|root, _| {
        root.tasks()
            .into_iter()
            .find(|row| row.task.id == c)
            .unwrap()
            .workspace
            .unwrap()
    });
    benterm
        .window
        .update(&mut benterm.cx, |root, window, cx| {
            root.select_workspace(workspace, window, cx);
        })
        .unwrap();
    assert_eq!(ids(&mut benterm), [c]);
}

impl Benterm {
    fn make_task(&mut self, name: &str) -> (u64, PaneId) {
        let cwd = self.repo.to_str().unwrap().into();
        let request = CreateTask {
            name: name.into(),
            cwd,
            ..CreateTask::default()
        };
        let created = self.call(request).unwrap();
        (created.task.id, created.pane)
    }

    /// The view the window shows, and the pane that has the keyboard.
    fn shown(&mut self) -> (MainView, u64) {
        self.cx.run_until_parked();
        self.root(|root, cx| (root.main_view(), root.grid(cx).read(cx).focused().get()))
    }

    fn click(&mut self, selector: &'static str) {
        assert!(self.drawn(selector), "{selector}");
        let bounds = self.cx.debug_bounds(selector).unwrap();
        self.cx
            .simulate_click(bounds.center(), gpui::Modifiers::none());
    }
}

#[gpui::test]
fn a_click_on_a_card_goes_to_the_terminal_of_the_agent_it_tells_about(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let (task, pane) = benterm.make_task("add-export-csv");
    let workspace = benterm.root(|root, _| root.tasks()[0].workspace.unwrap());
    // A second pane of the task has the focus there, in another tab.
    benterm
        .window
        .update(&mut benterm.cx, |root, window, cx| {
            root.select_workspace(workspace, window, cx);
        })
        .unwrap();
    benterm.cx.simulate_keystrokes("cmd-t");
    let (_, second) = benterm.shown();
    assert_ne!(second, pane.get());
    benterm.hook(pane, "UserPromptSubmit");
    benterm.cx.simulate_keystrokes("cmd-shift-b");
    benterm.wait_for_column(task, Column::AgentWorking);

    benterm.click("kanban-card-1-0");

    assert_eq!(benterm.shown(), (MainView::Terminals, pane.get()));
}

#[gpui::test]
fn a_card_no_agent_has_started_on_goes_to_the_workspace_of_its_task(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let (task, pane) = benterm.make_task("add-export-csv");
    benterm.cx.simulate_keystrokes("cmd-shift-b");
    benterm.wait_for_column(task, Column::NotStarted);
    assert!(benterm.drawn("kanban-card-open-0-0"));

    benterm.click("kanban-card-0-0");

    assert_eq!(benterm.shown(), (MainView::Terminals, pane.get()));
}

#[gpui::test]
fn the_arrows_go_on_from_the_rows_to_the_cards_and_enter_opens_one(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let (_, waiting) = benterm.make_task("waiting");
    let (_, review) = benterm.make_task("review");
    let (_, third) = benterm.make_task("third");
    benterm.hook(waiting, "UserPromptSubmit");
    benterm.hook(review, "UserPromptSubmit");
    benterm.hook(review, "Stop");
    benterm.cx.simulate_keystrokes("cmd-shift-b");
    benterm.wait_until("the cards", |benterm| benterm.cards().len() == 3);
    let board = benterm.root(|root, _| root.progress_board()).unwrap();
    let selected = |benterm: &mut Benterm| {
        benterm.cx.run_until_parked();
        board.read_with(&benterm.cx, |board, _| board.selected_card())
    };
    let ids: Vec<u64> = benterm.cards().iter().map(|card| card.task).collect();
    let rows = board.read_with(&benterm.cx, |board, _| board.shown_lanes().len());
    assert_eq!(rows, 2);

    benterm.cx.simulate_keystrokes("down down");
    assert_eq!(selected(&mut benterm), None);
    // Column by column: not started, working, awaiting review.
    for id in [ids[2], ids[0], ids[1], ids[1]] {
        benterm.cx.simulate_keystrokes("down");
        assert_eq!(selected(&mut benterm), Some(id));
    }
    benterm.cx.simulate_keystrokes("up up up");
    assert_eq!(selected(&mut benterm), None, "the last row again");
    benterm.cx.simulate_keystrokes("down enter");
    assert_eq!(benterm.shown(), (MainView::Terminals, third.get()));

    // Under the graph too, and Enter takes the card and not the node.
    benterm.cx.simulate_keystrokes("cmd-shift-b r");
    benterm.wait_until("a card", |benterm| {
        benterm.cx.simulate_keystrokes("down");
        selected(benterm) == Some(ids[0])
    });
    benterm.cx.simulate_keystrokes("enter");
    assert_eq!(benterm.shown(), (MainView::Terminals, waiting.get()));
}

#[gpui::test]
fn the_card_of_a_closed_task_goes_nowhere_and_does_not_look_as_if_it_did(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let (task, _) = benterm.make_task("add-export-csv");
    benterm.cx.simulate_keystrokes("cmd-shift-b");
    benterm
        .call(CloseTask {
            task,
            remove: false,
            force: false,
        })
        .unwrap();
    benterm.wait_for_column(task, Column::Done);
    benterm.click("toggle-completed-tasks");
    assert!(!benterm.drawn("kanban-card-open-3-0"));

    benterm.click("kanban-card-3-0");
    benterm.cx.simulate_keystrokes("down enter");

    assert_eq!(benterm.shown().0, MainView::ProgressBoard);
}

/// A task closed with its worktree kept has a button on its card in Done
/// that asks, and then removes the worktree and the branch.
#[gpui::test]
fn the_card_of_a_kept_worktree_removes_it_after_asking(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let (task, _) = benterm.make_task("add-export-csv");
    let worktree = benterm.root(|root, _| root.tasks()[0].task.worktree.clone());
    benterm.cx.simulate_keystrokes("cmd-shift-b");
    benterm
        .call(CloseTask {
            task,
            remove: false,
            force: false,
        })
        .unwrap();
    benterm.wait_for_column(task, Column::Done);
    benterm.click("toggle-completed-tasks");

    // Cancelled, it stays.
    benterm.click("kanban-card-remove-3-0");
    benterm.wait_until("the question", |benterm| benterm.cx.has_pending_prompt());
    let (question, detail) = benterm.cx.pending_prompt().unwrap();
    assert!(question.contains("add-export-csv"), "{question}");
    assert!(detail.contains("add-export-csv"), "{detail}");
    benterm.cx.simulate_prompt_answer("Cancel");
    benterm.cx.run_until_parked();
    assert!(worktree.is_dir());

    benterm.click("kanban-card-remove-3-0");
    benterm.wait_until("the question", |benterm| benterm.cx.has_pending_prompt());
    benterm
        .cx
        .simulate_prompt_answer("Remove Worktree and Branch");
    benterm.wait_until("the worktree to go", |_| !worktree.exists());
    benterm.wait_until("the card to say so", |benterm| {
        benterm
            .cards()
            .iter()
            .any(|card| card.task == task && card.meta.contains("removed"))
    });
    assert!(!benterm.drawn("kanban-card-remove-3-0"));
}

/// With no task yet, the kanban offers the form for a new one, and no
/// longer once there is a task.
#[gpui::test]
fn the_kanban_without_tasks_offers_a_new_task(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    benterm.cx.simulate_keystrokes("cmd-shift-b");
    assert!(benterm.drawn("kanban-column-0"));
    assert!(benterm.drawn("kanban-new-task"));
    assert!(benterm.root(|root, _| root.task_form().is_none()));

    let at = benterm.cx.debug_bounds("kanban-new-task").unwrap();
    benterm
        .cx
        .simulate_click(at.center(), gpui::Modifiers::none());
    benterm.cx.run_until_parked();
    assert!(
        benterm.root(|root, _| root.task_form().is_some()),
        "the button opens the form for a new task"
    );
    // Closing the form goes back to the terminals.
    benterm.cx.simulate_keystrokes("escape");

    let repo = benterm.repo.clone();
    benterm
        .call(CreateTask {
            name: "first".into(),
            cwd: repo.to_str().unwrap().into(),
            ..CreateTask::default()
        })
        .unwrap();
    benterm.cx.simulate_keystrokes("cmd-shift-b");
    benterm.wait_until("the card", |benterm| !benterm.cards().is_empty());
    assert!(!benterm.drawn("kanban-new-task"));
}

#[gpui::test]
fn the_pull_requests_of_the_tasks_are_read_with_gh_on_the_panes_path(cx: &mut TestAppContext) {
    let dir = open(cx).close();
    let root = dir.path().canonicalize().unwrap();
    git(
        &root.join("api"),
        &["remote", "add", "origin", "https://github.com/octo/api.git"],
    );
    // Found only on the panes' PATH. Says that it ran, and that there is
    // no pull request.
    let bin = root.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let ran = root.join("gh-ran");
    let gh = bin.join("gh");
    std::fs::write(
        &gh,
        format!("#!/bin/sh\necho \"$*\" >> '{}'\necho '[]'\n", ran.display()),
    )
    .unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let mut benterm = open_on(dir, "again.sock", Some(path), cx);
    let repo = benterm.repo.clone();
    benterm
        .call(CreateTask {
            name: "add-export-csv".into(),
            cwd: repo.to_str().unwrap().into(),
            ..CreateTask::default()
        })
        .unwrap();

    benterm.cx.simulate_keystrokes("cmd-shift-b");

    benterm.wait_until("gh to be run", |_| {
        std::fs::read_to_string(&ran).is_ok_and(|said| said.contains("pr list"))
    });
}

/// `c` shows the completed tasks and hides them again, as the button does.
#[gpui::test]
fn c_shows_and_hides_the_completed_tasks(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let (task, _) = benterm.make_task("add-export-csv");
    benterm.cx.simulate_keystrokes("cmd-shift-b");
    benterm
        .call(CloseTask {
            task,
            remove: false,
            force: false,
        })
        .unwrap();
    benterm.wait_for_column(task, Column::Done);
    assert!(!benterm.drawn("kanban-card-3-0"));

    benterm.cx.simulate_keystrokes("c");
    assert!(benterm.drawn("kanban-card-3-0"));

    benterm.cx.simulate_keystrokes("c");
    assert!(!benterm.drawn("kanban-card-3-0"));
}

/// The kanban says that it has the tasks of the selected workspace's
/// repository, as the heading of the view says that the rest of the
/// board has every workspace.
#[gpui::test]
fn the_kanban_says_whose_tasks_it_has(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    benterm.make_task("add-export-csv");
    benterm.cx.simulate_keystrokes("cmd-shift-b");
    assert!(benterm.drawn("kanban-scope"));
}
