//! Allow and Deny on the notification of an agent that asks a
//! permission. They are on it only when the hook told what is asked, and
//! they do what Allow and Deny of the session list do. A button of a
//! notification whose wait is over sends nothing, so that no answer
//! reaches another question. What is asked is kept in memory only.
//!
//! The window is a real one, the programs are real, and the hook events
//! come over the real socket. The real notifications cannot be pressed
//! here: a press is made up as GPUI hands it over.

use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use benterm_agent::WaitReason;
use benterm_config::{ConfigEvent, parse};
use benterm_ipc::{
    Client, ClientError, ListAgents, ListPanes, Method, PaneId as ApiPaneId, PermissionAsk,
    ReadAgentHistory, ReadAgentState, ReadOutput, ReportHook, ServerMessage, SubscribeAgentState,
};
use benterm_layout::PaneId;
use benterm_terminal::PtyConfig;
use benterm_ui::attention::{self, Notifier};
use benterm_ui::session_rows::{SessionButton, SessionState};
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, StartedTerminal, bind_keys, ipc};
use gpui::{
    App, SharedString, SystemNotification, SystemNotificationResponse, TestAppContext,
    VisualTestContext, WindowHandle,
};

const TIMEOUT: Duration = Duration::from_secs(10);

/// What the agent asks for in most tests, as the hook tells it.
const ASK: &str = "Bash: touch approved.txt";

/// What the panes opened later run.
const ANSWERS: &str = r#"stty -echo; echo ready; while read line; do echo "> $line"; done"#;

/// The script of the first pane: it shows a screen that tells no state,
/// so that the hooks alone tell it, and then tells what it is given: the
/// first byte, and whatever else comes in the second after it, as `got:`
/// and the bytes in hex.
fn asker(asked: &std::path::Path) -> String {
    let asked = asked.display();
    format!(
        r#"#!/bin/sh
mkdir '{asked}' 2>/dev/null || exec /bin/sh -c '{ANSWERS}'
stty raw -echo
printf 'waiting\r\n'
first=$(dd bs=1 count=1 2>/dev/null | od -An -tx1 | tr -d ' \n')
stty min 0 time 10
then=$(dd bs=64 count=1 2>/dev/null | od -An -tx1 | tr -d ' \n')
printf '\r\ngot:%s%s.\r\n' "$first" "$then"
while :; do sleep 1; done
"#
    )
}

/// Keeps what it was asked to post.
#[derive(Clone, Default)]
struct FakeNotifier(Rc<RefCell<Vec<SystemNotification>>>);

impl Notifier for FakeNotifier {
    fn show(&self, notification: SystemNotification, _: &mut App) {
        self.0.borrow_mut().push(notification);
    }
}

struct Benterm {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    socket: PathBuf,
    sent: FakeNotifier,
    agent: &'static str,
    _dir: tempfile::TempDir,
}

/// Opens a window whose first pane runs a script named `agent`, with the
/// window behind another app, so that its notifications are posted.
fn open(cx: &mut TestAppContext, agent: &'static str) -> Benterm {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let socket = dir.path().join("benterm.sock");
    let path = dir.path().join(agent);
    fs::write(&path, asker(&dir.path().join("asked"))).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    let pty = PtyConfig::command(path, Vec::<String>::new());
    let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
    let feed = ConfigFeed::defaults();
    let window = cx
        .update(|cx| ipc::open_window(pty, start, Some(socket.clone()), feed, cx))
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let sent = FakeNotifier::default();
    let notifier = Rc::new(sent.clone());
    window
        .update(&mut cx, |root, _, _| root.set_notifier(notifier))
        .unwrap();
    cx.update(|_, cx| attention::answer_notifications(cx));
    cx.deactivate_window();
    let mut benterm = Benterm {
        window,
        cx,
        socket,
        sent,
        agent,
        _dir: dir,
    };
    let pane = benterm.pane();
    benterm.wait_until("the agent's program", |benterm| {
        benterm.screen(pane).contains("waiting")
    });
    benterm
}

impl Benterm {
    fn root<T>(&mut self, read: impl FnOnce(&BentermWindow, &App) -> T) -> T {
        self.window.read_with(&self.cx, read).unwrap()
    }

    fn pane(&mut self) -> PaneId {
        self.root(|root, cx| root.grid(cx).read(cx).focused())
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
            self.cx.executor().advance_clock(Duration::from_millis(5));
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

    fn hook(&mut self, event: &str, ask: Option<PermissionAsk>) {
        let pane = self.pane();
        let hook = ReportHook {
            pane: ApiPaneId::new(pane.get()),
            agent: self.agent.into(),
            event: event.into(),
            tool_name: (event == "PermissionRequest").then(|| "Bash".into()),
            notification_type: None,
            session_id: Some("s1".into()),
            agent_id: None,
            tool_input: None,
            tool_response: None,
            ask,
        };
        self.call(hook).unwrap();
        self.cx.run_until_parked();
    }

    /// The agent asks a permission, and the hook tells `ask` of it,
    /// whole.
    fn ask(&mut self, ask: Option<&str>) {
        self.ask_with(ask.map(|line| PermissionAsk {
            line: line.into(),
            whole: true,
        }));
    }

    /// The agent asks a permission, and the hook tells it as `ask`.
    fn ask_with(&mut self, ask: Option<PermissionAsk>) {
        self.hook("UserPromptSubmit", None);
        self.hook("PermissionRequest", ask);
        let pane = self.pane();
        self.wait_until("the permission", |benterm| {
            benterm.state(pane) == Some(SessionState::Waiting(WaitReason::Permission))
        });
    }

    fn state(&mut self, pane: PaneId) -> Option<SessionState> {
        let rows = self.root(|root, cx| root.session_rows(cx));
        rows.into_iter()
            .find(|row| row.pane == pane)
            .map(|row| row.state)
    }

    fn sent(&self) -> Vec<SystemNotification> {
        self.sent.0.borrow().clone()
    }

    fn last_sent(&self) -> SystemNotification {
        self.sent().pop().expect("a notification")
    }

    /// The labels of the buttons of the last notification.
    fn buttons(&self) -> Vec<SharedString> {
        let notification = self.last_sent();
        notification
            .actions
            .iter()
            .map(|action| action.label.clone())
            .collect()
    }

    /// Presses the button labelled `label` of `notification`, as GPUI
    /// hands a press over.
    fn press(&mut self, notification: &SystemNotification, label: &str) {
        let action = notification
            .actions
            .iter()
            .find(|action| action.label.as_ref() == label)
            .unwrap_or_else(|| panic!("no {label} on {notification:?}"));
        self.cx
            .simulate_system_notification_response(SystemNotificationResponse {
                tag: notification.tag.clone(),
                action_id: Some(action.id.clone()),
            });
        self.cx.run_until_parked();
    }

    fn screen(&mut self, pane: PaneId) -> String {
        let pane = ApiPaneId::new(pane.get());
        self.call(ReadOutput { pane, lines: None }).unwrap().text
    }

    /// What the agent's program was given, once it tells.
    fn given(&mut self) -> String {
        let pane = self.pane();
        self.wait_until("the script to tell what it got", |benterm| {
            benterm.screen(pane).contains("got:")
        });
        let screen = self.screen(pane);
        let start = screen.find("got:").unwrap() + "got:".len();
        let end = start + screen[start..].find('.').unwrap();
        screen[start..end].to_owned()
    }

    /// Waits longer than the script waits after the first byte before it
    /// tells, and checks that the agent's program was given nothing.
    fn assert_given_nothing(&mut self) {
        let pane = self.pane();
        let until = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < until {
            self.cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!self.screen(pane).contains("got:"), "{}", self.screen(pane));
    }

    fn save_config(&mut self, text: &str) {
        let loaded = parse(text).unwrap();
        assert_eq!(loaded.warnings, vec![], "{text}");
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.apply_config(ConfigEvent::Applied(loaded), cx)
            })
            .unwrap();
        self.cx.run_until_parked();
    }

    /// Subscribes on a connection of its own and returns the events it
    /// gets, once the app has answered the subscription.
    fn watch(&mut self) -> Receiver<ServerMessage> {
        let (ready, subscribed) = mpsc::channel();
        let (sender, events) = mpsc::channel();
        let socket = self.socket.clone();
        std::thread::spawn(move || {
            let mut client = Client::connect(socket).unwrap();
            client.call(&SubscribeAgentState {}).unwrap();
            ready.send(()).unwrap();
            while let Ok(event) = client.next_event() {
                if sender.send(event).is_err() {
                    break;
                }
            }
        });
        self.wait_until("the subscription", |_| subscribed.try_recv().is_ok());
        events
    }
}

#[gpui::test]
fn a_permission_whose_ask_the_hook_told_is_notified_with_it_and_allow_and_deny(
    cx: &mut TestAppContext,
) {
    let mut benterm = open(cx, "claude");
    benterm.ask(Some(ASK));

    let notification = benterm.last_sent();
    assert_eq!(
        notification.title.as_ref(),
        "Claude Code asks for permission"
    );
    assert!(notification.body.contains(ASK), "{notification:?}");
    assert_eq!(benterm.buttons(), ["Allow", "Deny"]);
}

#[gpui::test]
fn allow_on_the_notification_sends_claude_code_the_key_of_the_session_list(
    cx: &mut TestAppContext,
) {
    let mut benterm = open(cx, "claude");
    benterm.ask(Some(ASK));

    let notification = benterm.last_sent();
    benterm.press(&notification, "Allow");

    // "1" and nothing after it, as Allow of the session list sends.
    assert_eq!(benterm.given(), "31");
}

#[gpui::test]
fn deny_on_the_notification_sends_escape_alone(cx: &mut TestAppContext) {
    let mut benterm = open(cx, "claude");
    benterm.ask(Some(ASK));

    let notification = benterm.last_sent();
    benterm.press(&notification, "Deny");

    assert_eq!(benterm.given(), "1b");
}

#[gpui::test]
fn allow_on_the_notification_sends_codex_its_own_key(cx: &mut TestAppContext) {
    let mut benterm = open(cx, "codex");
    benterm.ask(Some(ASK));

    let notification = benterm.last_sent();
    benterm.press(&notification, "Allow");

    assert_eq!(benterm.given(), "79");
}

#[gpui::test]
fn a_second_press_sends_nothing_more(cx: &mut TestAppContext) {
    let mut benterm = open(cx, "claude");
    benterm.ask(Some(ASK));

    let notification = benterm.last_sent();
    benterm.press(&notification, "Allow");
    benterm.press(&notification, "Allow");
    benterm.press(&notification, "Deny");

    assert_eq!(benterm.given(), "31");
}

#[gpui::test]
fn a_permission_whose_ask_is_not_known_has_no_buttons(cx: &mut TestAppContext) {
    let mut benterm = open(cx, "claude");
    benterm.ask(None);

    let notification = benterm.last_sent();
    assert_eq!(
        notification.title.as_ref(),
        "Claude Code asks for permission"
    );
    assert!(notification.actions.is_empty(), "{notification:?}");
}

#[gpui::test]
fn an_ask_the_hook_cut_is_said_without_buttons(cx: &mut TestAppContext) {
    let mut benterm = open(cx, "claude");
    let line = format!("Bash: echo {}…", "a".repeat(187));
    benterm.ask_with(Some(PermissionAsk {
        line: line.clone(),
        whole: false,
    }));

    let notification = benterm.last_sent();
    assert!(notification.body.contains(&line), "{notification:?}");
    assert!(notification.actions.is_empty(), "{notification:?}");
}

#[gpui::test]
fn an_ask_of_200_characters_that_is_whole_has_the_buttons(cx: &mut TestAppContext) {
    let mut benterm = open(cx, "claude");
    let line = format!("Bash: {}", "a".repeat(194));
    assert_eq!(line.chars().count(), 200);
    benterm.ask(Some(&line));

    let notification = benterm.last_sent();
    assert!(notification.body.contains(&line), "{notification:?}");
    assert_eq!(benterm.buttons(), ["Allow", "Deny"]);
}

#[gpui::test]
fn an_ask_the_app_cuts_again_has_no_buttons(cx: &mut TestAppContext) {
    let mut benterm = open(cx, "claude");
    // Longer than a hook sends, and said to be whole.
    let line = format!("Bash: echo {}; git push --force", "a".repeat(300));
    benterm.ask(Some(&line));

    let notification = benterm.last_sent();
    assert!(
        notification.body.contains("Bash: echo aaa"),
        "{notification:?}"
    );
    assert!(!notification.body.contains("git push"), "{notification:?}");
    assert!(notification.actions.is_empty(), "{notification:?}");
}

#[gpui::test]
fn a_finished_turn_has_no_buttons(cx: &mut TestAppContext) {
    let mut benterm = open(cx, "claude");
    benterm.hook("UserPromptSubmit", None);
    benterm.hook("Stop", None);
    benterm.wait_until("the notification", |benterm| !benterm.sent().is_empty());

    assert!(benterm.last_sent().actions.is_empty());
}

#[gpui::test]
fn without_the_details_the_notification_says_neither_the_ask_nor_has_buttons(
    cx: &mut TestAppContext,
) {
    let mut benterm = open(cx, "claude");
    benterm.save_config("[attention.permission]\ndetails = false\n");
    benterm.ask(Some(ASK));

    let notification = benterm.last_sent();
    assert!(!notification.body.contains(ASK), "{notification:?}");
    assert!(notification.actions.is_empty(), "{notification:?}");
}

#[gpui::test]
fn without_the_buttons_the_notification_still_says_the_ask(cx: &mut TestAppContext) {
    let mut benterm = open(cx, "claude");
    benterm.save_config("[attention.permission]\nbuttons = false\n");
    benterm.ask(Some(ASK));

    let notification = benterm.last_sent();
    assert!(notification.body.contains(ASK), "{notification:?}");
    assert!(notification.actions.is_empty(), "{notification:?}");
}

#[gpui::test]
fn a_button_of_a_wait_that_is_over_reaches_neither_it_nor_the_next_question(
    cx: &mut TestAppContext,
) {
    let mut benterm = open(cx, "claude");
    let pane = benterm.pane();
    benterm.ask(Some(ASK));
    let first = benterm.last_sent();

    // The permission was answered in the pane, and the agent works on.
    benterm.hook("PostToolUse", None);
    benterm.wait_until("the agent at work", |benterm| {
        benterm.state(pane) == Some(SessionState::Working)
    });
    benterm.press(&first, "Allow");
    benterm.assert_given_nothing();

    // The agent asks again so soon that no new notification comes; the
    // old one is still on the screen.
    let next = PermissionAsk {
        line: "Bash: git clean -fdx".into(),
        whole: true,
    };
    benterm.hook("PermissionRequest", Some(next));
    benterm.wait_until("the next permission", |benterm| {
        benterm.state(pane) == Some(SessionState::Waiting(WaitReason::Permission))
    });
    assert_eq!(benterm.sent().len(), 1, "{:?}", benterm.sent());
    benterm.press(&first, "Allow");
    benterm.press(&first, "Deny");
    benterm.assert_given_nothing();

    // The agent still reads: the first key it gets is the one of the
    // session list.
    benterm
        .window
        .update(&mut benterm.cx, |root, window, cx| {
            root.press_session_button(pane, SessionButton::Allow, window, cx)
        })
        .unwrap();
    assert_eq!(benterm.given(), "31");
}

#[gpui::test]
fn what_is_asked_is_in_no_answer_of_the_socket_and_not_in_the_session(cx: &mut TestAppContext) {
    let secret = "Bash: cat /home/u/notes/ask-only-in-memory";
    let mut benterm = open(cx, "claude");
    let pane = benterm.pane();
    let events = benterm.watch();
    benterm.ask(Some(secret));
    assert!(benterm.last_sent().body.contains(secret));

    let api_pane = ApiPaneId::new(pane.get());
    let answers = [
        serde_json::to_string(&benterm.call(ListPanes {}).unwrap()).unwrap(),
        serde_json::to_string(&benterm.call(ReadAgentState { pane: api_pane }).unwrap()).unwrap(),
        serde_json::to_string(&benterm.call(ListAgents::default()).unwrap()).unwrap(),
        serde_json::to_string(&benterm.call(ReadAgentHistory { since_ms: None }).unwrap()).unwrap(),
        serde_json::to_string(&benterm.root(|root, cx| root.session(cx))).unwrap(),
    ];
    for answer in answers {
        assert!(!answer.contains("ask-only-in-memory"), "{answer}");
    }
    let mut told = 0;
    while let Ok(event) = events.try_recv() {
        told += 1;
        let event = format!("{event:?}");
        assert!(!event.contains("ask-only-in-memory"), "{event}");
    }
    assert!(told > 0, "the subscription told no change");
}
