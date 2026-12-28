//! Cleaning up the worktrees of tasks that are done, in a window: the
//! kanban marks a task whose pull request `gh` reads as merged and whose
//! worktree has nothing to lose, cleaning up by itself stays off unless
//! the settings turn it on, and the button cleans up and keeps the
//! branch. The repository and the window are real; `gh` is a script.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use benterm_ipc::{
    Client, ClientError, CloseTask, CreateTask, CreateWorkspace, Method, SpawnAgent,
};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, StartedTerminal, bind_keys, ipc};
use gpui::{TestAppContext, VisualTestContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(20);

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
    assert!(output.status.success(), "git {args:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

struct Benterm {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    socket: PathBuf,
    repo: PathBuf,
    _dir: tempfile::TempDir,
}

/// A window whose panes find a `gh` that says the pull request of the
/// branch `add-export-csv` is merged, with `settings` in the
/// `[worktrees]` section.
fn open(settings: &str, cx: &mut TestAppContext) -> Benterm {
    cx.executor().allow_parking();
    cx.update(bind_keys);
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
    git(
        &repo,
        &["remote", "add", "origin", "https://github.com/octo/api.git"],
    );
    let config = root.join("config/config.toml");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    let trees = root.join("trees");
    std::fs::write(
        &config,
        format!(
            "[worktrees]\ndirectory = {:?}\n{settings}\n",
            trees.to_str().unwrap()
        ),
    )
    .unwrap();
    let bin = root.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let pr = r#"{"number":7,"state":"MERGED","isDraft":false,"headRefName":"add-export-csv","url":"https://github.com/octo/api/pull/7","isCrossRepository":false,"statusCheckRollup":[]}"#;
    let gh = bin.join("gh");
    std::fs::write(
        &gh,
        format!("#!/bin/sh\nif [ \"$2\" = view ]; then echo '{pr}'; else echo '[{pr}]'; fi\n"),
    )
    .unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin", bin.display());

    let socket = root.join("benterm.sock");
    let session = Some(root.join("state/session.json"));
    let start: ipc::StartTerminal = std::rc::Rc::new(StartedTerminal::spawn);
    let mut pty = PtyConfig::command("/bin/sh", ["-c", "sleep 100"]);
    pty.cwd = Some(repo.clone());
    pty.env = vec![("PATH".into(), path.into())];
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
        _dir: dir,
    }
}

impl Benterm {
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

    /// A task with a pushed commit, closed with its worktree kept, and
    /// its worktree.
    fn done_task(&mut self) -> (u64, PathBuf) {
        let created = self
            .call(CreateTask {
                name: "add-export-csv".into(),
                cwd: self.repo.to_str().unwrap().into(),
                ..CreateTask::default()
            })
            .unwrap();
        let task = created.task.id;
        let worktree = PathBuf::from(created.task.worktree);
        std::fs::write(worktree.join("export.rs"), "fn main() {}\n").unwrap();
        git(&worktree, &["add", "export.rs"]);
        git(&worktree, &["commit", "-q", "-m", "export"]);
        // As a push leaves it.
        let head = git(&worktree, &["rev-parse", "HEAD"]);
        git(
            &self.repo,
            &["update-ref", "refs/remotes/origin/add-export-csv", &head],
        );
        self.call(CloseTask {
            task,
            remove: false,
            force: false,
        })
        .unwrap();
        (task, worktree)
    }

    fn look(&mut self) {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.look_for_worktree_cleanup(cx)
            })
            .unwrap();
    }

    fn candidates(&mut self) -> Vec<u64> {
        self.root(|root, _| root.worktree_cleanup_candidates())
    }

    fn notifications(&mut self) -> Vec<String> {
        self.root(|root, _| {
            root.notification_log()
                .newest_first()
                .map(|logged| logged.notification.title.clone())
                .collect()
        })
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        let _ = self
            .window
            .update(&mut self.cx, |_, window, _| window.refresh());
        self.cx.run_until_parked();
        self.cx.debug_bounds(selector).is_some()
    }

    fn click(&mut self, selector: &'static str) {
        assert!(self.drawn(selector), "{selector}");
        let bounds = self.cx.debug_bounds(selector).unwrap();
        self.cx
            .simulate_click(bounds.center(), gpui::Modifiers::none());
    }
}

/// Off unless turned on: a candidate is marked and nothing is removed.
#[gpui::test]
fn the_app_cleans_up_nothing_by_itself_while_that_is_off(cx: &mut TestAppContext) {
    let mut benterm = open("", cx);
    let (task, worktree) = benterm.done_task();

    benterm.look();
    benterm.wait_until("the candidate", |benterm| benterm.candidates() == [task]);
    // Looked at again, as the window does every two minutes.
    benterm.look();
    benterm.cx.run_until_parked();

    assert!(worktree.is_dir());
    assert!(benterm.notifications().is_empty());
}

/// The kanban marks the candidate, and its button cleans it up: the
/// worktree goes, the branch stays, and a notification says so.
#[gpui::test]
fn the_button_of_the_kanban_cleans_up_and_keeps_the_branch(cx: &mut TestAppContext) {
    let mut benterm = open("", cx);
    let (task, worktree) = benterm.done_task();
    benterm.cx.simulate_keystrokes("cmd-shift-b");
    benterm.look();
    benterm.wait_until("the candidate", |benterm| benterm.candidates() == [task]);
    benterm.wait_until("the mark on the card", |benterm| {
        let board = benterm.root(|root, _| root.progress_board()).unwrap();
        board.read_with(&benterm.cx, |board, _| {
            board
                .cards()
                .iter()
                .any(|card| card.task == task && card.cleanable)
        })
    });

    benterm.click("kanban-clean-up");

    benterm.wait_until("the worktree to go", |_| !worktree.exists());
    let repo = benterm.repo.clone();
    let branches = git(&repo, &["branch", "--format=%(refname:short)"]);
    assert_eq!(
        branches.lines().collect::<Vec<_>>(),
        ["add-export-csv", "main"]
    );
    benterm.wait_until("the notification", |benterm| {
        benterm
            .notifications()
            .iter()
            .any(|title| title.contains("add-export-csv") && title.contains("片付けました"))
    });
    assert!(benterm.candidates().is_empty());
}

/// A file written after the task became a candidate: the button leaves
/// the worktree, and the notification says why.
#[gpui::test]
fn a_file_written_after_the_look_stops_the_button(cx: &mut TestAppContext) {
    let mut benterm = open("", cx);
    let (task, worktree) = benterm.done_task();
    benterm.cx.simulate_keystrokes("cmd-shift-b");
    benterm.look();
    benterm.wait_until("the candidate", |benterm| benterm.candidates() == [task]);

    std::fs::write(worktree.join("notes.md"), "later\n").unwrap();
    benterm.click("kanban-clean-up");

    benterm.wait_until("the notification", |benterm| {
        benterm
            .notifications()
            .iter()
            .any(|title| title.contains("片付けていません"))
    });
    assert!(worktree.join("notes.md").is_file());
}

/// A terminal whose working directory is in the worktree: started as
/// `benterm agent run --cwd WORKTREE` starts one, or as a pane of
/// another workspace.
fn start_in(benterm: &mut Benterm, worktree: &Path, behind: bool) {
    let cwd = Some(worktree.to_str().unwrap().to_owned());
    if behind {
        benterm
            .call(SpawnAgent {
                name: "child".into(),
                command: vec!["/bin/sh".into(), "-c".into(), "sleep 100".into()],
                cwd,
                ..SpawnAgent::default()
            })
            .unwrap();
    } else {
        benterm
            .call(CreateWorkspace {
                cwd,
                ..CreateWorkspace::default()
            })
            .unwrap();
    }
}

/// A terminal that started in the worktree after the task became a
/// candidate stops the button, and the next look drops the candidate.
fn a_terminal_in_the_worktree_keeps_it(behind: bool, cx: &mut TestAppContext) {
    let mut benterm = open("", cx);
    let (task, worktree) = benterm.done_task();
    benterm.cx.simulate_keystrokes("cmd-shift-b");
    benterm.look();
    benterm.wait_until("the candidate", |benterm| benterm.candidates() == [task]);

    start_in(&mut benterm, &worktree, behind);
    benterm.click("kanban-clean-up");

    benterm.wait_until("the notification", |benterm| {
        benterm.root(|root, _| {
            root.notification_log().newest_first().any(|logged| {
                let toast = &logged.notification;
                toast.title.contains("片付けていません")
                    && toast
                        .body
                        .as_deref()
                        .is_some_and(|body| body.contains("端末"))
            })
        })
    });
    assert!(worktree.is_dir());
    benterm.look();
    benterm.wait_until("no candidate", |benterm| benterm.candidates().is_empty());
    assert!(worktree.is_dir());
}

#[gpui::test]
fn an_agent_behind_the_window_in_the_worktree_keeps_it(cx: &mut TestAppContext) {
    a_terminal_in_the_worktree_keeps_it(true, cx);
}

#[gpui::test]
fn a_pane_of_another_workspace_in_the_worktree_keeps_it(cx: &mut TestAppContext) {
    a_terminal_in_the_worktree_keeps_it(false, cx);
}
