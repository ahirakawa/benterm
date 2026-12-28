//! The search of all panes: Cmd-Shift-F, the command palette and the
//! Edit menu open it; it lists the lines found in the terminals of every
//! pane of every tab and workspace, their scrollback too, under the names
//! of the workspace, the tab and the pane; choosing a line goes to its
//! pane and shows the line.

use std::time::{Duration, Instant};

use benterm_layout::{PaneId, TabId, WorkspaceId};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{
    BentermWindow, PaneSearchResult, SearchAllPanes, TerminalView, bind_keys, open_terminal_window,
};
use gpui::{Entity, TestAppContext, VisualTestContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(10);

/// What every pane runs: a line with `needle` that the lines after it
/// push up into the scrollback, then `READY`, and then whatever it is
/// sent, printed back once. The echo is off before `READY`, so a line
/// sent right after it is not shown twice.
const SCRIPT: &str = "printf 'the needle at the top\\r\\n'; \
    i=0; while [ $i -lt 200 ]; do printf 'filler %d\\r\\n' $i; i=$((i + 1)); done; \
    stty -echo; printf 'READY\\r\\n'; exec cat";

struct Harness {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
}

/// Where a pane is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Place {
    workspace: WorkspaceId,
    tab: TabId,
    pane: PaneId,
}

impl Harness {
    fn open(cx: &mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let pty = PtyConfig::command("/bin/sh", ["-c", SCRIPT]);
        let window = cx
            .update(|cx| open_terminal_window(pty, ConfigFeed::defaults(), cx))
            .unwrap();
        let mut harness = Self {
            window,
            cx: VisualTestContext::from_window(window.into(), cx),
        };
        harness.cx.update(|window, _| window.activate_window());
        harness.wait_ready();
        harness
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.cx.run_until_parked();
            if done(self) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting until {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn place(&mut self) -> Place {
        self.cx.run_until_parked();
        self.window
            .update(&mut self.cx, |root, _, cx| Place {
                workspace: root.selected_workspace(),
                tab: root.tabs().read(cx).selected(),
                pane: root.grid(cx).read(cx).focused(),
            })
            .unwrap()
    }

    fn terminal(&mut self) -> Entity<TerminalView> {
        self.window
            .update(&mut self.cx, |root, _, cx| root.terminal(cx))
            .unwrap()
    }

    /// Waits until the focused pane has printed all its lines.
    fn wait_ready(&mut self) {
        let terminal = self.terminal();
        self.wait_until("the pane is ready", |h| {
            terminal.read_with(&h.cx, |view, _| view.text(None).contains("READY"))
        });
    }

    /// Sends `text` and a line end to the focused pane, and waits until
    /// it shows.
    fn print(&mut self, text: &str) {
        let terminal = self.terminal();
        terminal.read_with(&self.cx, |view, _| {
            assert!(view.send_text(&format!("{text}\r")))
        });
        self.wait_until("the text shows", |h| {
            terminal.read_with(&h.cx, |view, _| view.text(None).contains(text))
        });
    }

    fn is_open(&mut self) -> bool {
        self.window
            .update(&mut self.cx, |root, _, _| root.pane_search().is_some())
            .unwrap()
    }

    /// Types `query` into the open search and waits until it has
    /// searched every pane.
    fn search(&mut self, query: &str) -> Vec<PaneSearchResult> {
        self.cx.simulate_input(query);
        self.wait_until("the search has ended", |h| {
            h.window
                .update(&mut h.cx, |root, _, cx| {
                    let search = root.pane_search().expect("the search is open");
                    let search = search.read(cx);
                    search.query() == query && !search.is_searching()
                })
                .unwrap()
        });
        self.results()
    }

    fn results(&mut self) -> Vec<PaneSearchResult> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.pane_search()
                    .expect("the search is open")
                    .read(cx)
                    .results()
                    .to_vec()
            })
            .unwrap()
    }

    fn selected(&mut self) -> Option<usize> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.pane_search()
                    .expect("the search is open")
                    .read(cx)
                    .selected()
            })
            .unwrap()
    }

    /// What the window shows a workspace, a tab and a pane by.
    fn names(&mut self, place: Place) -> (String, String, String) {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                let tabs = root.workspace_tabs(place.workspace).unwrap();
                let tabs = tabs.read(cx);
                let pane = tabs
                    .grid(place.tab)
                    .unwrap()
                    .read(cx)
                    .short_name(place.pane, cx)
                    .unwrap_or_else(|| "Terminal".to_owned());
                (
                    root.workspace_label(place.workspace, cx).unwrap(),
                    tabs.label(place.tab, cx),
                    pane,
                )
            })
            .unwrap()
    }

    fn terminal_has_keyboard(&mut self) -> bool {
        let handle = self
            .terminal()
            .read_with(&self.cx, |view, _| view.focus_handle().clone());
        self.cx.update(|window, _| handle.is_focused(window))
    }
}

/// A window with a pane in its first tab, one in a second tab, and one in
/// a second workspace, each of which printed a word of its own. The
/// second workspace is on view.
fn three_places(cx: &mut TestAppContext) -> (Harness, [Place; 3]) {
    let mut h = Harness::open(cx);
    h.print("alpha-word");
    let first = h.place();
    h.keys("cmd-t");
    h.wait_ready();
    h.print("beta-word");
    let second = h.place();
    h.keys("cmd-n");
    h.wait_ready();
    h.print("gamma-word");
    let third = h.place();
    assert_ne!(first.tab, second.tab);
    assert_ne!(second.workspace, third.workspace);
    (h, [first, second, third])
}

#[gpui::test]
fn cmd_shift_f_opens_the_search_and_escape_gives_the_keyboard_back(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx);
    h.keys("cmd-shift-f");
    assert!(h.is_open());
    assert!(!h.terminal_has_keyboard());
    h.keys("escape");
    assert!(!h.is_open());
    assert!(h.terminal_has_keyboard());
}

#[gpui::test]
fn the_command_palette_opens_the_search(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx);
    h.keys("cmd-k");
    h.cx.simulate_input("search all panes");
    h.keys("enter");
    assert!(h.is_open());
    assert!(!h.terminal_has_keyboard());
}

#[gpui::test]
fn the_action_of_the_menu_item_opens_the_search(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx);
    h.cx.dispatch_action(SearchAllPanes);
    h.cx.run_until_parked();
    assert!(h.is_open());
}

#[gpui::test]
fn lines_of_every_tab_and_workspace_are_listed_with_their_names(cx: &mut TestAppContext) {
    let (mut h, places) = three_places(cx);
    h.keys("cmd-shift-f");

    let found = h.search("needle");
    let panes: Vec<PaneId> = found.iter().map(|result| result.pane).collect();
    assert_eq!(panes, places.map(|place| place.pane));
    for (result, place) in found.iter().zip(places) {
        // The line has gone up into the scrollback.
        assert_eq!(result.text, "the needle at the top");
        assert_eq!(result.ranges.len(), 1);
        assert_eq!(result.ranges[0], 4..10);
        let (workspace, tab, pane) = h.names(place);
        assert_eq!(
            (
                result.workspace.as_str(),
                result.tab.as_str(),
                result.pane_name.as_str()
            ),
            (workspace.as_str(), tab.as_str(), pane.as_str())
        );
    }
}

#[gpui::test]
fn only_the_panes_that_have_the_text_are_listed(cx: &mut TestAppContext) {
    let (mut h, places) = three_places(cx);
    h.keys("cmd-shift-f");
    let found = h.search("BETA-word");
    assert_eq!(found.len(), 1, "found: {found:#?}");
    assert_eq!(found[0].pane, places[1].pane);
    assert_eq!(found[0].text, "beta-word");
}

#[gpui::test]
fn choosing_a_line_goes_to_its_pane_and_shows_the_line(cx: &mut TestAppContext) {
    let (mut h, places) = three_places(cx);
    h.keys("cmd-shift-f");
    let found = h.search("needle");
    assert_eq!(h.selected(), Some(0));
    let first = h
        .window
        .update(&mut h.cx, |root, _, cx| {
            let tabs = root.workspace_tabs(places[0].workspace).unwrap();
            let grid = tabs.read(cx).grid(places[0].tab).unwrap().clone();
            grid.read(cx).terminal(places[0].pane).unwrap().clone()
        })
        .unwrap();
    let shown_before = first.read_with(&h.cx, |view, _| {
        let index = found[0].line - view.screen().scrollback_evicted;
        view.visible_lines().contains(&(index as usize))
    });
    assert!(!shown_before, "the line found is above the view at first");
    // The first line is that of the pane in the first tab of the
    // workspace not on view.
    h.keys("enter");
    assert!(!h.is_open());
    assert_eq!(h.place(), places[0]);
    assert!(h.terminal_has_keyboard());
    let terminal = h.terminal();
    let shown = terminal.read_with(&h.cx, |view, _| {
        let index = found[0].line - view.screen().scrollback_evicted;
        view.visible_lines().contains(&(index as usize))
    });
    assert!(shown, "the line found is on view");
}

#[gpui::test]
fn the_arrows_choose_another_line(cx: &mut TestAppContext) {
    let (mut h, places) = three_places(cx);
    h.keys("cmd-shift-f");
    h.search("needle");
    h.keys("down");
    assert_eq!(h.selected(), Some(1));
    h.keys("down down");
    assert_eq!(
        h.selected(),
        Some(2),
        "the selection stops at the last line"
    );
    h.keys("up");
    h.keys("enter");
    assert_eq!(h.place(), places[1]);
}

#[gpui::test]
fn nothing_found_is_said(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx);
    h.keys("cmd-shift-f");
    assert!(h.search("no-such-text").is_empty());
    let message = h
        .window
        .update(&mut h.cx, |root, _, cx| {
            root.pane_search().unwrap().read(cx).message()
        })
        .unwrap();
    assert_eq!(message.as_deref(), Some("見つかりません"));
    assert_eq!(h.selected(), None);
    // Enter with nothing found leaves the search open.
    h.keys("enter");
    assert!(h.is_open());
}

#[test]
fn a_long_line_is_cut_before_its_first_match() {
    let text = format!("{}needle end", "x".repeat(100));
    let (shown, ranges) =
        benterm_ui::pane_search::shown_line(&text, std::slice::from_ref(&(100..106)));
    assert_eq!(shown, format!("…{}needle end", "x".repeat(24)));
    assert_eq!(&shown[ranges[0].clone()], "needle");

    let short = "a needle";
    let (shown, ranges) = benterm_ui::pane_search::shown_line(short, std::slice::from_ref(&(2..8)));
    assert_eq!(shown, short);
    assert_eq!(ranges.len(), 1);
    assert_eq!(ranges[0], 2..8);
}
