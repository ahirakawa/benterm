//! A command of a shell that ran long and finished: the pane is marked
//! and a notification is posted as `[attention.command]` chooses, as for
//! an agent that waits, but not for the end of an agent's command.
//!
//! Every pane runs a shell loop that runs each line it is sent, so a test
//! prints the shell's marks itself: the start of a command with its line
//! (OSC 133 ; C) and its end (OSC 133 ; D).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use benterm_agent::HookEvent;
use benterm_config::{ConfigEvent, parse};
use benterm_layout::PaneId;
use benterm_terminal::PtyConfig;
use benterm_ui::attention::{self, Notifier};
use benterm_ui::settings::ConfigFeed;
use benterm_ui::toast::ToastKind;
use benterm_ui::{
    BentermWindow, NewTab, NewWorkspace, PaneGrid, SplitRight, StartedTerminal, TerminalView,
    bind_keys, ipc,
};
use gpui::{
    App, Entity, SystemNotification, SystemNotificationResponse, TestAppContext, VisualTestContext,
    WindowHandle,
};

const TIMEOUT: Duration = Duration::from_secs(10);

const SCRIPT: &str = r#"stty -echo; printf ready; while IFS= read -r line; do eval "$line"; done"#;

/// Tells every command of the shell that runs no time, so that a test
/// needs not wait.
const AT_ONCE: &str = "[attention.command]\nmin_seconds = 0\n";

#[derive(Clone, Default)]
struct FakeNotifier {
    sent: Rc<RefCell<Vec<SystemNotification>>>,
    badges: Rc<RefCell<Vec<usize>>>,
    sounds: Rc<Cell<usize>>,
}

impl Notifier for FakeNotifier {
    fn show(&self, notification: SystemNotification, _: &mut App) {
        self.sent.borrow_mut().push(notification);
    }

    fn set_badge(&self, count: usize, _: &mut App) {
        self.badges.borrow_mut().push(count);
    }

    fn play_sound(&self, _: &mut App) {
        self.sounds.set(self.sounds.get() + 1);
    }
}

struct Benterm {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    sent: FakeNotifier,
}

/// Opens an active window whose notifications go to a fake notifier,
/// with `config` as the settings file.
fn open(config: &str, cx: &mut TestAppContext) -> Benterm {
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
    let sent = FakeNotifier::default();
    let notifier = Rc::new(sent.clone());
    window
        .update(&mut cx, |root, _, _| root.set_notifier(notifier))
        .unwrap();
    let mut benterm = Benterm { window, cx, sent };
    let first = benterm.focused();
    benterm.wait_for_ready(first);
    if !config.is_empty() {
        benterm.save_config(config);
    }
    benterm
}

impl Benterm {
    fn root<T>(&mut self, read: impl FnOnce(&BentermWindow, &App) -> T) -> T {
        self.window.read_with(&self.cx, read).unwrap()
    }

    fn sent(&self) -> Vec<SystemNotification> {
        self.sent.sent.borrow().clone()
    }

    fn badges(&self) -> Vec<usize> {
        self.sent.badges.borrow().clone()
    }

    fn save_config(&mut self, text: &str) {
        let loaded = parse(text).unwrap();
        assert_eq!(loaded.warnings, vec![], "{text}");
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.apply_config(ConfigEvent::Applied(loaded), cx)
            })
            .unwrap();
        self.pass_time();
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

    fn workspace(&mut self) -> benterm_layout::WorkspaceId {
        self.root(|root, _| root.selected_workspace())
    }

    fn selected_tab(&mut self) -> benterm_layout::TabId {
        self.root(|root, cx| root.tabs().read(cx).selected())
    }

    fn find(&mut self, pane: PaneId) -> (Entity<PaneGrid>, Entity<TerminalView>) {
        self.root(|root, cx| {
            for workspace in root.workspaces() {
                let tabs = root.workspace_tabs(workspace).unwrap();
                let tabs = tabs.read(cx);
                for tab in tabs.tabs() {
                    let grid = tabs.grid(tab).unwrap();
                    if let Some(view) = grid.read(cx).terminal(pane) {
                        return (grid.clone(), view.clone());
                    }
                }
            }
            panic!("there is no pane {pane}")
        })
    }

    fn wait_for_ready(&mut self, pane: PaneId) {
        let (_, view) = self.find(pane);
        self.wait_until("the pane's shell", |benterm| {
            view.read_with(&benterm.cx, |view, _| view.text(None).contains("ready"))
        });
    }

    fn hook(&mut self, pane: PaneId, event: &str) {
        let (_, view) = self.find(pane);
        view.update(&mut self.cx, |view, cx| {
            view.report_hook(&HookEvent::new("claude", event), cx)
        });
        self.pass_time();
    }

    fn run_in(&mut self, pane: PaneId, line: &str) {
        let (_, view) = self.find(pane);
        assert!(view.read_with(&self.cx, |view, _| view.send_text(&format!("{line}\n"))));
    }

    /// Has the shell of `pane` tell that the command `encoded`, its line
    /// as kitty encodes it, started and ended with `code`, and waits until
    /// the pane has taken both, which a mark printed after them shows.
    fn finish_command(&mut self, pane: PaneId, encoded: &str, code: i32) {
        self.run_in(
            pane,
            &format!(
                r"printf '\033]133;C;cmdline_url={}\007'; printf '\033]133;D;{code}\007'; echo done-$((40 + 2))",
                encoded.replace('%', "%%")
            ),
        );
        let (_, view) = self.find(pane);
        self.wait_until("the end of the command", |benterm| {
            view.read_with(&benterm.cx, |view, _| view.text(None).contains("done-42"))
        });
        self.pass_time();
        // The next one comes after the repeat window of the attention
        // marks, as a command that runs does.
        self.run_in(pane, "clear");
    }

    fn dispatch(&mut self, action: impl gpui::Action) {
        self.cx.dispatch_action(action);
        self.pass_time();
    }

    fn marked(&mut self, pane: PaneId) -> bool {
        self.root(|root, _| root.needs_attention(pane))
    }

    fn toasts(&mut self) -> Vec<benterm_ui::toast::Toast> {
        self.root(|root, cx| root.shown_toasts(cx))
    }
}

#[gpui::test]
fn a_command_out_of_view_marks_its_pane_and_notifies_its_line(cx: &mut TestAppContext) {
    let mut benterm = open(AT_ONCE, cx);
    let pane = benterm.focused();
    benterm.cx.deactivate_window();
    benterm.finish_command(pane, "cargo%20build%20--release", 0);

    assert!(benterm.marked(pane));
    let sent = benterm.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(attention::pane_of_tag(&sent[0].tag), Some(pane.get()));
    assert_eq!(sent[0].title.as_ref(), "cargo build --release finished");
    assert!(
        sent[0].body.contains("0秒かかりました"),
        "{:?}",
        sent[0].body
    );
    assert!(!sent[0].body.contains("終了コード"), "{:?}", sent[0].body);

    let toasts = benterm.toasts();
    assert_eq!(toasts.len(), 1);
    assert_eq!(toasts[0].kind, ToastKind::Done);
    assert_eq!(toasts[0].title, "cargo build --release");
}

#[gpui::test]
fn a_command_that_failed_says_its_exit_code(cx: &mut TestAppContext) {
    let mut benterm = open(AT_ONCE, cx);
    let pane = benterm.focused();
    benterm.cx.deactivate_window();
    benterm.finish_command(pane, "make%20test", 2);

    let sent = benterm.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].title.as_ref(), "make test failed");
    assert!(
        sent[0].body.contains("終了コード 2 で終わりました"),
        "{:?}",
        sent[0].body
    );
    assert_eq!(benterm.toasts()[0].kind, ToastKind::Error);
}

#[gpui::test]
fn a_command_shorter_than_min_seconds_is_not_told(cx: &mut TestAppContext) {
    // By default a command is told from 30 seconds on.
    let mut benterm = open("", cx);
    let pane = benterm.focused();
    benterm.cx.deactivate_window();
    benterm.finish_command(pane, "make", 0);
    assert!(!benterm.marked(pane));
    assert!(benterm.sent().is_empty());
    assert!(benterm.toasts().is_empty());
}

#[gpui::test]
fn a_command_without_a_start_is_not_told(cx: &mut TestAppContext) {
    // Its time is not known.
    let mut benterm = open(AT_ONCE, cx);
    let pane = benterm.focused();
    benterm.cx.deactivate_window();
    benterm.run_in(pane, r"printf '\033]133;D;0\007'; echo done-$((40 + 2))");
    let (_, view) = benterm.find(pane);
    benterm.wait_until("the end", |benterm| {
        view.read_with(&benterm.cx, |view, _| view.text(None).contains("done-42"))
    });
    benterm.pass_time();
    assert!(!benterm.marked(pane));
    assert!(benterm.sent().is_empty());
}

#[gpui::test]
fn unfocused_does_not_tell_of_the_pane_the_user_looks_at(cx: &mut TestAppContext) {
    let mut benterm = open(AT_ONCE, cx);
    let pane = benterm.focused();
    benterm.finish_command(pane, "make", 0);
    assert!(!benterm.marked(pane));
    assert!(benterm.sent().is_empty());
}

#[gpui::test]
fn unfocused_tells_of_a_pane_without_the_focus(cx: &mut TestAppContext) {
    let mut benterm = open(AT_ONCE, cx);
    let first = benterm.focused();
    benterm.dispatch(SplitRight);
    assert_ne!(benterm.focused(), first);
    benterm.finish_command(first, "make", 0);
    assert!(benterm.marked(first));
    assert_eq!(benterm.sent().len(), 1);
}

#[gpui::test]
fn always_notifies_also_of_the_pane_the_user_looks_at_without_a_mark(cx: &mut TestAppContext) {
    let mut benterm = open(
        "[attention.command]\nwhen = \"always\"\nmin_seconds = 0\n",
        cx,
    );
    let pane = benterm.focused();
    benterm.finish_command(pane, "make", 0);
    assert!(!benterm.marked(pane));
    assert_eq!(benterm.sent().len(), 1);
}

#[gpui::test]
fn never_tells_of_no_command(cx: &mut TestAppContext) {
    let mut benterm = open(
        "[attention.command]\nwhen = \"never\"\nmin_seconds = 0\n",
        cx,
    );
    let pane = benterm.focused();
    benterm.cx.deactivate_window();
    benterm.finish_command(pane, "make", 0);
    assert!(!benterm.marked(pane));
    assert!(benterm.sent().is_empty());
}

#[gpui::test]
fn the_end_of_an_agents_command_is_not_told(cx: &mut TestAppContext) {
    let mut benterm = open(AT_ONCE, cx);
    let pane = benterm.focused();
    benterm.hook(pane, "UserPromptSubmit");
    benterm.cx.deactivate_window();
    benterm.finish_command(pane, "claude", 1);
    let sent = benterm.sent();
    assert!(
        sent.iter().all(|sent| !sent.title.contains("claude")),
        "{sent:?}"
    );
}

#[gpui::test]
fn the_badge_and_the_sound_are_chosen_as_for_an_agent(cx: &mut TestAppContext) {
    let mut benterm = open(
        "[attention.command]\nmin_seconds = 0\ndock_badge = true\nsound = true\n",
        cx,
    );
    let pane = benterm.focused();
    benterm.cx.deactivate_window();
    benterm.finish_command(pane, "make", 0);
    assert_eq!(benterm.badges().last(), Some(&1));
    assert_eq!(benterm.sent.sounds.get(), 1);
    // Looking at the pane takes it out of the badge.
    benterm.cx.update(|window, _| window.activate_window());
    benterm.pass_time();
    assert_eq!(benterm.badges().last(), Some(&0));
}

#[gpui::test]
fn clicking_the_notification_of_a_command_goes_to_its_pane(cx: &mut TestAppContext) {
    let mut benterm = open(AT_ONCE, cx);
    let workspace = benterm.workspace();
    let target_tab = benterm.selected_tab();
    let target = benterm.focused();
    benterm.dispatch(SplitRight);
    benterm.dispatch(NewTab);
    benterm.dispatch(NewWorkspace);
    assert_ne!(benterm.workspace(), workspace);

    benterm.cx.deactivate_window();
    benterm.finish_command(target, "make", 0);
    let tag = benterm.sent()[0].tag.clone();
    benterm
        .cx
        .update(|_, cx| attention::answer_notifications(cx));
    benterm
        .cx
        .simulate_system_notification_response(SystemNotificationResponse {
            tag,
            action_id: None,
        });
    benterm.pass_time();

    assert_eq!(benterm.workspace(), workspace);
    assert_eq!(benterm.selected_tab(), target_tab);
    assert_eq!(benterm.focused(), target);
}

#[test]
fn the_time_a_command_ran_is_said_in_hours_minutes_and_seconds() {
    let said = |seconds: u64| attention::ran_for(Duration::from_secs(seconds));
    assert_eq!(said(0), "0秒");
    assert_eq!(said(45), "45秒");
    assert_eq!(said(60), "1分");
    assert_eq!(said(125), "2分5秒");
    assert_eq!(said(3600), "1時間");
    assert_eq!(said(3723), "1時間2分");
    assert_eq!(attention::ran_for(Duration::from_millis(30_999)), "30秒");
}
