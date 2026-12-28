//! The panel of a checked report: the row of an agent whose Stop hook
//! passed a report on asks the report's question and opens the panel,
//! which the keyboard closes. The window is a real one, the programs are
//! real, and the reports are made up and come over the real socket.

#[path = "common/old_look.rs"]
mod old_look;
use old_look::old_look;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use benterm_agent::AgentState;
use benterm_ipc::{
    AgentTarget, Client, ClientError, KillAgent, Method, PaneId as ApiPaneId, ReadOutput,
    ReportChecked, ReportHook,
};
use benterm_layout::PaneId;
use benterm_terminal::PtyConfig;
use benterm_ui::session_rows::SessionRow;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, MainView, OpenReport, StartedTerminal, Unsent, bind_keys, ipc};
use gpui::{
    Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase,
    VisualTestContext, WindowHandle, point,
};
use serde_json::json;

const TIMEOUT: Duration = Duration::from_secs(10);

/// What every pane runs: tells it is ready, and prints `> ` before every
/// line it reads, without echo, so what is on its screen is what it was
/// given.
const READY: &str = r#"stty -echo; echo ready; while read line; do echo "> $line"; done"#;

struct Benterm {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    socket: PathBuf,
    _dir: tempfile::TempDir,
}

fn open(cx: &mut TestAppContext) -> Benterm {
    open_running(cx, |_| READY.to_owned())
}

/// The window of before, whose sidebar has the rows of the Sessions part
/// with the line of the report.
fn open_old(cx: &mut TestAppContext) -> Benterm {
    let feed = ConfigFeed::new(benterm_config::parse(&old_look("")).unwrap());
    open_running_with(cx, feed, |_| READY.to_owned())
}

/// Opens a window whose panes run the script `script` makes of the
/// directory of the test.
fn open_running(
    cx: &mut TestAppContext,
    script: impl FnOnce(&std::path::Path) -> String,
) -> Benterm {
    open_running_with(cx, ConfigFeed::defaults(), script)
}

fn open_running_with(
    cx: &mut TestAppContext,
    feed: ConfigFeed,
    script: impl FnOnce(&std::path::Path) -> String,
) -> Benterm {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let socket = dir.path().join("benterm.sock");
    let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
    let pty = PtyConfig::command("/bin/sh", ["-c".to_owned(), script(dir.path())]);
    let window = cx
        .update(|cx| ipc::open_window(pty, start, Some(socket.clone()), feed, cx))
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    Benterm {
        window,
        cx,
        socket,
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

    /// Claude Code in `pane` starts a turn, so the pane has a row.
    fn start_turn(&mut self, pane: PaneId) {
        self.hook(pane, "UserPromptSubmit");
    }

    /// Claude Code in `pane` ends its turn, and waits at its prompt.
    fn stop(&mut self, pane: PaneId) {
        self.hook(pane, "Stop");
    }

    fn hook(&mut self, pane: PaneId, event: &str) {
        let hook = ReportHook {
            pane: ApiPaneId::new(pane.get()),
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

    fn report(&mut self, pane: PaneId, title: &str, questions: &[&str], problems: &[&str]) {
        self.call(checked(pane, title, questions, problems))
            .unwrap();
    }

    /// A report whose questions are `decisions`, as the report has them.
    fn report_deciding(&mut self, pane: PaneId, decisions: Vec<serde_json::Value>) {
        let mut report = checked(pane, "Work", &[], &[]);
        let mut value = serde_json::to_value(&report.report).unwrap();
        value["decisions"] = serde_json::Value::Array(decisions);
        report.report = serde_json::from_value(value).unwrap();
        self.call(report).unwrap();
    }

    /// What the panel says beside its send button, if anything.
    fn note(&mut self) -> Option<String> {
        self.root(|root, _| root.report_panel_note())
    }

    /// The state of the agent of the focused pane, as the window knows it.
    fn state(&mut self) -> AgentState {
        self.root(|root, cx| root.terminal(cx).read(cx).agent_status().state)
    }

    /// The question and the choice the panel's cursor is at.
    fn cursor(&mut self) -> Option<(usize, usize)> {
        self.root(|root, _| root.report_panel_cursor())
    }

    /// The lines on the screen of `pane` that are not empty.
    fn lines(&mut self, pane: PaneId) -> Vec<String> {
        let screen = self.screen(pane);
        screen
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| line.trim_end().to_owned())
            .collect()
    }

    fn rows(&mut self) -> Vec<SessionRow> {
        self.root(|root, cx| root.session_rows(cx))
    }

    fn focused(&mut self) -> PaneId {
        self.root(|root, cx| root.grid(cx).read(cx).focused())
    }

    fn panel(&mut self) -> Option<PaneId> {
        self.root(|root, _| root.report_panel())
    }

    /// What is written in the field for a reply of the open panel.
    fn reply(&mut self) -> Option<String> {
        self.root(|root, cx| root.report_panel_reply(cx))
    }

    fn pane_has_keyboard(&mut self) -> bool {
        let handle = self.root(|root, cx| root.terminal(cx).read(cx).focus_handle().clone());
        self.cx.update(|window, _| handle.is_focused(window))
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        let _ = self
            .window
            .update(&mut self.cx, |_, window, _| window.refresh());
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.draw();
        self.cx.debug_bounds(selector).is_some()
    }

    /// Clicks what `selector` names, once the panel's body is scrolled
    /// for it to be seen, as the user would.
    fn click(&mut self, selector: &'static str) {
        self.draw();
        // The shelf has no line of the report; the palette opens the
        // panel of the pane in use, as R does at the cursor of before.
        if selector == "session-report-line-0" && !self.drawn(selector) {
            self.cx.dispatch_action(OpenReport);
            self.cx.run_until_parked();
            return;
        }
        self.scroll_into_view(selector);
        let bounds = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        self.cx.simulate_click(bounds.center(), Modifiers::none());
        self.cx.run_until_parked();
    }

    /// Scrolls the body of the panel until what `selector` names is
    /// within the body, if the panel is open.
    fn scroll_into_view(&mut self, selector: &'static str) {
        for _ in 0..50 {
            let (Some(panel), Some(target)) = (
                self.cx.debug_bounds("report-panel-body"),
                self.cx.debug_bounds(selector),
            ) else {
                return;
            };
            let lines = if target.bottom() > panel.bottom() {
                -3.
            } else if target.top() < panel.top() {
                3.
            } else {
                return;
            };
            self.cx.simulate_event(ScrollEvent {
                position: panel.center(),
                delta: ScrollDelta::Lines(point(0., lines)),
                modifiers: Modifiers::none(),
                touch_phase: TouchPhase::Moved,
                source: ScrollSource::Pointer,
            });
            self.draw();
        }
        panic!("{selector} is never scrolled into the panel");
    }

    /// The text of the first line of the row of `pane`'s report.
    fn question(&mut self, pane: PaneId) -> Option<String> {
        let rows = self.rows();
        let row = rows.iter().find(|row| row.pane == pane)?;
        row.report_line().map(|line| line.text)
    }

    /// A pane with an agent at work, and with a row.
    fn agent(&mut self) -> PaneId {
        let pane = self.focused();
        self.start_turn(pane);
        self.wait_until("the row", |benterm| {
            benterm.rows().iter().any(|row| row.pane == pane)
        });
        pane
    }

    fn screen(&mut self, pane: PaneId) -> String {
        let pane = ApiPaneId::new(pane.get());
        self.call(ReadOutput { pane, lines: None }).unwrap().text
    }

    /// Splits the focused pane and returns the new pane, which has the
    /// keyboard.
    fn split(&mut self) -> PaneId {
        self.cx.simulate_keystrokes("cmd-d");
        let pane = self.focused();
        self.wait_until("the new pane's program", |benterm| {
            benterm.screen(pane).contains("ready")
        });
        pane
    }
}

/// A question of a report with the choices Keep and Drop, and
/// `recommend` recommended, which may be none.
fn decision(question: &str, recommend: &str) -> serde_json::Value {
    json!({
        "question": question,
        "options": [
            {"label": "Keep", "effect": "Both stay."},
            {"label": "Drop", "effect": "Only the new one stays."},
        ],
        "recommend": recommend,
        "reason": "Nothing uses the old one.",
    })
}

/// A made-up report of the agent in `pane`.
fn checked(pane: PaneId, title: &str, questions: &[&str], problems: &[&str]) -> ReportChecked {
    let decisions: Vec<_> = questions
        .iter()
        .map(|question| decision(question, "Drop"))
        .collect();
    let report = json!({
        "title": title,
        "goal": "To have a made-up thing",
        "conclusion": "issues",
        "summary": "The made-up thing is there.",
        "decisions": decisions,
        "verified": ["The made-up tests pass."],
        "unverified": ["Other platforms"],
        "deliverables": [{"path": "docs/plan.md", "summary": "The plan."}],
    });
    ReportChecked {
        pane: ApiPaneId::new(pane.get()),
        agent: "claude".into(),
        session_id: Some("s1".into()),
        report: serde_json::from_value(report).unwrap(),
        problems: problems.iter().map(|problem| problem.to_string()).collect(),
    }
}

#[gpui::test]
fn the_row_asks_the_question_and_opens_the_panel_which_escape_closes(cx: &mut TestAppContext) {
    let mut benterm = open_old(cx);
    let pane = benterm.agent();

    benterm.report(pane, "First work", &["Keep the old one?"], &[]);

    assert_eq!(benterm.question(pane).as_deref(), Some("Keep the old one?"));
    assert!(benterm.drawn("session-report-line-0"));
    assert!(!benterm.drawn("report-panel"));

    benterm.click("session-report-line-0");

    assert_eq!(benterm.panel(), Some(pane));
    assert!(benterm.drawn("report-panel"));
    assert!(benterm.drawn("report-panel-decision-0"));
    assert!(!benterm.drawn("report-panel-problems"));

    benterm.cx.simulate_keystrokes("escape");

    assert_eq!(benterm.panel(), None);
    assert!(!benterm.drawn("report-panel"));
    assert!(
        benterm.pane_has_keyboard(),
        "the keyboard is back in the pane"
    );
}

/// The keyboard alone opens the panel from the row under the sidebar's
/// cursor, and gets back to that row when the panel closes.
#[gpui::test]
fn the_keyboard_opens_the_panel_from_the_sidebar_and_gets_back_there(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.report(pane, "First work", &["Keep the old one?"], &[]);

    // From the workspace to the row of the agent.
    benterm.cx.simulate_keystrokes("cmd-shift-s down");
    benterm.cx.simulate_keystrokes("r");

    assert_eq!(benterm.panel(), Some(pane));
    assert!(!benterm.pane_has_keyboard());

    benterm.cx.simulate_keystrokes("escape");

    assert_eq!(benterm.panel(), None);
    assert!(
        !benterm.pane_has_keyboard(),
        "the keyboard is back in the sidebar"
    );
    // The cursor is at the row still, so the same key opens it again.
    benterm.cx.simulate_keystrokes("r");
    assert_eq!(benterm.panel(), Some(pane));
}

#[gpui::test]
fn the_row_of_an_agent_without_a_report_asks_nothing_and_opens_nothing(cx: &mut TestAppContext) {
    let mut benterm = open_old(cx);
    let pane = benterm.agent();

    assert_eq!(benterm.question(pane), None);
    assert!(benterm.drawn("session-0"));
    assert!(!benterm.drawn("session-report-line-0"));
    let opened = benterm
        .window
        .update(&mut benterm.cx, |root, window, cx| {
            root.open_report(pane, window, cx)
        })
        .unwrap();
    assert!(!opened);
    assert_eq!(benterm.panel(), None);
    assert!(!benterm.drawn("report-panel"));
}

#[gpui::test]
fn a_second_report_takes_the_place_of_the_first_in_the_row_and_the_panel(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.report(pane, "First work", &["Keep the old one?"], &[]);
    benterm.click("session-report-line-0");
    assert!(benterm.drawn("report-panel-decision-0"));
    assert!(!benterm.drawn("report-panel-decision-1"));

    benterm.report(pane, "Second work", &["Ship it?", "Tell the others?"], &[]);

    assert_eq!(benterm.question(pane).as_deref(), Some("Ship it?"));
    assert_eq!(benterm.panel(), Some(pane), "the panel stays open");
    assert!(benterm.drawn("report-panel-decision-1"));
    let title = benterm.root(|root, cx| root.report_panel_title(cx));
    assert_eq!(title.as_deref(), Some("Second work"));
}

#[gpui::test]
fn a_report_that_ran_out_of_rounds_shows_what_is_left_in_the_panel(cx: &mut TestAppContext) {
    let mut benterm = open_old(cx);
    let pane = benterm.agent();

    benterm.report(pane, "Stopped work", &[], &["title is too plain."]);

    assert!(benterm.rows()[0].report_line().unwrap().stopped);
    assert!(benterm.drawn("session-report-line-0"));
    benterm.click("session-report-line-0");
    assert!(benterm.drawn("report-panel-problems"));
    assert!(!benterm.drawn("report-panel-decision-0"));
}

#[gpui::test]
fn the_panel_closes_with_the_pane_of_its_report(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let _first = benterm.agent();
    let second = benterm.split();
    benterm.start_turn(second);
    benterm.report(second, "Second work", &["Ship it?"], &[]);
    benterm
        .window
        .update(&mut benterm.cx, |root, window, cx| {
            root.open_report(second, window, cx)
        })
        .unwrap();
    assert_eq!(benterm.panel(), Some(second));

    let kill = KillAgent {
        agent: AgentTarget::Pane(ApiPaneId::new(second.get())),
    };
    benterm.call(kill).unwrap();
    benterm.cx.run_until_parked();

    assert_eq!(benterm.panel(), None);
    assert!(!benterm.drawn("report-panel"));
    assert!(benterm.pane_has_keyboard());
}

/// A click elsewhere takes the keyboard there, and the panel goes away.
#[gpui::test]
fn the_panel_goes_away_when_the_keyboard_goes_elsewhere(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.report(pane, "First work", &["Keep the old one?"], &[]);
    benterm.click("session-report-line-0");
    assert_eq!(benterm.panel(), Some(pane));

    benterm.cx.simulate_keystrokes("cmd-shift-s");

    assert_eq!(benterm.panel(), None);
    assert!(!benterm.drawn("report-panel"));
}

/// A click inside the panel where nothing is to press, as on its title,
/// leaves it open with the keyboard: the click does not go through to the
/// pane under it.
#[gpui::test]
fn a_click_on_the_title_of_the_panel_leaves_it_open(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.report(pane, "First work", &["Keep the old one?"], &[]);
    benterm.click("session-report-line-0");
    assert_eq!(benterm.panel(), Some(pane));

    // The title is above the body, which scrolls, so it is in view.
    benterm.draw();
    let title = benterm.cx.debug_bounds("report-panel-title").unwrap();
    benterm.cx.simulate_click(title.center(), Modifiers::none());
    benterm.cx.run_until_parked();

    assert_eq!(benterm.panel(), Some(pane), "the panel stays open");
    assert!(benterm.drawn("report-panel"));
    assert!(!benterm.pane_has_keyboard());
    // The panel has the keyboard still, so Escape closes it.
    benterm.cx.simulate_keystrokes("escape");
    assert_eq!(benterm.panel(), None);
}

/// The answers are chosen question by question and go to the agent in
/// one message, from the one button at the end of the questions. The
/// message is one line, so that a terminal that takes no bracketed
/// paste, as the pane of the test, does not take a line break for Enter
/// and send the first answer alone.
#[gpui::test]
fn the_answers_to_all_the_questions_go_to_the_agent_as_one_message(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.wait_until("the agent's program", |benterm| {
        benterm.screen(pane).contains("ready")
    });
    benterm.report(
        pane,
        "Work",
        &["Keep the old one?", "Tell the others?"],
        &[],
    );
    benterm.stop(pane);
    benterm.click("session-report-line-0");
    assert!(benterm.drawn("report-panel-send"));

    // Keep, in place of the recommended Drop, for the second question.
    benterm.click("report-panel-option-1-0");
    benterm.click("report-panel-send");

    benterm.wait_until("the answers on the agent's screen", |benterm| {
        benterm.lines(pane).len() >= 2
    });
    assert_eq!(
        benterm.lines(pane),
        vec![
            "ready",
            "> Regarding \"Keep the old one?\": proceed with Drop. \
             Regarding \"Tell the others?\": proceed with Keep.",
        ]
    );
    assert_eq!(benterm.panel(), None, "the panel closes once they are sent");
}

/// A report of one question has the same one button.
#[gpui::test]
fn the_one_answer_of_a_report_of_one_question_goes_from_the_same_button(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.wait_until("the agent's program", |benterm| {
        benterm.screen(pane).contains("ready")
    });
    benterm.report(pane, "Work", &["Keep the old one?"], &[]);
    benterm.stop(pane);
    benterm.click("session-report-line-0");

    benterm.click("report-panel-send");

    benterm.wait_until("the answer on the agent's screen", |benterm| {
        benterm.lines(pane).len() >= 2
    });
    assert_eq!(
        benterm.lines(pane),
        vec![
            "ready",
            "> Regarding \"Keep the old one?\": proceed with Drop."
        ]
    );
    assert_eq!(benterm.panel(), None);
}

/// A question without a recommended choice has no answer until one is
/// chosen; while one has none, nothing goes, and the panel names it.
#[gpui::test]
fn nothing_goes_while_a_question_has_no_answer_and_the_panel_names_it(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.wait_until("the agent's program", |benterm| {
        benterm.screen(pane).contains("ready")
    });
    benterm.report_deciding(
        pane,
        vec![
            decision("Keep the old one?", "Drop"),
            decision("Tell the others?", ""),
            decision("Ship it?", ""),
        ],
    );
    benterm.stop(pane);
    benterm.click("session-report-line-0");
    assert_eq!(benterm.note(), None);

    benterm.click("report-panel-send");

    assert_eq!(benterm.panel(), Some(pane), "the panel stays open");
    assert_eq!(
        benterm.note().as_deref(),
        Some("Choose answers to \"Tell the others?\" and \"Ship it?\" first.")
    );
    assert!(benterm.drawn("report-panel-note"));

    benterm.click("report-panel-option-1-0");
    assert_eq!(benterm.note(), None, "a choice takes the note away");
    benterm.click("report-panel-send");
    assert_eq!(
        benterm.note().as_deref(),
        Some("Choose an answer to \"Ship it?\" first.")
    );
    assert_eq!(benterm.lines(pane), vec!["ready"], "nothing was sent");

    benterm.click("report-panel-option-2-1");
    benterm.click("report-panel-send");

    benterm.wait_until("the answers on the agent's screen", |benterm| {
        benterm.lines(pane).len() >= 2
    });
    assert_eq!(
        benterm.lines(pane),
        vec![
            "ready",
            "> Regarding \"Keep the old one?\": proceed with Drop. \
             Regarding \"Tell the others?\": proceed with Keep. \
             Regarding \"Ship it?\": proceed with Drop.",
        ]
    );
    assert_eq!(benterm.panel(), None);
}

/// An agent at work takes no answer: the panel says why beside the
/// button, and what to do, and stays open.
#[gpui::test]
fn the_panel_says_why_the_answers_did_not_go_to_an_agent_at_work(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.wait_until("the agent's program", |benterm| {
        benterm.screen(pane).contains("ready")
    });
    benterm.report(pane, "Work", &["Keep the old one?"], &[]);
    benterm.click("session-report-line-0");

    benterm.click("report-panel-send");

    assert_eq!(benterm.panel(), Some(pane), "the panel stays open");
    assert_eq!(
        benterm.note().as_deref(),
        Some("The agent is working, not waiting for input, so send again once it stops.")
    );
    assert!(benterm.drawn("report-panel-note"));
    assert_eq!(benterm.lines(pane), vec!["ready"], "nothing was sent");

    // Once the turn ends, the same button sends them.
    benterm.stop(pane);
    benterm.click("report-panel-send");
    benterm.wait_until("the answer on the agent's screen", |benterm| {
        benterm.lines(pane).len() >= 2
    });
    assert_eq!(benterm.panel(), None);
}

/// An agent that asks a permission would take the answers for its
/// answer to that.
#[gpui::test]
fn the_panel_says_why_the_answers_did_not_go_to_an_agent_that_asks(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.wait_until("the agent's program", |benterm| {
        benterm.screen(pane).contains("ready")
    });
    benterm.report(pane, "Work", &["Keep the old one?"], &[]);
    benterm.hook(pane, "PermissionRequest");
    benterm.click("session-report-line-0");

    benterm.click("report-panel-send");

    assert_eq!(benterm.panel(), Some(pane));
    assert_eq!(
        benterm.note().as_deref(),
        Some("The agent is waiting for an answer in its pane, so answer it there first.")
    );
    assert_eq!(benterm.lines(pane), vec!["ready"]);
}

/// Nothing goes to the agent of a terminal that has closed, and the
/// reason says so.
#[gpui::test]
fn nothing_goes_to_the_agent_of_a_closed_terminal_and_the_reason_says_so(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let _first = benterm.agent();
    let second = benterm.split();
    benterm.start_turn(second);
    benterm.stop(second);
    let kill = KillAgent {
        agent: AgentTarget::Pane(ApiPaneId::new(second.get())),
    };
    benterm.call(kill).unwrap();
    benterm.cx.run_until_parked();

    let sent = benterm
        .window
        .update(&mut benterm.cx, |root, _, cx| {
            root.reply_to_session(second, "Proceed.", cx)
        })
        .unwrap();

    assert_eq!(sent, Err(Unsent::Gone));
    assert_eq!(
        Unsent::Gone.reason(),
        "The agent's terminal has closed, so start the agent again to send this."
    );
}

/// The arrows move the cursor from choice to choice, on from one
/// question to the next, Enter chooses the choice at the cursor, and
/// Cmd-Enter sends the answers.
#[gpui::test]
fn the_keyboard_moves_between_the_choices_chooses_and_sends(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.wait_until("the agent's program", |benterm| {
        benterm.screen(pane).contains("ready")
    });
    benterm.report(
        pane,
        "Work",
        &["Keep the old one?", "Tell the others?"],
        &[],
    );
    benterm.stop(pane);
    benterm.cx.simulate_keystrokes("cmd-shift-s down r");
    assert_eq!(benterm.panel(), Some(pane));
    assert!(benterm.drawn("report-panel-keys"));

    // At the chosen choice of the first question: the recommended Drop.
    assert_eq!(benterm.cursor(), Some((0, 1)));
    benterm.cx.simulate_keystrokes("up");
    assert_eq!(benterm.cursor(), Some((0, 0)));
    benterm.cx.simulate_keystrokes("up");
    assert_eq!(
        benterm.cursor(),
        Some((0, 0)),
        "the first choice is the top"
    );
    benterm.cx.simulate_keystrokes("down down");
    assert_eq!(benterm.cursor(), Some((1, 0)), "on to the next question");
    benterm.cx.simulate_keystrokes("down down");
    assert_eq!(benterm.cursor(), Some((1, 1)), "the last choice is the end");

    benterm.cx.simulate_keystrokes("up enter");
    benterm.cx.simulate_keystrokes("cmd-enter");

    benterm.wait_until("the answers on the agent's screen", |benterm| {
        benterm.lines(pane).len() >= 2
    });
    assert_eq!(
        benterm.lines(pane),
        vec![
            "ready",
            "> Regarding \"Keep the old one?\": proceed with Drop. \
             Regarding \"Tell the others?\": proceed with Keep.",
        ]
    );
    assert_eq!(benterm.panel(), None);
}

/// The choice at the cursor has a frame, which stays in view while the
/// cursor moves down the questions, and a click moves the cursor too.
#[gpui::test]
fn the_choice_at_the_cursor_is_framed_and_in_view(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.report(
        pane,
        "Work",
        &[
            "Keep the old one?",
            "Tell the others?",
            "Ship it?",
            "Ask again?",
        ],
        &[],
    );
    benterm.click("session-report-line-0");

    benterm.draw();
    let frame = benterm.cx.debug_bounds("report-panel-cursor").unwrap();
    let choice = benterm.cx.debug_bounds("report-panel-option-0-1").unwrap();
    assert_eq!(frame, choice, "the frame is around the chosen choice");

    benterm
        .cx
        .simulate_keystrokes("down down down down down down");
    assert_eq!(benterm.cursor(), Some((3, 1)));
    benterm.draw();
    let panel = benterm.cx.debug_bounds("report-panel").unwrap();
    let frame = benterm.cx.debug_bounds("report-panel-cursor").unwrap();
    let choice = benterm.cx.debug_bounds("report-panel-option-3-1").unwrap();
    assert_eq!(frame, choice);
    assert!(
        frame.bottom() <= panel.bottom() && frame.top() >= panel.top(),
        "the frame {frame:?} is in the panel {panel:?}"
    );

    benterm.click("report-panel-option-2-0");
    assert_eq!(benterm.cursor(), Some((2, 0)));
}

/// Whether `inner` is within `outer`.
fn within(inner: gpui::Bounds<gpui::Pixels>, outer: gpui::Bounds<gpui::Pixels>) -> bool {
    inner.top() >= outer.top() && inner.bottom() <= outer.bottom()
}

/// A new report in the open panel has answers of its own: the choice
/// made for the question of the old report at the same place is not an
/// answer to the new one.
#[gpui::test]
fn a_new_report_in_the_open_panel_starts_its_answers_anew(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.wait_until("the agent's program", |benterm| {
        benterm.screen(pane).contains("ready")
    });
    benterm.report(pane, "Work", &["Keep the old one?"], &[]);
    benterm.stop(pane);
    benterm.click("session-report-line-0");
    benterm.cx.simulate_keystrokes("up");
    assert_eq!(benterm.cursor(), Some((0, 0)));

    benterm.report_deciding(
        pane,
        vec![json!({
            "question": "Ship it?",
            "options": [
                {"label": "Ship", "effect": "It goes out."},
                {"label": "Wait", "effect": "It stays."},
            ],
            "recommend": "",
            "reason": "It is up to you.",
        })],
    );
    assert_eq!(benterm.panel(), Some(pane));
    assert_eq!(benterm.cursor(), Some((0, 0)));
    benterm.click("report-panel-send");

    assert_eq!(
        benterm.note().as_deref(),
        Some("Choose an answer to \"Ship it?\" first.")
    );
    assert_eq!(benterm.lines(pane), vec!["ready"], "nothing was sent");
}

/// The answers wait for an agent whose program has told that it works,
/// though the window has not heard of it yet.
#[gpui::test]
fn the_answers_wait_for_an_agent_that_has_just_told_it_works(cx: &mut TestAppContext) {
    let mut benterm = open_running(cx, |dir| {
        let go = dir.join("go");
        format!(
            r#"stty -echo; echo ready; printf '\033]7501;state=done\033\\'; while [ ! -e '{}' ]; do sleep 0.05; done; printf '\033]7501;state=working\033\\'; while read line; do echo "> $line"; done"#,
            go.display()
        )
    });
    let pane = benterm.focused();
    benterm.wait_until("the agent's program", |benterm| {
        benterm.screen(pane).contains("ready")
    });
    benterm.wait_until("the program to tell it is done", |benterm| {
        benterm.state() == AgentState::Done
    });
    benterm.report(pane, "Work", &["Keep the old one?"], &[]);
    benterm
        .window
        .update(&mut benterm.cx, |root, window, cx| {
            root.open_report(pane, window, cx)
        })
        .unwrap();
    benterm.draw();
    benterm.scroll_into_view("report-panel-send");
    let send = benterm.cx.debug_bounds("report-panel-send").unwrap();

    // The program tells it works; the terminal reads it on its own
    // thread, and the window is not given the time to hear of it.
    let go = benterm._dir.path().join("go");
    fs::write(go, "").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    benterm.cx.simulate_click(send.center(), Modifiers::none());
    benterm.cx.run_until_parked();

    assert_eq!(benterm.panel(), Some(pane), "the panel stays open");
    assert_eq!(
        benterm.note().as_deref(),
        Some("The agent is working, not waiting for input, so send again once it stops.")
    );
    assert_eq!(benterm.lines(pane), vec!["ready"]);
    assert_eq!(benterm.state(), AgentState::Working);
}

/// The reason Cmd-Enter sent nothing is beside the button, which the
/// panel scrolls to, wherever the panel was scrolled.
#[gpui::test]
fn the_reason_cmd_enter_sent_nothing_is_scrolled_into_view(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.report(
        pane,
        "Work",
        &[
            "Keep the old one?",
            "Tell the others?",
            "Ship it?",
            "Ask again?",
            "Write it down?",
        ],
        &[],
    );
    benterm.click("session-report-line-0");

    benterm.cx.simulate_keystrokes("cmd-enter");
    benterm.draw();
    benterm.draw();

    assert!(benterm.note().is_some());
    let panel = benterm.cx.debug_bounds("report-panel").unwrap();
    let note = benterm.cx.debug_bounds("report-panel-note").unwrap();
    assert!(
        within(note, panel),
        "the note {note:?} is in the panel {panel:?}"
    );
}

/// In a question taller than the panel, the frame of a choice low in it
/// is scrolled into view, not only the top of the question.
#[gpui::test]
fn the_frame_of_a_low_choice_of_a_tall_question_is_in_view(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    let options: Vec<_> = (0..16)
        .map(|n| json!({"label": format!("Choice {n}"), "effect": "Something happens."}))
        .collect();
    benterm.report_deciding(
        pane,
        vec![json!({
            "question": "Which one?",
            "options": options,
            "recommend": "",
            "reason": "Any will do.",
        })],
    );
    benterm.click("session-report-line-0");

    for _ in 0..15 {
        benterm.cx.simulate_keystrokes("down");
        benterm.draw();
    }
    benterm.draw();

    assert_eq!(benterm.cursor(), Some((0, 15)));
    let panel = benterm.cx.debug_bounds("report-panel").unwrap();
    let frame = benterm.cx.debug_bounds("report-panel-cursor").unwrap();
    assert!(
        within(frame, panel),
        "the frame {frame:?} is in the panel {panel:?}"
    );
}

/// A choice without a label, which a report the check let through with
/// problems may have, is shown as no answer, and is none: a click on it
/// does not make it one.
#[gpui::test]
fn a_choice_without_a_label_is_no_answer(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.wait_until("the agent's program", |benterm| {
        benterm.screen(pane).contains("ready")
    });
    let mut report = checked(pane, "Work", &[], &["a choice has no label."]);
    let mut value = serde_json::to_value(&report.report).unwrap();
    value["decisions"] = json!([{
        "question": "Go on?",
        "options": [
            {"label": " ", "effect": "Nothing is said."},
            {"label": "Go", "effect": "It goes on."},
        ],
        "recommend": "",
        "reason": "",
    }]);
    report.report = serde_json::from_value(value).unwrap();
    benterm.call(report).unwrap();
    benterm.stop(pane);
    benterm.click("session-report-line-0");

    benterm.click("report-panel-option-0-0");
    benterm.click("report-panel-send");

    assert_eq!(
        benterm.note().as_deref(),
        Some("Choose an answer to \"Go on?\" first.")
    );
    assert_eq!(benterm.lines(pane), vec!["ready"], "nothing was sent");
}

/// A line break in a label is a space in the answer, as the panel shows
/// the label on one line.
#[gpui::test]
fn a_line_break_in_a_label_is_a_space_in_the_answer(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.wait_until("the agent's program", |benterm| {
        benterm.screen(pane).contains("ready")
    });
    benterm.report_deciding(
        pane,
        vec![json!({
            "question": "Keep the old one?",
            "options": [
                {"label": "Keep\nboth", "effect": "Both stay."},
                {"label": "Drop", "effect": "Only the new one stays."},
            ],
            "recommend": "Keep\nboth",
            "reason": "",
        })],
    );
    benterm.stop(pane);
    benterm.click("session-report-line-0");

    benterm.click("report-panel-send");

    benterm.wait_until("the answer on the agent's screen", |benterm| {
        benterm.lines(pane).len() >= 2
    });
    assert_eq!(
        benterm.lines(pane),
        vec![
            "ready",
            "> Regarding \"Keep the old one?\": proceed with Keep both.",
        ]
    );
    assert_eq!(benterm.panel(), None);
}

/// A report without questions has a field for a reply too: what is
/// written there goes to the agent with Enter, and the panel closes.
#[gpui::test]
fn a_report_without_questions_takes_a_reply_written_in_the_panel(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.wait_until("the agent's program", |benterm| {
        benterm.screen(pane).contains("ready")
    });
    benterm.report(pane, "Work", &[], &[]);
    benterm.stop(pane);
    benterm.click("session-report-line-0");
    assert_eq!(benterm.panel(), Some(pane));

    benterm.click("report-panel-reply");
    benterm.cx.simulate_input("Rename it too");
    assert_eq!(benterm.reply().as_deref(), Some("Rename it too"));
    benterm.cx.simulate_keystrokes("enter");

    benterm.wait_until("the reply on the agent's screen", |benterm| {
        benterm.lines(pane).len() >= 2
    });
    assert_eq!(benterm.lines(pane), vec!["ready", "> Rename it too"]);
    assert_eq!(benterm.panel(), None, "the panel closes once it is sent");
}

/// A reply written in the panel of a report with questions is an answer
/// other than the choices: it goes in their place, from the same button.
#[gpui::test]
fn a_reply_written_in_the_panel_goes_in_place_of_the_choices(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.wait_until("the agent's program", |benterm| {
        benterm.screen(pane).contains("ready")
    });
    benterm.report(pane, "Work", &["Keep the old one?"], &[]);
    benterm.stop(pane);
    benterm.click("session-report-line-0");

    benterm.click("report-panel-reply");
    benterm.cx.simulate_input("Keep it until Friday");
    benterm.click("report-panel-send");

    benterm.wait_until("the reply on the agent's screen", |benterm| {
        benterm.lines(pane).len() >= 2
    });
    assert_eq!(benterm.lines(pane), vec!["ready", "> Keep it until Friday"]);
    assert_eq!(benterm.panel(), None);
}

/// The panel goes on to the diff of the workspace of the report's agent.
#[gpui::test]
fn the_panel_opens_the_diff_of_the_workspace_of_its_report(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.report(pane, "Work", &[], &[]);
    benterm.click("session-report-line-0");
    assert_eq!(benterm.panel(), Some(pane));

    // The button is above the body, which scrolls, so it is in view.
    benterm.draw();
    let diff = benterm.cx.debug_bounds("report-panel-diff").unwrap();
    benterm.cx.simulate_click(diff.center(), Modifiers::none());
    benterm.cx.run_until_parked();

    assert_eq!(benterm.panel(), None);
    assert_eq!(benterm.root(|root, _| root.main_view()), MainView::Diff);
}

/// The answers chosen and the reply written stay when the panel closes,
/// by Escape or by the keyboard going elsewhere, and are there when it
/// opens again.
#[gpui::test]
fn the_answers_stay_when_the_panel_is_closed_and_opened_again(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.wait_until("the agent's program", |benterm| {
        benterm.screen(pane).contains("ready")
    });
    benterm.report(
        pane,
        "Work",
        &["Keep the old one?", "Tell the others?"],
        &[],
    );
    benterm.stop(pane);
    benterm.click("session-report-line-0");
    // Keep, in place of the recommended Drop, for the second question.
    benterm.click("report-panel-option-1-0");
    benterm.cx.simulate_keystrokes("escape");
    assert_eq!(benterm.panel(), None);

    benterm.click("session-report-line-0");
    benterm.click("report-panel-reply");
    benterm.cx.simulate_input("Later");
    // The keyboard goes to the sidebar's search.
    benterm.cx.simulate_keystrokes("cmd-shift-s");
    assert_eq!(benterm.panel(), None);

    benterm.click("session-report-line-0");
    assert_eq!(benterm.reply().as_deref(), Some("Later"));
    benterm.click("report-panel-reply");
    benterm.cx.simulate_keystrokes("cmd-a backspace");
    benterm.click("report-panel-send");

    benterm.wait_until("the answers on the agent's screen", |benterm| {
        benterm.lines(pane).len() >= 2
    });
    assert_eq!(
        benterm.lines(pane),
        vec![
            "ready",
            "> Regarding \"Keep the old one?\": proceed with Drop. \
             Regarding \"Tell the others?\": proceed with Keep.",
        ]
    );
}

/// Once the answers are sent, or the report is a new one, the panel
/// opens with the recommended choices and an empty field again.
#[gpui::test]
fn the_answers_kept_go_with_the_sending_and_with_a_new_report(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let pane = benterm.agent();
    benterm.wait_until("the agent's program", |benterm| {
        benterm.screen(pane).contains("ready")
    });
    benterm.report(pane, "Work", &["Keep the old one?"], &[]);
    benterm.stop(pane);
    benterm.click("session-report-line-0");
    benterm.click("report-panel-option-0-0");
    benterm.click("report-panel-send");
    benterm.wait_until("the answer on the agent's screen", |benterm| {
        benterm.lines(pane).len() >= 2
    });
    assert_eq!(benterm.panel(), None);

    // Sent: the same report opens with the recommended Drop.
    benterm.stop(pane);
    benterm.click("session-report-line-0");
    benterm.click("report-panel-option-0-0");
    benterm.click("report-panel-reply");
    benterm.cx.simulate_input("Later");
    benterm.cx.simulate_keystrokes("escape");
    assert_eq!(benterm.panel(), None);

    // A new report while the panel is closed.
    benterm.report(pane, "Work", &["Keep the old one?"], &[]);
    benterm.click("session-report-line-0");
    assert_eq!(benterm.reply().as_deref(), Some(""));
    benterm.click("report-panel-send");
    benterm.wait_until("the second answer on the agent's screen", |benterm| {
        benterm.lines(pane).len() >= 3
    });
    assert_eq!(
        benterm.lines(pane).last().map(String::as_str),
        Some("> Regarding \"Keep the old one?\": proceed with Drop.")
    );
}
