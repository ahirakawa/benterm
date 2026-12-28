//! With `crew_shelf` and `workspace_rack` both on, the workspace of a
//! task that a pane's program made with `task.create` is a child of that
//! pane: its sessions are cards on the shelf while the parent's
//! workspace is open, and it is neither a record of the rack nor in its
//! bundle. When the parent's pane is gone, the workspace is on the rack
//! again. The window keeps which pane made the workspace in its session.
//!
//! The window is a real one, the repository is a real one in a temporary
//! directory, and the agents are a made-up `claude` whose states come
//! from made-up hook events over the real socket.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use benterm_ipc::{
    Client, ClientError, CreateTask, Method, PaneId as ApiPaneId, ReportHook, SplitDirection,
    SplitPane,
};
use benterm_layout::{PaneId, WorkspaceId};
use benterm_terminal::PtyConfig;
use benterm_ui::session_rows::SessionState;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, StartedTerminal, bind_keys, ipc};
use gpui::{TestAppContext, VisualTestContext, WindowHandle, px, size};

const TIMEOUT: Duration = Duration::from_secs(10);

const REVIEWER: &str = r#"
name = "reviewer"
agent = "claude"
prompt = "差分を読んで指摘する"
"#;

struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
}

struct App {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    socket: PathBuf,
}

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
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

impl Place {
    /// A repository with one commit, and settings with the shelf, the
    /// rack and a role whose agent is the made-up claude.
    fn new(ui: &str) -> Self {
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
        let config = root.join("config");
        std::fs::create_dir_all(config.join("roles")).unwrap();
        std::fs::write(config.join("roles/reviewer.toml"), REVIEWER).unwrap();
        let trees = root.join("trees");
        std::fs::write(
            config.join("config.toml"),
            format!(
                "[worktrees]\ndirectory = {:?}\n\n[ui]\n{ui}",
                trees.to_str().unwrap()
            ),
        )
        .unwrap();
        std::fs::create_dir(root.join("fake")).unwrap();
        let claude = root.join("fake/claude");
        std::fs::write(
            &claude,
            "#!/bin/sh\n[ \"$1\" = --help ] && { echo '  --no-daemon'; exit 0; }\n\
             echo started\nexec sleep 100\n",
        )
        .unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self {
            _dir: dir,
            root,
            repo,
        }
    }

    fn open(&self, cx: &mut TestAppContext) -> App {
        cx.executor().allow_parking();
        cx.update(bind_keys);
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
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.simulate_resize(size(px(1600.), px(900.)));
        vcx.update(|window, _| window.activate_window());
        vcx.run_until_parked();
        let mut app = App {
            window,
            cx: vcx,
            socket,
        };
        app.pass_time();
        app
    }

    /// The request a program in `caller` makes for the task `name`.
    fn child(&self, name: &str, caller: Option<PaneId>) -> CreateTask {
        CreateTask {
            name: name.to_owned(),
            cwd: self.repo.to_str().unwrap().to_owned(),
            role: Some("reviewer".into()),
            caller: caller.map(|pane| ApiPaneId::new(pane.get())),
            ..CreateTask::default()
        }
    }
}

impl App {
    fn root<T>(&mut self, read: impl FnOnce(&BentermWindow, &gpui::App) -> T) -> T {
        self.window.read_with(&self.cx, read).unwrap()
    }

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

    fn draw(&mut self) {
        self.cx.run_until_parked();
        let _ = self
            .window
            .update(&mut self.cx, |_, window, _| window.refresh());
        self.cx.run_until_parked();
    }

    fn front(&mut self) -> PaneId {
        self.root(|root, cx| root.grid(cx).read(cx).focused())
    }

    fn selected(&mut self) -> WorkspaceId {
        self.root(|root, _| root.selected_workspace())
    }

    fn select(&mut self, id: WorkspaceId) {
        self.window
            .update(&mut self.cx, |root, window, cx| {
                root.select_workspace(id, window, cx)
            })
            .unwrap();
        self.draw();
    }

    /// Makes the task `request` asks for, and gives its workspace and
    /// the pane of its agent, which is made to be at work.
    fn make(&mut self, request: CreateTask) -> (WorkspaceId, PaneId) {
        let created = self.call(request).unwrap();
        let workspace = created.task.workspace.expect("the task has a workspace");
        let workspace = self
            .root(|root, _| root.workspaces())
            .into_iter()
            .find(|id| id.get() == workspace.get())
            .expect("the workspace is there");
        let pane = self.work(created.pane);
        (workspace, pane)
    }

    /// Makes the agent of the terminal `pane` at work, and gives its id.
    fn work(&mut self, pane: ApiPaneId) -> PaneId {
        let hook = ReportHook {
            pane,
            agent: "claude".into(),
            event: "UserPromptSubmit".into(),
            tool_name: None,
            notification_type: None,
            session_id: Some(format!("s{}", pane.get())),
            agent_id: None,
            tool_input: None,
            tool_response: None,
            ask: None,
        };
        self.call(hook).unwrap();
        self.wait_until("the agent at work", |app| {
            app.root(|root, cx| root.session_rows(cx))
                .iter()
                .any(|row| row.pane.get() == pane.get() && row.state == SessionState::Working)
        });
        self.root(|root, cx| root.session_rows(cx))
            .into_iter()
            .find(|row| row.pane.get() == pane.get())
            .unwrap()
            .pane
    }

    /// Every workspace the rack lists: its records and its bundle.
    fn on_rack(&mut self) -> (Vec<WorkspaceId>, Vec<WorkspaceId>) {
        self.draw();
        self.root(|root, cx| root.rack_workspaces(cx))
    }

    fn cards(&mut self) -> Vec<PaneId> {
        self.draw();
        self.root(|root, cx| root.shelf_cards(cx))
    }
}

const BOTH: &str = "crew_shelf = true\nworkspace_rack = true\n";

#[gpui::test]
fn two_children_of_a_pane_are_cards_on_the_shelf_of_its_workspace(cx: &mut TestAppContext) {
    let place = Place::new(BOTH);
    let mut app = place.open(cx);
    let home = app.selected();
    let parent = app.front();
    let (_, one) = app.make(place.child("one", Some(parent)));
    let (_, two) = app.make(place.child("two", Some(parent)));
    app.select(home);

    let cards = app.cards();
    assert!(cards.contains(&one), "{cards:?}");
    assert!(cards.contains(&two), "{cards:?}");
}

#[gpui::test]
fn the_workspaces_of_children_are_neither_on_the_rack_nor_in_its_bundle(cx: &mut TestAppContext) {
    let place = Place::new(BOTH);
    let mut app = place.open(cx);
    let home = app.selected();
    let parent = app.front();
    let (one, _) = app.make(place.child("one", Some(parent)));
    let (two, _) = app.make(place.child("two", Some(parent)));
    // A task nobody's pane asked for, as the user makes from the screen.
    let (mine, _) = app.make(place.child("mine", None));
    app.select(home);

    let (records, bundled) = app.on_rack();
    assert_eq!(records, [home, mine]);
    assert!(bundled.is_empty(), "{bundled:?}");
    assert!(!records.contains(&one) && !records.contains(&two));
}

#[gpui::test]
fn without_both_settings_the_workspaces_of_children_stay_on_the_rack(cx: &mut TestAppContext) {
    let place = Place::new("workspace_rack = true\ncrew_shelf = false\n");
    let mut app = place.open(cx);
    let home = app.selected();
    let parent = app.front();
    let (one, _) = app.make(place.child("one", Some(parent)));
    app.select(home);

    let (records, _) = app.on_rack();
    assert_eq!(records, [home, one]);
}

#[gpui::test]
fn closing_the_parents_pane_brings_the_workspaces_of_children_back(cx: &mut TestAppContext) {
    let place = Place::new(BOTH);
    let mut app = place.open(cx);
    let home = app.selected();
    let first = app.front();
    let parent = app
        .call(SplitPane {
            pane: ApiPaneId::new(first.get()),
            direction: SplitDirection::Right,
        })
        .unwrap();
    let parent = app
        .root(|root, cx| root.grid(cx).read(cx).panes())
        .into_iter()
        .find(|pane| pane.get() == parent.pane.get())
        .unwrap();
    let (one, child) = app.make(place.child("one", Some(parent)));
    app.select(home);
    assert_eq!(app.on_rack().0, [home]);

    app.window
        .update(&mut app.cx, |root, window, cx| {
            root.close_session(parent, window, cx)
        })
        .unwrap();
    app.wait_until("the parent's pane closed", |app| {
        app.root(|root, cx| root.grid(cx).read(cx).panes().len()) == 1
    });

    assert_eq!(app.on_rack().0, [home, one]);
    assert!(!app.cards().contains(&child));
}

#[gpui::test]
fn a_restart_keeps_which_pane_made_the_workspace(cx: &mut TestAppContext) {
    let place = Place::new(BOTH);
    let mut app = place.open(cx);
    let parent = app.front();
    app.make(place.child("one", Some(parent)));
    app.wait_until("the session saved with the child", |_| {
        std::fs::read(place.root.join("state/session.json"))
            .ok()
            .and_then(|text| benterm_session::Session::from_json(&text).ok())
            .is_some_and(|saved| saved.workspaces.get(1).is_some_and(|w| w.parent.is_some()))
    });
    app.cx.cx.quit();
    drop(app);

    let mut app = place.open(cx);
    let workspaces = app.root(|root, _| root.workspaces());
    assert_eq!(workspaces.len(), 2);
    let (home, child) = (workspaces[0], workspaces[1]);
    app.select(home);
    let parent = app.front();
    assert_eq!(
        app.root(|root, cx| root.workspace_parent(child, cx)),
        Some(parent)
    );
    assert_eq!(app.on_rack().0, [home]);
}
