//! Agents across a restart: the session file keeps the name, the parent
//! and `outlive_parent` of an agent shown in a tab, and the names of the
//! children that ran behind the window. The next start makes the agent
//! in the tab a child of its parent's new pane again, and tells the
//! parent, as a report, which of its children were stopped by the
//! restart.
//!
//! The window is a real one, the requests come in over a real socket,
//! and every restored pane runs a made-up Claude Code that writes down
//! what it reads.

#[path = "../../benterm_agent/tests/scenes/mod.rs"]
#[allow(dead_code)]
mod scenes;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use benterm_ipc::{
    Client, ClientError, Method, PaneId as ApiPaneId, ReportToParent, ShowAgent, SpawnAgent,
};
use benterm_session::{
    Axis, Node, PaneAgent, RestrictedPane, Session, SessionOrder, Split, Tab, Terminal, Workspace,
};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, StartedTerminal, bind_keys, ipc};
use gpui::{TestAppContext, VisualTestContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(10);

struct App {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    socket: PathBuf,
    dir: tempfile::TempDir,
}

/// The idle screen of a made-up Claude Code, as a file in `dir`.
fn write_idle_screen(dir: &Path) {
    let scene = scenes::all()
        .into_iter()
        .find(|scene| scene.name.replace('/', "-") == "claude-idle")
        .expect("a scene of an idle Claude Code");
    let mut bytes = b"\x1b[H\x1b[2J".to_vec();
    bytes.extend_from_slice(scene.frames.last().unwrap().join("\r\n").as_bytes());
    std::fs::write(dir.join("claude-idle"), bytes).unwrap();
}

/// A made-up Claude Code that shows its idle screen, writes down its
/// variables, and appends every line it reads to `received-<pane id>`.
fn write_claude(dir: &Path) -> PathBuf {
    let bin = dir.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let path = bin.join("claude");
    let script = format!(
        "#!/bin/sh\ncd '{dir}'; env > env-$BENTERM_PANE_ID; cat claude-idle; stty -echo; \
         while read line; do echo \"$line\" >> received-$BENTERM_PANE_ID; done\n",
        dir = dir.display()
    );
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn open(cx: &mut TestAppContext, saved: Option<&Session>) -> App {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let dir = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    write_idle_screen(dir.path());
    let claude = write_claude(dir.path());
    let file = dir.path().join("session.json");
    if let Some(saved) = saved {
        std::fs::write(&file, saved.to_json().unwrap()).unwrap();
    }
    let socket = dir.path().join("benterm.sock");
    let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
    let pty = PtyConfig::command("/bin/sh", [claude]);
    let window = cx
        .update(|cx| {
            ipc::open_session_window(
                pty,
                start,
                Some(socket.clone()),
                Some(file),
                ConfigFeed::defaults(),
                cx,
            )
        })
        .unwrap();
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    App {
        window,
        cx: vcx,
        socket,
        dir,
    }
}

impl App {
    fn pass_time(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        std::thread::sleep(Duration::from_millis(20));
        self.cx.executor().advance_clock(Duration::from_millis(20));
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
            if let Ok(result) = answer.try_recv() {
                return result;
            }
            assert!(Instant::now() < deadline, "no answer before the timeout");
            self.pass_time();
        }
    }

    /// The id of the only pane of each tab of the first workspace.
    fn tab_panes(&mut self) -> Vec<u64> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                let tabs = root.tabs().read(cx);
                tabs.tabs()
                    .into_iter()
                    .map(|tab| tabs.grid(tab).unwrap().read(cx).panes()[0].get())
                    .collect()
            })
            .unwrap()
    }

    /// The name, pane, parent, place and `outlive_parent` of each agent.
    fn agents(&mut self) -> Vec<(String, u64, Option<u64>, bool, bool)> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.agents(cx)
                    .into_iter()
                    .map(|row| {
                        (
                            row.name,
                            row.pane.get(),
                            row.parent.map(|parent| parent.get()),
                            row.background,
                            row.outlive_parent,
                        )
                    })
                    .collect()
            })
            .unwrap()
    }

    fn received(&self, pane: u64) -> String {
        std::fs::read_to_string(self.dir.path().join(format!("received-{pane}")))
            .unwrap_or_default()
    }

    fn env(&mut self, pane: u64) -> String {
        let file = self.dir.path().join(format!("env-{pane}"));
        self.wait_until("the variables of the pane", |_| file.exists());
        std::fs::read_to_string(file).unwrap()
    }

    fn saved(&self) -> Option<Session> {
        let text = std::fs::read(self.dir.path().join("session.json")).ok()?;
        Session::from_json(&text).ok()
    }
}

fn leaf(node: &Node) -> &Terminal {
    match node {
        Node::Terminal(terminal) => terminal,
        _ => panic!("a terminal"),
    }
}

fn terminal(agent: Option<PaneAgent>, children_behind: &[&str]) -> Tab {
    Tab {
        name: None,
        focused_pane: 0,
        root: Node::Terminal(Terminal {
            agent,
            children_behind: children_behind.iter().map(|name| (*name).into()).collect(),
            ..Terminal::default()
        }),
    }
}

fn session(tabs: Vec<Tab>) -> Session {
    Session {
        selected_workspace: 0,
        workspaces_made: 1,
        folded_repositories: Vec::new(),
        folded_sections: Vec::new(),
        session_order: SessionOrder::Panes,
        rack_open: false,
        windows: Vec::new(),
        workspaces: vec![Workspace {
            task: None,
            parent: None,
            name: "Workspace 1".into(),
            color: Some(0),
            selected_tab: 0,
            tabs,
        }],
    }
}

fn child(name: &str, parent: usize, outlive_parent: bool) -> Option<PaneAgent> {
    Some(PaneAgent {
        name: name.into(),
        parent,
        outlive_parent,
    })
}

#[gpui::test]
fn an_agent_in_a_tab_is_saved_with_its_parent_and_a_child_behind_the_window_with_its_name(
    cx: &mut TestAppContext,
) {
    let mut app = open(cx, None);
    let parent = app.tab_panes()[0];
    let spawn = |name: &str, outlive_parent: bool| SpawnAgent {
        name: name.into(),
        command: vec!["/bin/sh".into(), "-c".into(), "sleep 100".into()],
        parent: Some(ApiPaneId::new(parent)),
        outlive_parent,
        ..SpawnAgent::default()
    };
    app.call(spawn("w1", true)).unwrap();
    app.call(spawn("w2", false)).unwrap();
    app.call(ShowAgent {
        agent: benterm_ipc::AgentTarget::Name("w1".into()),
        select: false,
    })
    .unwrap();

    app.wait_until("the agents in the session file", |app| {
        let Some(saved) = app.saved() else {
            return false;
        };
        let tabs = &saved.workspaces[0].tabs;
        tabs.len() == 2 && leaf(&tabs[1].root).agent.is_some()
    });
    let saved = app.saved().unwrap();
    let tabs = &saved.workspaces[0].tabs;
    assert_eq!(leaf(&tabs[0].root).agent, None);
    assert_eq!(leaf(&tabs[0].root).children_behind, ["w2"]);
    assert_eq!(leaf(&tabs[1].root).agent, child("w1", 0, true));
    assert!(leaf(&tabs[1].root).children_behind.is_empty());
    // The child was started without control, and is restored without.
    assert!(leaf(&tabs[1].root).restricted.is_some());
}

#[gpui::test]
fn a_restored_agent_is_the_child_of_its_parent_s_new_pane_and_the_parent_is_told(
    cx: &mut TestAppContext,
) {
    let mut restricted = terminal(child("w1", 0, true), &[]);
    if let Node::Terminal(terminal) = &mut restricted.root {
        terminal.restricted = Some(RestrictedPane::default());
    }
    let saved = session(vec![terminal(None, &["w2"]), restricted]);
    let mut app = open(cx, Some(&saved));
    let [parent, pane] = app.tab_panes()[..] else {
        panic!("two tabs");
    };

    assert_eq!(
        app.agents(),
        [("w1".into(), pane, Some(parent), false, true)]
    );
    // Both children are named to the parent, once each, as reports.
    app.wait_until("the parent is told of both children", |app| {
        app.received(parent).lines().count() >= 2
    });
    let received = app.received(parent);
    let lines: Vec<_> = received.lines().collect();
    assert_eq!(lines.len(), 2, "{received}");
    assert!(
        lines[0].starts_with(&format!("<benterm from=w1 pane={pane}> ")),
        "{received}"
    );
    assert!(lines[0].contains("restarted"), "{received}");
    assert!(
        lines[1].starts_with("<benterm from=w2 pane=0> "),
        "{received}"
    );
    assert!(lines[1].contains("not restored"), "{received}");
    assert_eq!(app.received(pane), "");

    // The restored child reports to its parent as before the restart.
    let accepted = app
        .call(ReportToParent {
            from: ApiPaneId::new(pane),
            text: "done again".into(),
            status: None,
        })
        .unwrap();
    assert_eq!(accepted.parent.map(ApiPaneId::get), Some(parent));
    app.wait_until("the report", |app| {
        app.received(parent).contains("done again")
    });

    // The parent link gives the child no control it did not have.
    let env = app.env(pane);
    assert!(env.contains("BENTERM_PANE_TOKEN="), "{env}");
    assert!(!env.contains("BENTERM_CONTROL_TOKEN="), "{env}");
}

#[gpui::test]
fn a_restored_child_ends_with_its_parent_unless_it_outlives_it(cx: &mut TestAppContext) {
    let parent = Node::Split(Split {
        axis: Axis::Horizontal,
        ratio: 0.5,
        first: Box::new(Node::Terminal(Terminal::default())),
        second: Box::new(Node::Terminal(Terminal::default())),
    });
    let saved = session(vec![
        Tab {
            name: None,
            focused_pane: 0,
            root: parent,
        },
        terminal(child("ends", 0, false), &[]),
        terminal(child("stays", 0, true), &[]),
    ]);
    let mut app = open(cx, Some(&saved));
    let names =
        |app: &mut App| -> Vec<String> { app.agents().into_iter().map(|agent| agent.0).collect() };
    assert_eq!(names(&mut app), ["ends", "stays"]);

    app.window
        .update(&mut app.cx, |root, window, cx| {
            // The first tab is on view, with the parent's pane focused.
            root.grid(cx)
                .update(cx, |grid, cx| grid.close_focused(window, cx));
        })
        .unwrap();

    app.wait_until("the child that does not outlive its parent ends", |app| {
        names(app) == ["stays"]
    });
}
