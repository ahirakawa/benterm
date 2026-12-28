//! Moving the focused pane to another tab of its workspace, or to a new
//! tab, from the command palette. The pane keeps its id, its terminal and
//! its program, and splits the focused pane of the tab it goes to. A tab
//! left without panes closes, and the session is saved as the panes are
//! after the move.

use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use benterm_layout::{PaneId, TabId};
use benterm_session::{Axis, Node, Session, Split, Tab, Terminal, Workspace};
use benterm_terminal::PtyConfig;
use benterm_ui::session::open_session_window;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{
    BentermWindow, MoveToTab, MoveToTabOfItsOwn, SpawnTerminal, StartedTerminal, bind_keys,
};
use gpui::{TestAppContext, VisualTestContext, WindowHandle};

/// What the test shells show as their prompt.
const PROMPT: &str = "benterm-test$ ";

/// A temporary directory with its symbolic links resolved, with the
/// directories `a`, `b` and `c` for the panes and the place of the
/// session file.
struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
    file: PathBuf,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for name in ["a", "b", "c"] {
            fs::create_dir(root.join(name)).unwrap();
        }
        let file = root.join("state").join("session.json");
        Self {
            _dir: dir,
            root,
            file,
        }
    }

    fn path(&self, name: &str) -> String {
        self.root.join(name).to_str().unwrap().to_owned()
    }

    fn save(&self, session: &Session) {
        fs::create_dir_all(self.file.parent().unwrap()).unwrap();
        fs::write(&self.file, session.to_json().unwrap()).unwrap();
    }
}

/// Starts an interactive shell in the directory it is given, or in the
/// place without one.
fn shells(place: &Place) -> SpawnTerminal {
    let root = place.root.clone();
    Rc::new(move |_, theme, directory, size| {
        let mut pty = PtyConfig::command("/bin/sh", ["-i"]);
        pty.cwd = Some(directory.unwrap_or(&root).to_owned());
        pty.size = size;
        pty.env = vec![
            ("PS1".into(), PROMPT.into()),
            ("ENV".into(), "/dev/null".into()),
            ("HOME".into(), root.clone().into()),
        ];
        StartedTerminal::spawn(pty, theme)
    })
}

fn open(
    place: &Place,
    cx: &mut TestAppContext,
) -> (WindowHandle<BentermWindow>, VisualTestContext) {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let spawn = shells(place);
    let window = cx
        .update(|cx| open_session_window(spawn, ConfigFeed::defaults(), Some(&place.file), cx))
        .unwrap();
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    (window, vcx)
}

/// Lets the app run until `done` holds. The shells run in real time on
/// other threads, hence the polling.
fn wait_until(
    cx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting until {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn terminal(cwd: String) -> Node {
    Node::Terminal(Terminal {
        cwd: Some(cwd),
        ..Terminal::default()
    })
}

fn split(axis: Axis, first: Node, second: Node) -> Node {
    Node::Split(Split {
        axis,
        ratio: 0.0,
        first: Box::new(first),
        second: Box::new(second),
    })
}

fn tab(root: Node, focused_pane: usize) -> Tab {
    Tab {
        name: None,
        focused_pane,
        root,
    }
}

fn one_workspace(tabs: Vec<Tab>, selected_tab: usize) -> Session {
    Session {
        selected_workspace: 0,
        workspaces_made: 1,
        folded_repositories: Vec::new(),
        folded_sections: Vec::new(),
        session_order: benterm_session::SessionOrder::Panes,
        rack_open: false,
        windows: Vec::new(),
        workspaces: vec![Workspace {
            task: None,
            parent: None,
            name: "Workspace 1".into(),
            color: Some(0),
            selected_tab,
            tabs,
        }],
    }
}

/// The session the window would save now, without the keys of the
/// panes' scrollback and with every ratio 0.
fn session(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> Session {
    fn strip(node: &mut Node) {
        match node {
            Node::Terminal(terminal) => terminal.scrollback = None,
            Node::Browser(_) => {}
            Node::Split(split) => {
                split.ratio = 0.0;
                strip(&mut split.first);
                strip(&mut split.second);
            }
        }
    }
    let mut session = window
        .update(cx, |root, _, cx| root.session(cx))
        .expect("the window is open");
    let tabs = session.workspaces.iter_mut().flat_map(|w| &mut w.tabs);
    tabs.for_each(|tab| strip(&mut tab.root));
    // Where the window is, which these tests do not look at.
    session.windows.clear();
    session
}

fn tab_ids(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> Vec<TabId> {
    window
        .update(cx, |root, _, cx| root.tabs().read(cx).tabs())
        .unwrap()
}

/// The panes of each tab, from left to right.
fn panes_of_tabs(
    window: WindowHandle<BentermWindow>,
    cx: &mut VisualTestContext,
) -> Vec<Vec<PaneId>> {
    window
        .update(cx, |root, _, cx| {
            let tabs = root.tabs().read(cx);
            tabs.tabs()
                .into_iter()
                .map(|tab| tabs.grid(tab).unwrap().read(cx).panes())
                .collect()
        })
        .unwrap()
}

fn focused(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> PaneId {
    window
        .update(cx, |root, _, cx| root.grid(cx).read(cx).focused())
        .unwrap()
}

fn selected_tab(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> TabId {
    window
        .update(cx, |root, _, cx| root.tabs().read(cx).selected())
        .unwrap()
}

fn text(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> String {
    window
        .read_with(cx, |root, cx| root.terminal(cx).read(cx).text(None))
        .unwrap()
}

fn type_text(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext, typed: &str) {
    let sent = window
        .read_with(cx, |root, cx| root.terminal(cx).read(cx).send_text(typed))
        .unwrap();
    assert!(sent);
}

/// The process of the shell of the focused pane, as it tells.
fn shell_pid(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> u32 {
    wait_until(cx, "the shell prompts", |cx| {
        text(window, cx).contains(PROMPT.trim_end())
    });
    type_text(window, cx, "echo pid=$$\r");
    let mut pid = None;
    wait_until(cx, "the shell tells its process", |cx| {
        pid = text(window, cx)
            .lines()
            .find_map(|line| line.trim().strip_prefix("pid=")?.parse::<u32>().ok());
        pid.is_some()
    });
    pid.unwrap()
}

/// The names of the commands the palette shows, opened and closed again.
fn palette_names(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.simulate_keystrokes("cmd-k");
    cx.run_until_parked();
    let names = window
        .update(cx, |root, _, cx| {
            let palette = root.command_palette().expect("the palette is open");
            let shown = palette.read(cx).shown(cx);
            shown.into_iter().map(|command| command.name).collect()
        })
        .unwrap();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    names
}

fn moves(names: &[String]) -> Vec<&str> {
    names
        .iter()
        .map(String::as_str)
        .filter(|name| name.starts_with("Pane: Move To"))
        .collect()
}

/// Two tabs of one shell each, in `a` and in `b`; the first is selected.
fn two_tabs(place: &Place) -> Session {
    one_workspace(
        vec![
            tab(terminal(place.path("a")), 0),
            tab(terminal(place.path("b")), 0),
        ],
        0,
    )
}

#[gpui::test]
fn the_last_pane_moved_away_closes_its_tab_and_the_session_keeps_where_it_went(
    cx: &mut TestAppContext,
) {
    let place = Place::new();
    place.save(&two_tabs(&place));
    let (window, mut cx) = open(&place, cx);
    let panes = panes_of_tabs(window, &mut cx);
    let (moved, there) = (panes[0][0], panes[1][0]);
    let to = tab_ids(window, &mut cx)[1];

    cx.dispatch_action(MoveToTab(to));
    cx.run_until_parked();

    assert_eq!(panes_of_tabs(window, &mut cx), [vec![there, moved]]);
    assert_eq!(selected_tab(window, &mut cx), to);
    assert_eq!(focused(window, &mut cx), moved);
    let expected = one_workspace(
        vec![tab(
            split(
                Axis::Horizontal,
                terminal(place.path("b")),
                terminal(place.path("a")),
            ),
            1,
        )],
        0,
    );
    assert_eq!(session(window, &mut cx), expected);

    // Closing the window saves it, and the window made again from what
    // was saved has the panes where they went.
    assert!(cx.simulate_close());
    window
        .update(&mut cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    let (again, mut cx) = open(&place, &mut cx.cx);
    wait_until(&mut cx, "the window has the session saved", |cx| {
        session(again, cx) == expected
    });
}

#[gpui::test]
fn a_pane_moved_to_a_new_tab_keeps_its_id_its_program_and_its_screen(cx: &mut TestAppContext) {
    let place = Place::new();
    place.save(&one_workspace(
        vec![tab(
            split(
                Axis::Horizontal,
                terminal(place.path("a")),
                terminal(place.path("b")),
            ),
            1,
        )],
        0,
    ));
    let (window, mut cx) = open(&place, cx);
    let panes = panes_of_tabs(window, &mut cx);
    let (kept, moved) = (panes[0][0], panes[0][1]);
    let pid = shell_pid(window, &mut cx);
    let view = window
        .read_with(&cx, |root, cx| root.terminal(cx).entity_id())
        .unwrap();

    cx.dispatch_action(MoveToTabOfItsOwn);
    cx.run_until_parked();

    assert_eq!(panes_of_tabs(window, &mut cx), [vec![kept], vec![moved]]);
    assert_eq!(selected_tab(window, &mut cx), tab_ids(window, &mut cx)[1]);
    let same = window
        .read_with(&cx, |root, cx| root.terminal(cx).entity_id())
        .unwrap();
    assert_eq!(same, view, "the terminal was not made again");
    assert!(text(window, &mut cx).contains(&format!("pid={pid}")));
    // The same shell still runs and takes what is typed.
    assert_eq!(shell_pid(window, &mut cx), pid);
    let expected = one_workspace(
        vec![
            tab(terminal(place.path("a")), 0),
            tab(terminal(place.path("b")), 0),
        ],
        1,
    );
    assert_eq!(session(window, &mut cx), expected);
}

#[gpui::test]
fn the_palette_offers_the_other_tabs_and_a_new_tab_and_moves_the_pane(cx: &mut TestAppContext) {
    let place = Place::new();
    place.save(&two_tabs(&place));
    let (window, mut cx) = open(&place, cx);
    let label = window
        .update(&mut cx, |root, _, cx| {
            let tabs = root.tabs().read(cx);
            tabs.label(tabs.tabs()[1], cx)
        })
        .unwrap();

    // A pane alone in its tab may go to the other tab, and a tab of its
    // own would change nothing.
    let names = palette_names(window, &mut cx);
    assert_eq!(moves(&names), [format!("Pane: Move To Tab: {label}")]);

    cx.dispatch_action(benterm_ui::SplitRight);
    cx.run_until_parked();
    let names = palette_names(window, &mut cx);
    assert_eq!(
        moves(&names),
        [
            "Pane: Move To Tab Of Its Own".to_owned(),
            format!("Pane: Move To Tab: {label}"),
        ]
    );

    let moved = focused(window, &mut cx);
    cx.simulate_keystrokes("cmd-k");
    cx.simulate_input(&format!("move to tab: {label}"));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();

    let panes = panes_of_tabs(window, &mut cx);
    assert_eq!(panes.len(), 2);
    assert!(!panes[0].contains(&moved));
    assert_eq!(panes[1].last(), Some(&moved));
    assert_eq!(focused(window, &mut cx), moved);
}
