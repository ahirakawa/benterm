//! Cmd-Shift-T opens the pane or the tab closed last again, where it
//! was: with its splits, its directory, what it showed, the
//! conversation of its agent, and the address of its page.
//!
//! The agents here are scripts named `claude` early on the shells' PATH.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use benterm_agent::HookEvent;
use benterm_layout::PaneId;
use benterm_session::{Axis, Browser, Node, Session, Split, Tab, Terminal, Workspace};
use benterm_terminal::PtyConfig;
use benterm_ui::session::open_session_window;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, SpawnTerminal, StartedTerminal, bind_keys};
use gpui::{Bounds, Pixels, TestAppContext, VisualTestContext, WindowHandle};

/// What the test shells show as their prompt.
const PROMPT: &str = "benterm-test$ ";

const PAGE: &str = "http://127.0.0.1:8080/docs?page=2";

/// A temporary directory with its symbolic links resolved, with the
/// directories `a` and `b` for the panes, `bin` for the agents, and the
/// place of the session file.
struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
    file: PathBuf,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for name in ["a", "b", "bin"] {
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

    /// Puts an executable `claude` on the shells' PATH that runs `script`.
    fn claude(&self, script: &str) {
        let path = self.root.join("bin").join("claude");
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn save(&self, session: &Session) {
        fs::create_dir_all(self.file.parent().unwrap()).unwrap();
        fs::write(&self.file, session.to_json().unwrap()).unwrap();
    }
}

/// Starts an interactive shell with the place's `bin` first on its PATH,
/// in the directory it is given, or in the place without one.
fn shells(place: &Place) -> SpawnTerminal {
    let root = place.root.clone();
    let path = format!(
        "{}:{}",
        root.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    Rc::new(move |_, theme, directory, size| {
        let mut pty = PtyConfig::command("/bin/sh", ["-i"]);
        pty.cwd = Some(directory.unwrap_or(&root).to_owned());
        pty.size = size;
        pty.env = vec![
            ("PATH".into(), path.clone().into()),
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

fn split(axis: Axis, ratio: f64, first: Node, second: Node) -> Node {
    Node::Split(Split {
        axis,
        ratio,
        first: Box::new(first),
        second: Box::new(second),
    })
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

/// One tab: a shell in `a` at the left, and at the right a browser above
/// a shell in `b`, which is the focused pane.
fn three_panes(place: &Place) -> Session {
    one_workspace(
        vec![Tab {
            name: None,
            focused_pane: 2,
            root: split(
                Axis::Horizontal,
                0.4,
                terminal(place.path("a")),
                split(
                    Axis::Vertical,
                    0.5,
                    Node::Browser(Browser::at(PAGE)),
                    terminal(place.path("b")),
                ),
            ),
        }],
        0,
    )
}

/// The session the window would save now, without the keys of the
/// panes' scrollback and with every ratio 0: a closed pane comes back
/// at the size it had on the screen, which the tree keeps in whole
/// pixels.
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

fn without_ratios(mut session: Session) -> Session {
    fn strip(node: &mut Node) {
        if let Node::Split(split) = node {
            split.ratio = 0.0;
            strip(&mut split.first);
            strip(&mut split.second);
        }
    }
    let tabs = session.workspaces.iter_mut().flat_map(|w| &mut w.tabs);
    tabs.for_each(|tab| strip(&mut tab.root));
    session
}

/// Where the panes of the shown tab are, in tree order.
fn bounds(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
    cx.run_until_parked();
    window
        .update(cx, |root, _, cx| {
            let grid = root.grid(cx);
            let grid = grid.read(cx);
            grid.pane_bounds().into_iter().map(|(_, at)| at).collect()
        })
        .unwrap()
}

fn pane_count(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> usize {
    window
        .update(cx, |root, _, cx| root.grid(cx).read(cx).panes().len())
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

fn hook(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext, event: HookEvent) {
    window
        .update(cx, |root, _, cx| {
            let view = root.terminal(cx);
            view.update(cx, |view, cx| view.report_hook(&event, cx));
        })
        .unwrap();
}

#[gpui::test]
fn a_closed_pane_comes_back_in_its_place_at_its_size_and_in_its_directory(cx: &mut TestAppContext) {
    let place = Place::new();
    place.save(&three_panes(&place));
    let (window, mut cx) = open(&place, cx);
    let saved = without_ratios(three_panes(&place));
    wait_until(&mut cx, "the window has the saved session", |cx| {
        session(window, cx) == saved
    });
    let before = bounds(window, &mut cx);

    cx.simulate_keystrokes("cmd-w");
    wait_until(&mut cx, "the pane is closed", |cx| {
        pane_count(window, cx) == 2
    });
    cx.simulate_keystrokes("cmd-shift-t");

    wait_until(&mut cx, "the pane is back in its directory", |cx| {
        session(window, cx) == saved
    });
    assert_eq!(bounds(window, &mut cx), before);
}

#[gpui::test]
fn a_closed_browser_comes_back_at_its_address(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut saved = three_panes(&place);
    saved.workspaces[0].tabs[0].focused_pane = 1;
    place.save(&saved);
    let (window, mut cx) = open(&place, cx);
    let saved = without_ratios(saved);
    wait_until(&mut cx, "the window has the saved session", |cx| {
        session(window, cx) == saved
    });

    // The browser has the keyboard.
    cx.simulate_keystrokes("cmd-w");
    wait_until(&mut cx, "the browser is closed", |cx| {
        pane_count(window, cx) == 2
    });
    cx.simulate_keystrokes("cmd-shift-t");

    wait_until(&mut cx, "the browser is back at its address", |cx| {
        session(window, cx) == saved
    });
}

#[gpui::test]
fn a_closed_pane_shows_again_what_it_showed(cx: &mut TestAppContext) {
    let place = Place::new();
    place.save(&three_panes(&place));
    let (window, mut cx) = open(&place, cx);
    wait_until(&mut cx, "the shell prompts", |cx| {
        text(window, cx).contains(PROMPT.trim_end())
    });
    type_text(window, &mut cx, "echo shown-$((400+17))\r");
    wait_until(&mut cx, "the shell has run the command", |cx| {
        text(window, cx).contains("\nshown-417")
    });

    cx.simulate_keystrokes("cmd-w");
    wait_until(&mut cx, "the pane is closed", |cx| {
        pane_count(window, cx) == 2
    });
    cx.simulate_keystrokes("cmd-shift-t");

    wait_until(&mut cx, "the pane shows what it showed", |cx| {
        pane_count(window, cx) == 3 && text(window, cx).contains("\nshown-417")
    });
}

#[gpui::test]
fn the_conversation_of_a_closed_pane_is_taken_up_again_in_its_directory(cx: &mut TestAppContext) {
    let place = Place::new();
    let out = place.root.join("claude-was-run");
    place.claude(&format!(
        r#"printf '%s\n' "$PWD" "$@" > '{out}.part'; mv '{out}.part' '{out}'; sleep 100"#,
        out = out.display()
    ));
    place.save(&three_panes(&place));
    let (window, mut cx) = open(&place, cx);
    for name in ["SessionStart", "UserPromptSubmit"] {
        hook(
            window,
            &mut cx,
            HookEvent::new("claude", name).with_session("abc"),
        );
    }

    cx.simulate_keystrokes("cmd-w");
    wait_until(&mut cx, "the pane is closed", |cx| {
        pane_count(window, cx) == 2
    });
    assert!(!out.exists());
    cx.simulate_keystrokes("cmd-shift-t");

    wait_until(&mut cx, "claude has been run", |_| out.exists());
    let run = fs::read_to_string(&out).unwrap();
    assert_eq!(run, format!("{}\n--resume\nabc\n", place.path("b")));
}

/// Three tabs, of which the second, selected, has a name and two panes.
fn three_tabs(place: &Place) -> Session {
    one_workspace(
        vec![
            Tab {
                name: None,
                focused_pane: 0,
                root: terminal(place.path("a")),
            },
            Tab {
                name: Some("review".into()),
                focused_pane: 1,
                root: split(
                    Axis::Horizontal,
                    0.5,
                    terminal(place.path("a")),
                    terminal(place.path("b")),
                ),
            },
            Tab {
                name: None,
                focused_pane: 0,
                root: split(
                    Axis::Vertical,
                    0.5,
                    terminal(place.path("b")),
                    Node::Browser(Browser::at(PAGE)),
                ),
            },
        ],
        1,
    )
}

#[gpui::test]
fn closed_tabs_come_back_in_their_places_last_closed_first(cx: &mut TestAppContext) {
    let place = Place::new();
    place.save(&three_tabs(&place));
    let (window, mut cx) = open(&place, cx);
    let saved = without_ratios(three_tabs(&place));
    wait_until(&mut cx, "the window has the saved session", |cx| {
        session(window, cx) == saved
    });

    cx.simulate_keystrokes("cmd-alt-w");
    wait_until(&mut cx, "the other tabs are closed", |cx| {
        session(window, cx).workspaces[0].tabs.len() == 1
    });
    cx.simulate_keystrokes("cmd-shift-t");
    wait_until(&mut cx, "the tab closed last is back", |cx| {
        let session = session(window, cx);
        let tabs = &session.workspaces[0].tabs;
        tabs.len() == 2 && tabs[1] == saved.workspaces[0].tabs[2]
    });
    cx.simulate_keystrokes("cmd-shift-t");

    // The tab opened again is the selected one.
    let mut expected = saved.clone();
    expected.workspaces[0].selected_tab = 0;
    wait_until(&mut cx, "both tabs are back", |cx| {
        session(window, cx) == expected
    });
}

#[gpui::test]
fn a_tab_closed_with_its_last_pane_comes_back_with_its_name(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut saved = three_tabs(&place);
    saved.workspaces[0].tabs[1].root = terminal(place.path("b"));
    saved.workspaces[0].tabs[1].focused_pane = 0;
    place.save(&saved);
    let (window, mut cx) = open(&place, cx);
    let saved = without_ratios(saved);
    wait_until(&mut cx, "the window has the saved session", |cx| {
        session(window, cx) == saved
    });

    cx.simulate_keystrokes("cmd-w");
    wait_until(&mut cx, "the tab is closed", |cx| {
        session(window, cx).workspaces[0].tabs.len() == 2
    });
    cx.simulate_keystrokes("cmd-shift-t");

    wait_until(&mut cx, "the tab is back with its name", |cx| {
        session(window, cx) == saved
    });
}

#[gpui::test]
fn a_pane_whose_program_ended_is_not_opened_again(cx: &mut TestAppContext) {
    let place = Place::new();
    place.save(&three_panes(&place));
    let (window, mut cx) = open(&place, cx);
    wait_until(&mut cx, "the shell prompts", |cx| {
        text(window, cx).contains(PROMPT.trim_end())
    });

    type_text(window, &mut cx, "exit\r");
    wait_until(&mut cx, "the pane is closed", |cx| {
        pane_count(window, cx) == 2
    });
    cx.simulate_keystrokes("cmd-shift-t");
    cx.run_until_parked();

    assert_eq!(pane_count(window, &mut cx), 2);
}

fn kept(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> usize {
    cx.run_until_parked();
    window
        .read_with(cx, |root, _| root.kept_closed_count())
        .unwrap()
}

fn tab_count(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> usize {
    window
        .read_with(cx, |root, cx| root.tabs().read(cx).tabs().len())
        .unwrap()
}

#[gpui::test]
fn what_was_closed_is_dropped_ten_minutes_later_without_another_key(cx: &mut TestAppContext) {
    let place = Place::new();
    place.save(&three_panes(&place));
    let (window, mut cx) = open(&place, cx);
    cx.simulate_keystrokes("cmd-w");
    wait_until(&mut cx, "the pane is closed", |cx| {
        pane_count(window, cx) == 2
    });
    assert_eq!(kept(window, &mut cx), 1);

    cx.executor()
        .advance_clock(benterm_layout::KEEP_CLOSED_FOR - Duration::from_millis(1));
    assert_eq!(kept(window, &mut cx), 1);
    cx.executor().advance_clock(Duration::from_millis(1));
    assert_eq!(kept(window, &mut cx), 0);

    cx.simulate_keystrokes("cmd-shift-t");
    cx.run_until_parked();
    assert_eq!(pane_count(window, &mut cx), 2);
}

#[gpui::test]
fn only_the_last_ten_closed_are_kept(cx: &mut TestAppContext) {
    let place = Place::new();
    let tabs = (0..12)
        .map(|_| Tab {
            name: None,
            focused_pane: 0,
            root: terminal(place.path("a")),
        })
        .collect();
    place.save(&one_workspace(tabs, 0));
    let (window, mut cx) = open(&place, cx);
    wait_until(&mut cx, "the tabs are open", |cx| {
        tab_count(window, cx) == 12
    });

    cx.simulate_keystrokes("cmd-alt-w");
    wait_until(&mut cx, "the other tabs are closed", |cx| {
        tab_count(window, cx) == 1
    });
    assert_eq!(kept(window, &mut cx), benterm_layout::KEEP_CLOSED);
    for _ in 0..11 {
        cx.simulate_keystrokes("cmd-shift-t");
        cx.run_until_parked();
    }

    assert_eq!(tab_count(window, &mut cx), 11);
}

#[gpui::test]
fn what_was_closed_in_a_closed_workspace_is_dropped_and_the_one_before_opens(
    cx: &mut TestAppContext,
) {
    let place = Place::new();
    place.save(&three_panes(&place));
    let (window, mut cx) = open(&place, cx);
    cx.simulate_keystrokes("cmd-w");
    wait_until(&mut cx, "the pane is closed", |cx| {
        pane_count(window, cx) == 2
    });
    cx.simulate_keystrokes("cmd-n");
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-d");
    wait_until(&mut cx, "the new workspace is split", |cx| {
        pane_count(window, cx) == 2
    });
    cx.simulate_keystrokes("cmd-w");
    wait_until(&mut cx, "the pane is closed", |cx| {
        pane_count(window, cx) == 1
    });
    assert_eq!(kept(window, &mut cx), 2);

    window
        .update(&mut cx, |root, window, cx| {
            let second = root.workspaces()[1];
            root.close_workspace(second, window, cx);
        })
        .unwrap();
    assert_eq!(kept(window, &mut cx), 1);
    cx.simulate_keystrokes("cmd-shift-t");

    wait_until(&mut cx, "the pane of the first workspace is back", |cx| {
        pane_count(window, cx) == 3
    });
}

#[gpui::test]
fn what_was_closed_in_a_tab_that_closed_since_is_passed_over(cx: &mut TestAppContext) {
    let place = Place::new();
    let two = || Tab {
        name: None,
        focused_pane: 1,
        root: split(
            Axis::Horizontal,
            0.5,
            terminal(place.path("a")),
            terminal(place.path("b")),
        ),
    };
    place.save(&one_workspace(vec![two(), two()], 0));
    let (window, mut cx) = open(&place, cx);
    wait_until(&mut cx, "the tabs are open", |cx| {
        tab_count(window, cx) == 2
    });
    cx.simulate_keystrokes("cmd-w");
    wait_until(&mut cx, "a pane of the first tab is closed", |cx| {
        pane_count(window, cx) == 1
    });
    cx.simulate_keystrokes("cmd-}");
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-w");
    wait_until(&mut cx, "a pane of the second tab is closed", |cx| {
        pane_count(window, cx) == 1
    });
    // The second tab closes with its program, which is not kept.
    wait_until(&mut cx, "the shell prompts", |cx| {
        text(window, cx).contains(PROMPT.trim_end())
    });
    type_text(window, &mut cx, "exit\r");
    wait_until(&mut cx, "the second tab is closed", |cx| {
        tab_count(window, cx) == 1
    });

    cx.simulate_keystrokes("cmd-shift-t");

    wait_until(&mut cx, "the pane of the first tab is back", |cx| {
        pane_count(window, cx) == 2
    });
    assert_eq!(tab_count(window, &mut cx), 1);
    assert_eq!(kept(window, &mut cx), 0);
}

/// Whether the process `pid` runs, or has ended and is not reaped yet.
fn is_running(pid: u32) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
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

#[gpui::test]
fn the_terminal_of_a_closed_tab_is_let_go_and_its_program_ends(cx: &mut TestAppContext) {
    let place = Place::new();
    place.save(&three_tabs(&place));
    let (window, mut cx) = open(&place, cx);
    cx.simulate_keystrokes("cmd-{");
    cx.run_until_parked();
    let pid = shell_pid(window, &mut cx);
    let view = window
        .read_with(&cx, |root, cx| root.terminal(cx).downgrade())
        .unwrap();

    cx.simulate_keystrokes("cmd-w");

    wait_until(&mut cx, "the terminal is let go and its shell ends", |_| {
        view.upgrade().is_none() && !is_running(pid)
    });
    assert_eq!(kept(window, &mut cx), 1);
}

#[gpui::test]
fn the_terminal_of_a_closed_pane_is_let_go_and_its_program_ends(cx: &mut TestAppContext) {
    let place = Place::new();
    place.save(&three_panes(&place));
    let (window, mut cx) = open(&place, cx);
    let pid = shell_pid(window, &mut cx);
    let view = window
        .read_with(&cx, |root, cx| root.terminal(cx).downgrade())
        .unwrap();

    cx.simulate_keystrokes("cmd-w");

    wait_until(&mut cx, "the terminal is let go and its shell ends", |_| {
        view.upgrade().is_none() && !is_running(pid)
    });
    assert_eq!(kept(window, &mut cx), 1);
}

/// A window that serves the socket API, with its session in a place,
/// the settings of `config` and the roles of `roles`. Its shells have
/// the place's `bin` first on their PATH, where a made-up `claude`
/// writes down its arguments and its variables under the id of its
/// pane in `args`, and then waits as itself: it stays the agent in
/// front, as Claude Code does, when a test reports its first hook.
struct Served {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    socket: PathBuf,
    args: PathBuf,
    place: Place,
}

fn serve(cx: &mut TestAppContext, config: &str, roles: &[(&str, &str)]) -> Served {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let place = Place::new();
    let root = place.root.clone();
    let args = root.join("args");
    fs::create_dir(&args).unwrap();
    let config_dir = root.join("config");
    fs::create_dir_all(config_dir.join("roles")).unwrap();
    fs::write(config_dir.join("config.toml"), config).unwrap();
    for (name, text) in roles {
        fs::write(config_dir.join("roles").join(name), text).unwrap();
    }
    place.claude(&format!(
        "f={}/$BENTERM_PANE_ID\nenv > $f.env\nprintf '%s\\0' \"$@\" > $f.part && mv $f.part $f\nsleep 100",
        args.display()
    ));
    let mut pty = PtyConfig::command("/bin/sh", ["-i"]);
    pty.cwd = Some(root.clone());
    pty.env = vec![
        (
            "PATH".into(),
            format!("{}:/usr/bin:/bin", root.join("bin").display()).into(),
        ),
        ("PS1".into(), PROMPT.into()),
        ("ENV".into(), "/dev/null".into()),
        ("HOME".into(), root.clone().into()),
    ];
    let start: benterm_ui::ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
    // Only its owner may use the directory of the socket.
    let sockets = root.join("sockets");
    fs::create_dir(&sockets).unwrap();
    fs::set_permissions(&sockets, fs::Permissions::from_mode(0o700)).unwrap();
    let socket = sockets.join("benterm.sock");
    let feed = ConfigFeed::watch(&config_dir.join("config.toml"));
    let session = Some(root.join("state").join("session.json"));
    let window = cx
        .update(|cx| {
            benterm_ui::ipc::open_session_window(
                pty,
                start,
                Some(socket.clone()),
                session,
                feed,
                cx,
            )
        })
        .unwrap();
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    Served {
        window,
        cx: vcx,
        socket,
        args,
        place,
    }
}

impl Served {
    fn call<M>(&mut self, request: M) -> Result<M::Output, benterm_ipc::ClientError>
    where
        M: benterm_ipc::Method + Send + 'static,
        M::Output: Send + 'static,
    {
        let (sender, answer) = std::sync::mpsc::channel();
        let socket = self.socket.clone();
        std::thread::spawn(move || {
            let result = benterm_ipc::Client::connect(socket)
                .map_err(benterm_ipc::ClientError::Io)
                .and_then(|mut client| client.call(&request));
            let _ = sender.send(result);
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.cx.run_until_parked();
            if let Ok(result) = answer.recv_timeout(Duration::from_millis(5)) {
                return result;
            }
            assert!(Instant::now() < deadline, "no answer from the socket");
        }
    }

    fn focused(&mut self) -> u64 {
        self.window
            .read_with(&self.cx, |root, cx| root.grid(cx).read(cx).focused().get())
            .unwrap()
    }

    /// The arguments the made-up claude was started with in `pane`, once
    /// it has been.
    fn args_in(&mut self, pane: u64) -> Vec<String> {
        let file = self.args.join(pane.to_string());
        wait_until(&mut self.cx, "claude has been run", |_| file.exists());
        fs::read(&file)
            .unwrap()
            .split(|byte| *byte == 0)
            .filter(|arg| !arg.is_empty())
            .map(|arg| String::from_utf8(arg.to_vec()).unwrap())
            .collect()
    }

    fn env_in(&mut self, pane: u64) -> String {
        self.args_in(pane);
        fs::read_to_string(self.args.join(format!("{pane}.env"))).unwrap()
    }

    /// The leaf of the focused pane, as the session has it.
    fn focused_leaf(&mut self) -> Terminal {
        let session = session(self.window, &mut self.cx);
        let workspace = &session.workspaces[session.selected_workspace];
        let tab = &workspace.tabs[workspace.selected_tab];
        fn leaves(node: &Node, out: &mut Vec<Node>) {
            match node {
                Node::Split(split) => {
                    leaves(&split.first, out);
                    leaves(&split.second, out);
                }
                leaf => out.push(leaf.clone()),
            }
        }
        let mut found = Vec::new();
        leaves(&tab.root, &mut found);
        match &found[tab.focused_pane] {
            Node::Terminal(terminal) => terminal.clone(),
            _ => panic!("the focused pane is a terminal"),
        }
    }

    /// Starts an agent behind the window with `command` and shows it as
    /// the selected tab. Returns its pane.
    fn show_agent(&mut self, command: &[&str], control: bool) -> u64 {
        let pane = self
            .call(benterm_ipc::SpawnAgent {
                name: "w1".into(),
                command: command.iter().map(|arg| (*arg).to_owned()).collect(),
                cwd: Some(self.place.path("a")),
                control,
                ..benterm_ipc::SpawnAgent::default()
            })
            .expect("the agent starts")
            .pane;
        self.call(benterm_ipc::ShowAgent {
            agent: benterm_ipc::AgentTarget::Pane(pane),
            select: true,
        })
        .expect("the agent is shown");
        wait_until(&mut self.cx, "the agent has the keyboard", |cx| {
            self.window
                .read_with(cx, |root, cx| root.grid(cx).read(cx).focused().get())
                .unwrap()
                == pane.get()
        });
        pane.get()
    }

    /// Whether the shell of the focused pane has a credential of its own
    /// and none for the whole API, as it tells.
    fn shell_is_restricted(&mut self) -> bool {
        wait_until(&mut self.cx, "the shell prompts", |cx| {
            text(self.window, cx).contains(PROMPT.trim_end())
        });
        type_text(
            self.window,
            &mut self.cx,
            concat!(
                "printf 'pane-token:%s control-token:%s\\n' ",
                "\"${BENTERM_PANE_TOKEN:+present}\" \"${BENTERM_CONTROL_TOKEN:+present}\"\r"
            ),
        );
        let mut told = None;
        wait_until(&mut self.cx, "the shell tells its credentials", |cx| {
            told = text(self.window, cx)
                .lines()
                .map(str::trim)
                .find(|line| line.starts_with("pane-token:") && !line.contains('%'))
                .map(str::to_owned);
            told.is_some()
        });
        told.as_deref() == Some("pane-token:present control-token:")
    }
}

const REVIEWER: &str = r#"
name = "reviewer"
agent = "claude"
model = "opus"
permission_mode = "auto"
prompt = "差分を読んで指摘する"
"#;

#[gpui::test]
fn a_role_s_pane_comes_back_with_its_role_and_without_control(cx: &mut TestAppContext) {
    let mut app = serve(cx, "", &[("reviewer.toml", REVIEWER)]);
    app.window
        .update(&mut app.cx, |root, window, cx| {
            root.launch_role("reviewer", window, cx)
        })
        .unwrap();
    let first = app.focused();
    app.args_in(first);
    hook(
        app.window,
        &mut app.cx,
        HookEvent::new("claude", "SessionStart").with_session("abc"),
    );

    app.cx.simulate_keystrokes("cmd-w");
    wait_until(&mut app.cx, "the role's tab is closed", |cx| {
        tab_count(app.window, cx) == 1
    });
    app.cx.simulate_keystrokes("cmd-shift-t");
    wait_until(&mut app.cx, "the role's tab is back", |cx| {
        tab_count(app.window, cx) == 2
    });

    let again = app.focused();
    assert_ne!(again, first);
    assert_eq!(
        app.args_in(again),
        [
            "--model",
            "opus",
            "--permission-mode",
            "auto",
            "--resume",
            "abc"
        ]
    );
    let env = app.env_in(again);
    assert!(
        env.lines()
            .any(|line| line.starts_with("BENTERM_PANE_TOKEN="))
    );
    assert!(
        !env.lines()
            .any(|line| line.starts_with("BENTERM_CONTROL_TOKEN="))
    );
    assert_eq!(
        app.focused_leaf().restricted,
        Some(benterm_session::RestrictedPane {
            role: Some("reviewer".into())
        })
    );
}

#[gpui::test]
fn a_child_without_control_comes_back_as_a_shell_without_control(cx: &mut TestAppContext) {
    let mut app = serve(cx, "", &[]);
    let claude = app.place.root.join("bin/claude");
    let child = app.show_agent(
        &[claude.to_str().unwrap(), "--permission-mode", "plan"],
        false,
    );
    app.args_in(child);
    hook(
        app.window,
        &mut app.cx,
        HookEvent::new("claude", "SessionStart").with_session("abc"),
    );

    app.cx.simulate_keystrokes("cmd-w");
    wait_until(&mut app.cx, "the child's tab is closed", |cx| {
        tab_count(app.window, cx) == 1
    });
    app.cx.simulate_keystrokes("cmd-shift-t");
    wait_until(&mut app.cx, "the child's tab is back", |cx| {
        tab_count(app.window, cx) == 2
    });

    let again = app.focused();
    assert!(app.shell_is_restricted());
    // Its conversation is not taken up without the arguments it had.
    assert!(!app.args.join(again.to_string()).exists());
    let leaf = app.focused_leaf();
    assert_eq!(
        leaf.restricted,
        Some(benterm_session::RestrictedPane::default())
    );
    assert_eq!(leaf.cwd, Some(app.place.path("a")));
}

#[gpui::test]
fn a_child_started_with_its_own_command_comes_back_as_a_shell(cx: &mut TestAppContext) {
    let mut app = serve(cx, "", &[]);
    let claude = app.place.root.join("bin/claude");
    let child = app.show_agent(
        &[claude.to_str().unwrap(), "--permission-mode", "plan"],
        true,
    );
    app.args_in(child);
    hook(
        app.window,
        &mut app.cx,
        HookEvent::new("claude", "SessionStart").with_session("abc"),
    );

    app.cx.simulate_keystrokes("cmd-w");
    wait_until(&mut app.cx, "the child's tab is closed", |cx| {
        tab_count(app.window, cx) == 1
    });
    app.cx.simulate_keystrokes("cmd-shift-t");
    wait_until(&mut app.cx, "the child's tab is back", |cx| {
        tab_count(app.window, cx) == 2
    });

    let again = app.focused();
    wait_until(&mut app.cx, "the shell prompts", |cx| {
        text(app.window, cx).contains(PROMPT.trim_end())
    });
    // A claude typed in first would hold the command back.
    type_text(app.window, &mut app.cx, "echo ran-$((1+1))\r");
    wait_until(&mut app.cx, "the shell runs a command", |cx| {
        text(app.window, cx).contains("\nran-2")
    });
    assert!(!app.args.join(again.to_string()).exists());
    assert_eq!(app.focused_leaf().cwd, Some(app.place.path("a")));
}

#[gpui::test]
fn an_agent_closed_through_the_socket_is_not_kept(cx: &mut TestAppContext) {
    let mut app = serve(cx, "", &[]);
    let child = app.show_agent(&["/bin/sh", "-c", "sleep 100"], false);

    app.call(benterm_ipc::KillAgent {
        agent: benterm_ipc::AgentTarget::Pane(benterm_ipc::PaneId::new(child)),
    })
    .expect("the agent is closed");
    wait_until(&mut app.cx, "the agent's tab is closed", |cx| {
        tab_count(app.window, cx) == 1
    });

    assert_eq!(kept(app.window, &mut app.cx), 0);
    app.cx.simulate_keystrokes("cmd-shift-t");
    app.cx.run_until_parked();
    assert_eq!(tab_count(app.window, &mut app.cx), 1);
}

#[gpui::test]
fn without_rows_to_keep_a_closed_pane_comes_back_without_what_it_showed(cx: &mut TestAppContext) {
    let mut app = serve(cx, "[session]\nscrollback_lines = 0\n", &[]);
    let (window, cx) = (app.window, &mut app.cx);
    cx.simulate_keystrokes("cmd-d");
    wait_until(cx, "the pane is split", |cx| pane_count(window, cx) == 2);
    wait_until(cx, "the shell prompts", |cx| {
        text(window, cx).contains(PROMPT.trim_end())
    });
    type_text(window, cx, "echo shown-$((400+17))\r");
    wait_until(cx, "the shell has run the command", |cx| {
        text(window, cx).contains("\nshown-417")
    });

    cx.simulate_keystrokes("cmd-w");
    wait_until(cx, "the pane is closed", |cx| pane_count(window, cx) == 1);
    cx.simulate_keystrokes("cmd-shift-t");
    wait_until(cx, "the pane is back and its shell prompts", |cx| {
        pane_count(window, cx) == 2 && text(window, cx).contains(PROMPT.trim_end())
    });

    assert!(!text(window, cx).contains("shown-417"));
}

fn focused(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> PaneId {
    cx.run_until_parked();
    window
        .read_with(cx, |root, cx| root.grid(cx).read(cx).focused())
        .unwrap()
}

fn in_copy_mode(window: WindowHandle<BentermWindow>, cx: &mut VisualTestContext) -> bool {
    window
        .read_with(cx, |root, cx| root.terminal(cx).read(cx).is_in_copy_mode())
        .unwrap()
}

/// One tab: a shell in `a` at the left and a shell in `b` at the right,
/// which is the focused pane.
fn two_shells(place: &Place) -> Session {
    one_workspace(
        vec![Tab {
            name: None,
            focused_pane: 1,
            root: split(
                Axis::Horizontal,
                0.5,
                terminal(place.path("a")),
                terminal(place.path("b")),
            ),
        }],
        0,
    )
}

const BACK: &str = "cmd-alt-[";
const FORWARD: &str = "cmd-alt-]";

#[gpui::test]
fn pane_history_passes_over_the_closed_pane_and_counts_the_reopened_one_as_a_new_visit(
    cx: &mut TestAppContext,
) {
    let place = Place::new();
    place.save(&two_shells(&place));
    let (window, mut cx) = open(&place, cx);
    wait_until(&mut cx, "both panes are open", |cx| {
        pane_count(window, cx) == 2
    });
    let right = focused(window, &mut cx);
    cx.simulate_keystrokes("cmd-alt-left");
    let left = focused(window, &mut cx);
    assert_ne!(left, right);
    cx.simulate_keystrokes("cmd-alt-right");
    assert_eq!(focused(window, &mut cx), right);

    cx.simulate_keystrokes("cmd-w");
    wait_until(&mut cx, "the pane is closed", |cx| {
        pane_count(window, cx) == 1
    });
    assert_eq!(focused(window, &mut cx), left);
    cx.simulate_keystrokes("cmd-shift-t");
    wait_until(&mut cx, "the pane is back", |cx| {
        pane_count(window, cx) == 2
    });
    let reopened = focused(window, &mut cx);
    assert_ne!(reopened, left);
    assert_ne!(reopened, right, "the reopened pane has a new id");

    // Back and forward go only between the open panes: the closed one is
    // no longer in the history, and the reopened one is the last visit.
    cx.simulate_keystrokes(BACK);
    assert_eq!(focused(window, &mut cx), left);
    cx.simulate_keystrokes(BACK);
    assert_eq!(focused(window, &mut cx), left);
    cx.simulate_keystrokes(FORWARD);
    assert_eq!(focused(window, &mut cx), reopened);
    cx.simulate_keystrokes(FORWARD);
    assert_eq!(focused(window, &mut cx), reopened);
}

#[gpui::test]
fn pane_history_goes_back_from_a_reopened_tab_and_forward_to_it(cx: &mut TestAppContext) {
    let place = Place::new();
    place.save(&one_workspace(
        vec![
            Tab {
                name: None,
                focused_pane: 0,
                root: terminal(place.path("a")),
            },
            Tab {
                name: None,
                focused_pane: 0,
                root: terminal(place.path("b")),
            },
        ],
        1,
    ));
    let (window, mut cx) = open(&place, cx);
    wait_until(&mut cx, "both tabs are open", |cx| {
        tab_count(window, cx) == 2
    });
    let closed = focused(window, &mut cx);
    cx.simulate_keystrokes("cmd-1");
    let first = focused(window, &mut cx);
    cx.simulate_keystrokes("cmd-2");
    assert_eq!(focused(window, &mut cx), closed);

    cx.simulate_keystrokes("cmd-w");
    wait_until(&mut cx, "the tab is closed", |cx| {
        tab_count(window, cx) == 1
    });
    assert_eq!(focused(window, &mut cx), first);
    cx.simulate_keystrokes("cmd-shift-t");
    wait_until(&mut cx, "the tab is back", |cx| tab_count(window, cx) == 2);
    let reopened = focused(window, &mut cx);
    assert_ne!(
        reopened, closed,
        "the pane of the reopened tab has a new id"
    );

    cx.simulate_keystrokes(BACK);
    assert_eq!(focused(window, &mut cx), first);
    cx.simulate_keystrokes(BACK);
    assert_eq!(focused(window, &mut cx), first);
    cx.simulate_keystrokes(FORWARD);
    assert_eq!(focused(window, &mut cx), reopened);
}

#[gpui::test]
fn a_pane_closed_in_copy_mode_comes_back_out_of_it_with_what_it_showed(cx: &mut TestAppContext) {
    let place = Place::new();
    place.save(&two_shells(&place));
    let (window, mut cx) = open(&place, cx);
    wait_until(&mut cx, "the shell prompts", |cx| {
        text(window, cx).contains(PROMPT.trim_end())
    });
    type_text(window, &mut cx, "echo shown-$((400+17))\r");
    wait_until(&mut cx, "the shell has run the command", |cx| {
        text(window, cx).contains("\nshown-417")
    });
    cx.simulate_keystrokes("cmd-shift-c");
    cx.run_until_parked();
    assert!(in_copy_mode(window, &mut cx));

    // Command keys that are bound still work in copy mode.
    cx.simulate_keystrokes("cmd-w");
    wait_until(&mut cx, "the pane is closed", |cx| {
        pane_count(window, cx) == 1
    });
    cx.simulate_keystrokes("cmd-shift-t");
    wait_until(&mut cx, "the pane is back with what it showed", |cx| {
        pane_count(window, cx) == 2 && text(window, cx).contains("\nshown-417")
    });

    assert!(!in_copy_mode(window, &mut cx));
    // Keys go to the shell again.
    cx.simulate_input("echo again-$((1+1))");
    cx.simulate_keystrokes("enter");
    wait_until(&mut cx, "the shell has run the typed command", |cx| {
        text(window, cx).contains("\nagain-2")
    });
}

#[gpui::test]
fn cmd_shift_t_reopens_from_a_pane_in_copy_mode(cx: &mut TestAppContext) {
    let place = Place::new();
    place.save(&two_shells(&place));
    let (window, mut cx) = open(&place, cx);
    wait_until(&mut cx, "both panes are open", |cx| {
        pane_count(window, cx) == 2
    });
    cx.simulate_keystrokes("cmd-w");
    wait_until(&mut cx, "the pane is closed", |cx| {
        pane_count(window, cx) == 1
    });
    cx.simulate_keystrokes("cmd-shift-c");
    cx.run_until_parked();
    assert!(in_copy_mode(window, &mut cx));

    cx.simulate_keystrokes("cmd-shift-t");
    wait_until(&mut cx, "the pane is back", |cx| {
        pane_count(window, cx) == 2
    });
    assert_eq!(kept(window, &mut cx), 0);
}

#[gpui::test]
fn cmd_shift_t_is_apart_from_copy_mode_and_the_new_tab(cx: &mut TestAppContext) {
    let place = Place::new();
    place.save(&two_shells(&place));
    let (window, mut cx) = open(&place, cx);
    wait_until(&mut cx, "both panes are open", |cx| {
        pane_count(window, cx) == 2
    });
    cx.simulate_keystrokes("cmd-w");
    wait_until(&mut cx, "the pane is closed", |cx| {
        pane_count(window, cx) == 1
    });
    assert_eq!(kept(window, &mut cx), 1);

    // Cmd-Shift-C enters copy mode and opens nothing.
    cx.simulate_keystrokes("cmd-shift-c");
    cx.run_until_parked();
    assert!(in_copy_mode(window, &mut cx));
    assert_eq!(pane_count(window, &mut cx), 1);
    assert_eq!(kept(window, &mut cx), 1);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!in_copy_mode(window, &mut cx));

    // Cmd-T opens a new tab and leaves the closed pane kept.
    cx.simulate_keystrokes("cmd-t");
    wait_until(&mut cx, "the new tab is open", |cx| {
        tab_count(window, cx) == 2
    });
    assert_eq!(pane_count(window, &mut cx), 1);
    assert_eq!(kept(window, &mut cx), 1);

    // Cmd-Shift-T opens the closed pane in its tab, and does not enter
    // copy mode.
    cx.simulate_keystrokes("cmd-shift-t");
    wait_until(&mut cx, "the pane is back in its tab", |cx| {
        pane_count(window, cx) == 2
    });
    assert_eq!(kept(window, &mut cx), 0);
    assert_eq!(tab_count(window, &mut cx), 2);
    assert!(!in_copy_mode(window, &mut cx));
}
