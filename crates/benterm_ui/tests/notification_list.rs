//! The list of notifications: `Notifications: Show Notifications` in the
//! command palette lists the notifications the window showed, the newest
//! first, also after they went from the corner. Choosing one goes to its
//! pane, if the pane is still there.

use std::rc::Rc;
use std::time::{Duration, Instant};

use benterm_agent::HookEvent;
use benterm_layout::{PaneId, TabId};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::toast::{SHOWN_FOR, Toast};
use benterm_ui::{
    BentermWindow, Close, NewTab, OpenNotification, ShowNotifications, ShownNotification,
    StartedTerminal, TerminalView, bind_keys, ipc,
};
use gpui::{App, Entity, TestAppContext, VisualTestContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(10);

/// Every pane runs a shell loop that runs each line it is sent, without
/// an echo, so a test can make a pane print what it likes.
const SCRIPT: &str = r#"stty -echo; printf ready; while IFS= read -r line; do eval "$line"; done"#;

struct Benterm {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
}

fn open(cx: &mut TestAppContext) -> Benterm {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
    let window = cx
        .update(|cx| {
            ipc::open_window(
                PtyConfig::command("/bin/sh", ["-c", SCRIPT]),
                start,
                None,
                ConfigFeed::defaults(),
                cx,
            )
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    let mut benterm = Benterm { window, cx };
    let first = benterm.focused();
    benterm.wait_for_ready(first);
    benterm
}

impl Benterm {
    fn root<T>(&mut self, read: impl FnOnce(&BentermWindow, &App) -> T) -> T {
        self.window.read_with(&self.cx, read).unwrap()
    }

    fn toasts(&mut self) -> Vec<Toast> {
        self.root(|root, cx| root.shown_toasts(cx))
    }

    fn pass_time(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        std::thread::sleep(Duration::from_millis(5));
        self.cx.run_until_parked();
    }

    fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.pass_time();
        }
    }

    fn focused(&mut self) -> PaneId {
        self.root(|root, cx| root.grid(cx).read(cx).focused())
    }

    fn selected_tab(&mut self) -> TabId {
        self.root(|root, cx| root.tabs().read(cx).selected())
    }

    fn find(&mut self, pane: PaneId) -> Entity<TerminalView> {
        self.root(|root, cx| {
            for workspace in root.workspaces() {
                let tabs = root.workspace_tabs(workspace).unwrap();
                let tabs = tabs.read(cx);
                for tab in tabs.tabs() {
                    let grid = tabs.grid(tab).unwrap();
                    if let Some(view) = grid.read(cx).terminal(pane) {
                        return view.clone();
                    }
                }
            }
            panic!("there is no pane {pane}")
        })
    }

    fn has_pane(&mut self, pane: PaneId) -> bool {
        self.root(|root, cx| {
            root.workspaces().into_iter().any(|workspace| {
                let tabs = root.workspace_tabs(workspace).unwrap();
                let tabs = tabs.read(cx);
                tabs.tabs().into_iter().any(|tab| {
                    tabs.grid(tab)
                        .is_some_and(|grid| grid.read(cx).terminal(pane).is_some())
                })
            })
        })
    }

    fn wait_for_ready(&mut self, pane: PaneId) {
        let view = self.find(pane);
        self.wait_until("the pane's shell", |benterm| {
            view.read_with(&benterm.cx, |view, _| view.text(None).contains("ready"))
        });
    }

    fn hook(&mut self, pane: PaneId, event: &str) {
        let view = self.find(pane);
        view.update(&mut self.cx, |view, cx| {
            view.report_hook(&HookEvent::new("claude", event), cx)
        });
        self.pass_time();
    }

    fn finish_turn(&mut self, pane: PaneId) {
        self.hook(pane, "UserPromptSubmit");
        self.hook(pane, "Stop");
    }

    fn run_in(&mut self, pane: PaneId, line: &str) {
        let view = self.find(pane);
        assert!(view.read_with(&self.cx, |view, _| view.send_text(&format!("{line}\n"))));
    }

    fn dispatch(&mut self, action: impl gpui::Action) {
        self.cx.dispatch_action(action);
        self.pass_time();
    }

    fn new_tab(&mut self) -> PaneId {
        self.dispatch(NewTab);
        let pane = self.focused();
        self.wait_for_ready(pane);
        pane
    }

    fn is_open(&mut self) -> bool {
        self.root(|root, _| root.notification_list().is_some())
    }

    fn show_list(&mut self) {
        assert!(!self.is_open());
        self.dispatch(ShowNotifications);
        assert!(self.is_open(), "the list opens");
    }

    fn rows(&mut self) -> Vec<ShownNotification> {
        self.root(|root, cx| {
            let list = root.notification_list().expect("the list is open");
            list.read(cx).shown()
        })
    }

    fn message(&mut self) -> Option<String> {
        self.root(|root, cx| {
            let list = root.notification_list().expect("the list is open");
            list.read(cx).message()
        })
    }
}

#[gpui::test]
fn a_notification_stays_in_the_list_after_it_went_from_the_corner(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.focused();
    benterm.cx.deactivate_window();
    benterm.finish_turn(pane);
    assert_eq!(benterm.toasts().len(), 1);

    benterm.cx.executor().advance_clock(SHOWN_FOR);
    benterm.pass_time();
    assert!(benterm.toasts().is_empty());

    benterm.cx.update(|window, _| window.activate_window());
    benterm.pass_time();
    benterm.show_list();
    let rows = benterm.rows();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].pane, pane);
    assert_eq!(rows[0].title, "Finished");
    assert!(rows[0].source.starts_with("Claude Code"), "{rows:?}");
    // A date and a time, as `YYYY-MM-DD HH:MM`.
    assert_eq!(rows[0].time.len(), 16, "{rows:?}");
    assert_eq!(benterm.message(), None);
}

// That the 101st pushes out the oldest is in the tests of
// `benterm_core::NotificationLog`: a pane notifies at most once in a while,
// which makes a hundred too slow to show here.
#[gpui::test]
fn the_list_has_the_newest_first_with_what_a_program_said(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let older = benterm.focused();
    let newer = benterm.new_tab();
    benterm.new_tab();

    benterm.finish_turn(older);
    benterm.run_in(newer, r"printf '\033]777;notify;T;B\007'");
    benterm.wait_until("the program's notification", |benterm| {
        benterm.root(|root, _| root.notification_log().len() == 2)
    });

    benterm.show_list();
    let rows = benterm.rows();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0].pane, newer);
    assert_eq!(rows[0].title, "T");
    assert_eq!(rows[0].body.as_deref(), Some("B"));
    assert_eq!(rows[1].pane, older);
    assert_eq!(rows[1].title, "Finished");
}

#[gpui::test]
fn choosing_a_row_goes_to_its_pane(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let behind = benterm.focused();
    let behind_tab = benterm.selected_tab();
    let other = benterm.new_tab();
    benterm.finish_turn(behind);
    assert_eq!(benterm.focused(), other);

    benterm.show_list();
    assert_eq!(benterm.rows()[0].pane, behind);
    benterm.dispatch(OpenNotification);

    assert!(!benterm.is_open(), "the list closes");
    assert_eq!(benterm.selected_tab(), behind_tab);
    assert_eq!(benterm.focused(), behind);
}

#[gpui::test]
fn choosing_the_row_of_a_closed_pane_does_nothing(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let first = benterm.focused();
    let gone = benterm.new_tab();
    benterm.dispatch(benterm_ui::SelectPreviousTab);
    assert_eq!(benterm.focused(), first);
    benterm.finish_turn(gone);
    assert_eq!(benterm.toasts().len(), 1);

    // Closes the tab of the pane the notification came from.
    benterm.dispatch(benterm_ui::SelectNextTab);
    assert_eq!(benterm.focused(), gone);
    benterm.dispatch(Close);
    benterm.wait_until("the pane is closed", |benterm| !benterm.has_pane(gone));
    let tab = benterm.selected_tab();
    let focused = benterm.focused();

    benterm.show_list();
    let rows = benterm.rows();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].pane, gone);
    benterm.dispatch(OpenNotification);

    assert!(benterm.is_open(), "the list stays open");
    assert_eq!(benterm.selected_tab(), tab);
    assert_eq!(benterm.focused(), focused);
    assert_eq!(benterm.rows().len(), 1);
}

#[gpui::test]
fn the_empty_list_says_what_comes_there(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    benterm.show_list();
    assert!(benterm.rows().is_empty());
    let message = benterm.message().expect("a sentence for the empty list");
    assert!(message.contains("通知"), "{message}");
}

#[gpui::test]
fn the_command_shows_the_list_and_again_closes_it(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    benterm.show_list();
    benterm.dispatch(ShowNotifications);
    assert!(!benterm.is_open());
}
