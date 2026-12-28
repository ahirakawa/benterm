//! The Needs You list: the questions bots ask with `bot.ask`, and the
//! bots that wait for a permission or an answer in their terminals. It
//! opens from the Bots part of the sidebar, each bot's row there counts
//! what waits for it, and the questions are still there after a restart.
//! An answer goes to the bot's terminal while it runs, or else into its
//! first message when it next starts.
//!
//! The window is a real one, and `claude` is a made-up one that writes
//! down its arguments and what it is given to read.

#[path = "common/old_look.rs"]
mod old_look;
use old_look::old_look;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use benterm_agent::HookEvent;
use benterm_ipc::{
    AskUser, AskedQuestion, Client, ClientError, ErrorCode, Method, PaneId as ApiPaneId,
};
use benterm_task::{BotAsks, BotStore, BotValues, bot_asks_path_beside, bots_path_beside};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, NeedsYou, StartedTerminal, bind_keys, ipc};
use gpui::{Modifiers, TestAppContext, VisualTestContext, WindowHandle};

#[path = "common/fake_claude.rs"]
mod fake_claude;
use fake_claude::{fake_claude, given, let_go};

const TIMEOUT: Duration = Duration::from_secs(10);

struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

struct App {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    root: PathBuf,
    socket: PathBuf,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("config/roles")).unwrap();
        std::fs::write(root.join("config/config.toml"), "").unwrap();
        std::fs::create_dir_all(root.join("fake")).unwrap();
        fake_bot_gate(&root.join("fake/benterm"));
        std::fs::create_dir_all(root.join("args")).unwrap();
        fake_claude(&root.join("fake/claude"), &root.join("args"), "");
        let place = Self { _dir: dir, root };
        place.make("keeper");
        place
    }

    fn session(&self) -> PathBuf {
        self.root.join("state/session.json")
    }

    fn make(&self, name: &str) {
        BotStore::open(Some(&bots_path_beside(&self.session())))
            .create(BotValues {
                name: name.into(),
                ..BotValues::default()
            })
            .unwrap();
    }

    fn asks(&self) -> BotAsks {
        BotAsks::open(Some(&bot_asks_path_beside(&self.session())))
    }

    /// Makes the window the one of before, whose sidebar has the Bots
    /// part with the button of the list and the rows of the bots.
    fn old_look(&self) {
        std::fs::write(self.root.join("config/config.toml"), old_look("")).unwrap();
    }

    fn open(&self, cx: &mut TestAppContext, socket: &str) -> App {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let mut pty = PtyConfig::command("/bin/sh", ["-i"]);
        pty.cwd = Some(self.root.clone());
        pty.env = vec![(
            "PATH".into(),
            format!("{}:/usr/bin:/bin", self.root.join("fake").display()).into(),
        )];
        let socket = self.root.join(socket);
        let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
        let feed = ConfigFeed::watch(&self.root.join("config/config.toml"));
        let window = cx
            .update(|cx| {
                ipc::open_session_window(
                    pty,
                    start,
                    Some(socket.clone()),
                    Some(self.session()),
                    feed,
                    cx,
                )
            })
            .unwrap();
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.update(|window, _| window.activate_window());
        vcx.run_until_parked();
        App {
            window,
            cx: vcx,
            root: self.root.clone(),
            socket,
        }
    }
}

fn asked(question: &str, options: &[&str]) -> AskedQuestion {
    AskedQuestion {
        question: question.into(),
        options: options.iter().map(|option| (*option).to_owned()).collect(),
    }
}

impl App {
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

    fn root<T>(&mut self, read: impl FnOnce(&BentermWindow, &gpui::App) -> T) -> T {
        self.window.read_with(&self.cx, read).unwrap()
    }

    fn update<T>(
        &mut self,
        change: impl FnOnce(
            &mut BentermWindow,
            &mut gpui::Window,
            &mut gpui::Context<BentermWindow>,
        ) -> T,
    ) -> T {
        self.window.update(&mut self.cx, change).unwrap()
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        let _ = self
            .window
            .update(&mut self.cx, |_, window, _| window.refresh());
        self.cx.run_until_parked();
    }

    fn click(&mut self, selector: &'static str) {
        self.draw();
        let bounds = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        self.cx.simulate_click(bounds.center(), Modifiers::none());
        self.pass_time();
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.draw();
        self.cx.debug_bounds(selector).is_some()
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

    fn start_bot(&mut self, name: &str) -> u64 {
        let name_owned = name.to_owned();
        self.update(move |root, window, cx| root.open_bot(&name_owned, window, cx));
        let mut pane = None;
        self.wait_until("the bot's agent", |app| {
            pane = app.root(|root, _| root.bot_agent(name).map(|pane| pane.get()));
            pane.is_some()
        });
        let pane = pane.unwrap();
        let args = self.root.join("args").join(pane.to_string());
        self.wait_until("the agent's arguments", |_| args.exists());
        pane
    }

    fn first_message(&mut self, pane: u64) -> String {
        let args = std::fs::read_to_string(self.root.join("args").join(pane.to_string())).unwrap();
        args.split('\0')
            .rfind(|arg| !arg.is_empty())
            .unwrap()
            .to_owned()
    }

    fn hook(&mut self, event: &'static str) {
        self.update(|root, _, cx| {
            // The terminal of the bot that runs, behind the window.
            let view = root
                .bots()
                .iter()
                .find_map(|bot| root.bot_agent(&bot.name))
                .and_then(|bot| root.terminal_with_id(bot, cx))
                .unwrap();
            view.update(cx, |view, cx| {
                view.report_hook(&HookEvent::new("claude", event).with_session("s1"), cx);
            });
        });
        self.pass_time();
    }

    /// Lets the made-up claude of `pane` go on to read what it is given,
    /// and gives the window the time to read the program in front again.
    /// The hooks told before came while the made-up claude was in front.
    fn go_on(&mut self, pane: u64) {
        let args = self.root.join("args");
        let_go(&args, pane);
        let given = given(&args, pane);
        self.wait_until("the made-up claude to read", |_| given.exists());
        std::thread::sleep(Duration::from_millis(50));
        self.cx.run_until_parked();
        self.cx.executor().advance_clock(Duration::from_secs(1));
        self.cx.run_until_parked();
    }

    fn needs_you(&mut self) -> Vec<NeedsYou> {
        self.update(|root, _, cx| root.needs_you(cx))
    }

    fn count(&mut self, bot: &str) -> usize {
        self.update(|root, _, cx| root.bot_needs_you_count(bot, cx))
    }
}

#[gpui::test]
fn a_bot_asks_from_its_pane_and_the_question_is_in_the_list_and_counted(cx: &mut TestAppContext) {
    let place = Place::new();
    place.old_look();
    let mut app = place.open(cx, "benterm.sock");
    let pane = app.start_bot("keeper");

    let taken = app
        .call(AskUser {
            pane: ApiPaneId::new(pane),
            questions: vec![asked("どちらで直しますか", &["A", "B"])],
        })
        .unwrap();
    app.pass_time();

    let rows = app.needs_you();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let NeedsYou::Question(ask) = &rows[0] else {
        panic!("{rows:?}");
    };
    assert_eq!(ask.id, taken.id);
    assert_eq!(ask.bot, "keeper");
    assert_eq!(ask.questions[0].text, "どちらで直しますか");
    assert_eq!(app.count("keeper"), 1);
    assert!(
        app.drawn("bot-needs-0"),
        "the row of the bot shows the count"
    );
}

#[gpui::test]
fn only_the_pane_of_a_bot_asks(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx, "benterm.sock");
    let shell = app.root(|root, cx| root.grid(cx).read(cx).focused().get());
    let error = app
        .call(AskUser {
            pane: ApiPaneId::new(shell),
            questions: vec![asked("q", &[])],
        })
        .unwrap_err();
    assert!(
        matches!(&error, ClientError::Api(api) if api.code == ErrorCode::Forbidden),
        "{error:?}"
    );
    assert!(app.needs_you().is_empty());
    assert!(place.asks().asks().unwrap().is_empty());
}

#[gpui::test]
fn an_ask_over_the_limits_is_refused_with_the_reason(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx, "benterm.sock");
    let pane = app.start_bot("keeper");
    let six = (0..6).map(|n| asked(&format!("q{n}"), &[])).collect();
    let error = app
        .call(AskUser {
            pane: ApiPaneId::new(pane),
            questions: six,
        })
        .unwrap_err();
    assert!(
        matches!(&error, ClientError::Api(api) if api.code == ErrorCode::InvalidParams && api.message.contains('5')),
        "{error:?}"
    );
    assert!(app.needs_you().is_empty());
}

#[gpui::test]
fn the_questions_are_in_the_list_after_a_restart(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx, "benterm.sock");
    let pane = app.start_bot("keeper");
    app.call(AskUser {
        pane: ApiPaneId::new(pane),
        questions: vec![asked("どちらで直しますか", &["A", "B"])],
    })
    .unwrap();
    app.pass_time();
    app.window
        .update(&mut app.cx, |_, window, _| window.remove_window())
        .unwrap();

    let mut app = place.open(cx, "reopened.sock");
    let rows = app.needs_you();
    assert!(
        matches!(&rows[..], [NeedsYou::Question(ask)] if ask.questions[0].text == "どちらで直しますか"),
        "{rows:?}"
    );
    assert_eq!(app.count("keeper"), 1);
}

#[gpui::test]
fn an_answer_goes_to_the_terminal_of_the_bot_while_it_runs(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx, "benterm.sock");
    let pane = app.start_bot("keeper");
    let id = app
        .call(AskUser {
            pane: ApiPaneId::new(pane),
            questions: vec![asked("どちらで直しますか", &["A", "B"])],
        })
        .unwrap()
        .id;
    app.hook("Stop");
    app.go_on(pane);

    app.update(|root, window, cx| root.open_needs_you(window, cx));
    assert!(app.drawn("needs-you"));
    app.click("needs-you-option-0-0-1");
    app.click("needs-you-send-0");

    let given = app.root.join("args").join(format!("{pane}.in"));
    app.wait_until("the bot is given the answer", |_| {
        std::fs::read_to_string(&given).is_ok_and(|text| text.contains("B"))
    });
    let text = std::fs::read_to_string(&given).unwrap();
    assert!(text.contains("どちらで直しますか"), "{text}");
    assert!(app.needs_you().is_empty());
    assert!(place.asks().asks().unwrap().is_empty(), "{id}");
    assert_eq!(app.count("keeper"), 0);
}

#[gpui::test]
fn an_answer_in_the_users_words_goes_in_the_first_message_of_a_bot_that_is_not_running(
    cx: &mut TestAppContext,
) {
    let place = Place::new();
    let id = place
        .asks()
        .ask(
            "keeper",
            vec![benterm_task::BotQuestion {
                text: "期限はありますか".into(),
                options: vec!["ない".into()],
            }],
        )
        .unwrap();
    let mut app = place.open(cx, "benterm.sock");
    assert_eq!(app.root(|root, _| root.bot_agent("keeper")), None);

    app.update(|root, window, cx| root.open_needs_you(window, cx));
    app.click("needs-you-reply-0-0");
    app.cx.simulate_input("来週まで");
    app.click("needs-you-send-0");
    assert!(app.needs_you().is_empty(), "answered");
    assert_eq!(app.count("keeper"), 0);
    let kept = place.asks().answered("keeper").unwrap();
    assert_eq!(kept[0].id, id);
    assert_eq!(
        kept[0].answers.as_deref(),
        Some(&["来週まで".to_owned()][..])
    );

    let pane = app.start_bot("keeper");
    let message = app.first_message(pane);
    assert!(message.contains("期限はありますか"), "{message}");
    assert!(message.contains("来週まで"), "{message}");
    assert!(place.asks().asks().unwrap().is_empty(), "given to the bot");
}

#[gpui::test]
fn a_question_without_an_answer_is_not_sent(cx: &mut TestAppContext) {
    let place = Place::new();
    place
        .asks()
        .ask(
            "keeper",
            vec![benterm_task::BotQuestion {
                text: "どちらで".into(),
                options: vec!["A".into()],
            }],
        )
        .unwrap();
    let mut app = place.open(cx, "benterm.sock");
    app.update(|root, window, cx| root.open_needs_you(window, cx));
    app.click("needs-you-send-0");
    assert_eq!(app.needs_you().len(), 1);
    let note = app
        .root(|root, _| root.needs_you_note(0))
        .unwrap_or_default();
    assert!(note.contains("どちらで"), "{note}");
}

#[gpui::test]
fn a_bot_that_waits_for_a_permission_is_in_the_list(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx, "benterm.sock");
    let pane = app.start_bot("keeper");
    app.hook("SessionStart");
    app.hook("PermissionRequest");
    app.go_on(pane);
    app.wait_until("the bot waits", |app| !app.needs_you().is_empty());
    let rows = app.needs_you();
    assert!(
        matches!(&rows[..], [NeedsYou::Waiting { bot, pane: at, .. }] if bot == "keeper" && at.get() == pane),
        "{rows:?}"
    );
    assert_eq!(app.count("keeper"), 1);
}

#[gpui::test]
fn the_list_opens_from_the_bots_part_of_the_sidebar_and_says_when_it_is_empty(
    cx: &mut TestAppContext,
) {
    let place = Place::new();
    place.old_look();
    let mut app = place.open(cx, "benterm.sock");
    assert!(!app.drawn("needs-you"));
    app.click("bots-needs-you");
    assert!(app.drawn("needs-you"));
    assert!(app.drawn("needs-you-empty"));
    // With how to make a bot, which can be hidden.
    assert!(app.drawn("hint-bots"));
    assert!(app.drawn("hint-hide-bots"));
    app.cx.simulate_keystrokes("escape");
    app.pass_time();
    assert!(!app.drawn("needs-you"));
}

/// A made-up benterm whose bot-gate leaves the memory file of the home it
/// is given to the permissions and denies anything else, as the app tries
/// it before a bot starts.
fn fake_bot_gate(path: &std::path::Path) {
    std::fs::write(
        path,
        r#"#!/bin/sh
[ "$1" = bot-gate ] && [ -n "$2" ] || exit 1
grep -q "\"file_path\":\"$2/MEMORY.md\"" || echo '{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"x"}}'
"#,
    )
    .unwrap();
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
}

#[gpui::test]
fn a_question_of_a_bot_gives_the_edge_of_the_window_the_color_of_a_wait(cx: &mut TestAppContext) {
    let place = Place::new();
    std::fs::write(
        place.root.join("config/config.toml"),
        "[ui]\nwindow_edge = true\n",
    )
    .unwrap();
    let mut app = place.open(cx, "benterm.sock");
    let pane = app.start_bot("keeper");
    assert!(!app.drawn("window-edge:waiting"));
    app.call(AskUser {
        pane: ApiPaneId::new(pane),
        questions: vec![asked("どちらで直しますか", &["A", "B"])],
    })
    .unwrap();
    app.wait_until("the edge of a wait", |app| app.drawn("window-edge:waiting"));
}
