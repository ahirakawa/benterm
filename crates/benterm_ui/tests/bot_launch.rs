//! Starting a bot from the sidebar: it runs as an agent without a parent
//! and with the pane's credential only, in its home, with the settings
//! that keep it to reading and to its memory file. Choosing it again
//! opens the same terminal. What its pane may ask of the app is in
//! `crates/benterm/tests/bots_talk.rs`. Its conversation is not taken up again after
//! a restart.
//!
//! The window is a real one, and `claude` is a made-up one that writes
//! down its arguments, its variables and its directory.

#[path = "common/bot_rows.rs"]
mod bot_rows;

#[path = "common/old_look.rs"]
mod old_look;
use old_look::old_look_file;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use benterm_agent::{HookEvent, WaitReason};
use benterm_session::{Node, Session};
use benterm_task::{
    BOT_MEMORY_FILE, BotConstraint, BotLaunch, BotStore, BotValues, bot_settings, bots_path_beside,
};
use benterm_terminal::PtyConfig;
use benterm_ui::session_rows::SessionState;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, FocusSidebar, StartedTerminal, bind_keys, ipc};
use gpui::{Modifiers, TestAppContext, VisualTestContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(10);

/// Claude Code asking at start-up whether to trust the folder.
const CLAUDE_TRUST: &[&str] = &[
    " Accessing workspace:",
    " Claude Code will be able to read, edit, and run files here.",
    "",
    " \u{276f} No, exit",
    "   Yes, I trust this folder",
    "",
    " Enter to confirm \u{b7} Esc to cancel",
];

struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

struct App {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    root: PathBuf,
}

fn executable(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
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
        let place = Self { _dir: dir, root };
        place.claude_that_waits();
        place
    }

    /// A made-up claude that writes down what it was started with, then
    /// waits as itself, as Claude Code does.
    fn claude_that_waits(&self) {
        self.claude("echo started\nsleep 100\n");
    }

    /// A made-up claude that writes down what it was started with, then
    /// asks whether to trust its folder.
    fn claude_that_asks_to_trust(&self) {
        let screen = CLAUDE_TRUST.join("\\r\\n");
        self.claude(&format!(
            "stty raw -echo\nprintf '\\033[H\\033[2J{screen}'\nsleep 100\n"
        ));
    }

    fn claude(&self, then: &str) {
        executable(
            &self.root.join("fake/claude"),
            &format!(
                "#!/bin/sh\nf={}/$BENTERM_PANE_ID\nenv > $f.env\npwd > $f.cwd\n\
                 printf '%s\\0' \"$@\" > $f.part && mv $f.part $f\n{then}",
                self.root.join("args").display()
            ),
        );
    }

    fn session(&self) -> PathBuf {
        self.root.join("state/session.json")
    }

    fn store(&self) -> BotStore {
        BotStore::open(Some(&bots_path_beside(&self.session())))
    }

    fn make(&self, name: &str, role: Option<&str>, purpose: &str) -> PathBuf {
        self.make_for(name, role, purpose, Vec::new())
    }

    /// As [`make`](Self::make), for a bot that looks after the folder the
    /// panes start in, so that its card is on the shelf.
    fn make_here(&self, name: &str) -> PathBuf {
        self.make_for(name, None, "", vec![self.root.clone()])
    }

    fn make_for(
        &self,
        name: &str,
        role: Option<&str>,
        purpose: &str,
        repositories: Vec<PathBuf>,
    ) -> PathBuf {
        let bot = self
            .store()
            .create(BotValues {
                name: name.into(),
                role: role.map(str::to_owned),
                repositories,
                purpose: purpose.into(),
                character: None,
                lifted: Vec::new(),
                look_around: Default::default(),
                schedule: Default::default(),
            })
            .unwrap();
        bot.home
    }

    /// What the bot named `name` is started with, with `lifted` lifted
    /// and no repository: its home, and the made-up benterm for its hook.
    fn launch(&self, name: &str, lifted: Vec<BotConstraint>) -> BotLaunch {
        let bot = self
            .store()
            .bots()
            .unwrap()
            .into_iter()
            .find(|bot| bot.name == name)
            .unwrap();
        BotLaunch {
            lifted,
            home: bot.home.canonicalize().unwrap(),
            benterm: self.root.join("fake/benterm"),
            ..BotLaunch::default()
        }
    }

    fn role(&self, file: &str, text: &str) {
        std::fs::write(self.root.join("config/roles").join(file), text).unwrap();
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
                ipc::open_session_window(pty, start, Some(socket), Some(self.session()), feed, cx)
            })
            .unwrap();
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.update(|window, _| window.activate_window());
        vcx.run_until_parked();
        App {
            window,
            cx: vcx,
            root: self.root.clone(),
        }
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

    fn draw(&mut self) {
        self.cx.run_until_parked();
        let _ = self
            .window
            .update(&mut self.cx, |_, window, _| window.refresh());
        self.cx.run_until_parked();
    }

    fn click(&mut self, selector: &'static str) {
        self.draw();
        // The rows of the bots are not drawn with the shelf; what their
        // buttons do is run as the menu of a card and the palette run it.
        if bot_rows::press_bot_row(selector, self.window, &mut self.cx) {
            self.pass_time();
            return;
        }
        let bounds = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        self.cx.simulate_click(bounds.center(), Modifiers::none());
        self.pass_time();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.pass_time();
    }

    /// The pane of the agent of the bot named `name`, while it runs.
    fn bot_pane(&mut self, name: &str) -> Option<u64> {
        self.root(|root, _| root.bot_agent(name).map(|pane| pane.get()))
    }

    fn started_pane(&mut self, name: &str) -> u64 {
        let mut pane = None;
        self.wait_until("the bot's agent", |app| {
            pane = app.bot_pane(name);
            pane.is_some()
        });
        pane.unwrap()
    }

    fn focused_pane(&mut self) -> u64 {
        self.root(|root, cx| root.grid(cx).read(cx).focused().get())
    }

    fn tab_count(&mut self) -> usize {
        self.root(|root, cx| root.tabs().read(cx).tabs().len())
    }

    /// How many panes the tab on view has.
    fn pane_count(&mut self) -> usize {
        self.root(|root, cx| root.grid(cx).read(cx).panes().len())
    }

    fn peeked(&mut self) -> Option<u64> {
        self.root(|root, _| root.peeked().map(|pane| pane.get()))
    }

    /// Whether the terminal with the id `pane` runs behind the window.
    fn behind(&mut self, pane: u64) -> bool {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.agents(cx)
                    .into_iter()
                    .any(|row| row.pane.get() == pane && row.background)
            })
            .unwrap()
    }

    /// Whether the terminal with the id `pane` has the keyboard.
    fn has_keyboard(&mut self, pane: u64) -> bool {
        self.window
            .update(&mut self.cx, |root, window, cx| {
                let agents = root.agents(cx).into_iter().map(|row| row.pane);
                let panes = root.grid(cx).read(cx).panes();
                let Some(pane) = agents.chain(panes).find(|id| id.get() == pane) else {
                    return false;
                };
                root.terminal_with_id(pane, cx)
                    .is_some_and(|view| view.read(cx).focus_handle().is_focused(window))
            })
            .unwrap()
    }

    /// Waits until the card of the first bot is on the shelf: the pane
    /// on view has told where it is.
    fn wait_for_card(&mut self) {
        self.wait_until("the card of the bot", |app| {
            app.draw();
            app.cx.debug_bounds("shelf-bot-0").is_some()
        });
    }

    fn agent_names(&mut self) -> Vec<String> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.agents(cx).into_iter().map(|row| row.name).collect()
            })
            .unwrap()
    }

    fn written(&mut self, pane: u64, suffix: &str) -> String {
        let args = self.root.join("args").join(pane.to_string());
        self.wait_until("the agent's arguments", |_| args.exists());
        std::fs::read_to_string(self.root.join("args").join(format!("{pane}{suffix}"))).unwrap()
    }

    fn args_in(&mut self, pane: u64) -> Vec<String> {
        self.written(pane, "")
            .split('\0')
            .filter(|arg| !arg.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn env_in(&mut self, pane: u64) -> Vec<String> {
        self.written(pane, ".env")
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn notice(&mut self) -> String {
        self.root(|root, _| root.bot_launch_notice())
            .unwrap_or_default()
    }
}

fn value_of<'a>(env: &'a [String], name: &str) -> Option<&'a str> {
    let prefix = format!("{name}=");
    env.iter()
        .find_map(|line| line.strip_prefix(prefix.as_str()))
}

#[gpui::test]
fn choosing_a_bot_starts_it_in_its_home_with_the_restricted_settings(cx: &mut TestAppContext) {
    let place = Place::new();
    let home = place.make("keeper", None, "Issue を読んで直し方を考える");
    std::fs::write(home.join(BOT_MEMORY_FILE), "覚えたこと\n").unwrap();
    let mut app = place.open(cx, "benterm.sock");
    let tabs = app.tab_count();

    app.click("bot-0");
    let pane = app.started_pane("keeper");

    assert_eq!(
        app.tab_count(),
        tabs,
        "the bot's terminal is behind the window"
    );
    assert!(
        app.has_keyboard(pane),
        "the bot's terminal has the keyboard"
    );
    assert!(!app.root(|root, _| root.bot_form().is_some()));
    assert_eq!(app.written(pane, ".cwd").trim(), home.to_str().unwrap());
    let args = app.args_in(pane);
    let settings = bot_settings(&place.launch("keeper", Vec::new()));
    let expected: Vec<&str> = vec![
        "--permission-mode",
        "dontAsk",
        "--settings",
        &settings,
        "--",
    ];
    assert_eq!(&args[..args.len() - 1], expected.as_slice());
    let prompt = args.last().unwrap();
    assert!(prompt.contains("Issue を読んで直し方を考える"), "{prompt}");
    assert!(prompt.contains("覚えたこと"), "{prompt}");

    let env = app.env_in(pane);
    assert!(value_of(&env, "BENTERM_PANE_TOKEN").is_some_and(|t| !t.is_empty()));
    assert_eq!(value_of(&env, "BENTERM_CONTROL_TOKEN").unwrap_or(""), "");
    assert_eq!(app.agent_names().len(), 1);
}

#[gpui::test]
fn choosing_a_running_bot_opens_the_same_terminal(cx: &mut TestAppContext) {
    let place = Place::new();
    // On the window of before, in its tab; with the shelf, see
    // `with_the_shelf_a_bot_runs_behind_the_window_and_its_card_opens_the_peek`.
    old_look_file(&place.root.join("config/config.toml"));
    place.make("keeper", None, "");
    let mut app = place.open(cx, "benterm.sock");
    app.click("bot-0");
    let pane = app.started_pane("keeper");
    app.args_in(pane);
    let tabs = app.tab_count();

    app.keys("cmd-t");
    assert_ne!(app.focused_pane(), pane);
    app.click("bot-0");

    assert_eq!(app.bot_pane("keeper"), Some(pane));
    assert_eq!(app.focused_pane(), pane);
    assert_eq!(app.tab_count(), tabs + 1, "only the new tab was added");
    assert_eq!(app.agent_names().len(), 1);
}

#[gpui::test]
fn the_keyboard_chooses_a_bot_and_starts_it(cx: &mut TestAppContext) {
    let place = Place::new();
    // On the window of before: the cursor of the sidebar goes through the rows of the Bots part.
    old_look_file(&place.root.join("config/config.toml"));
    place.make("keeper", None, "");
    place.make("watcher", None, "");
    let mut app = place.open(cx, "benterm.sock");

    app.window
        .update(&mut app.cx, |_, window, cx| {
            window.dispatch_action(Box::new(FocusSidebar), cx)
        })
        .unwrap();
    app.pass_time();
    app.keys("down down enter");

    let pane = app.started_pane("watcher");
    assert_eq!(app.bot_pane("keeper"), None);
    assert_eq!(app.focused_pane(), pane);
}

#[gpui::test]
fn the_edit_button_of_a_bot_opens_its_form(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make("keeper", None, "見回る");
    let mut app = place.open(cx, "benterm.sock");
    app.click("bot-edit-0");
    let name = app.root(|root, cx| root.bot_form().map(|form| form.read(cx).name(cx)));
    assert_eq!(name.as_deref(), Some("keeper"));
    assert_eq!(app.bot_pane("keeper"), None, "the bot is not started");
}

#[gpui::test]
fn a_bot_takes_the_model_and_the_args_of_its_role_with_its_home(cx: &mut TestAppContext) {
    let place = Place::new();
    place.role(
        "scout.toml",
        r#"
name = "scout"
agent = "claude"
model = "haiku"
permission_mode = "bypassPermissions"
prompt = "ロールの決まり"
args = ["--add-dir", "{home}"]

[env]
FOO = "bar"
"#,
    );
    let home = place.make("keeper", Some("scout"), "見回る");
    let mut app = place.open(cx, "benterm.sock");
    app.click("bot-0");
    let pane = app.started_pane("keeper");

    let args = app.args_in(pane);
    let home = home.to_str().unwrap();
    assert_eq!(
        &args[..6],
        [
            "--model",
            "haiku",
            "--add-dir",
            home,
            "--permission-mode",
            "dontAsk"
        ]
    );
    assert!(!args.contains(&"bypassPermissions".to_owned()), "{args:?}");
    assert!(args.last().unwrap().contains("ロールの決まり"));
    assert_eq!(value_of(&app.env_in(pane), "FOO"), Some("bar"));
}

#[gpui::test]
fn a_bot_whose_role_is_not_claude_code_is_not_started(cx: &mut TestAppContext) {
    let place = Place::new();
    place.role(
        "coder.toml",
        "name = \"coder\"\nagent = \"codex\"\nprompt = \"書く\"\n",
    );
    place.make("keeper", Some("coder"), "");
    place.make("watcher", Some("missing"), "");
    let mut app = place.open(cx, "benterm.sock");

    app.click("bot-0");
    assert_eq!(app.bot_pane("keeper"), None);
    let messages = app.notice();
    assert!(messages.contains("Claude Code"), "{messages}");
    assert!(messages.contains("coder"), "{messages}");

    app.click("bot-1");
    assert_eq!(app.bot_pane("watcher"), None);
    let messages = app.notice();
    assert!(messages.contains("missing"), "{messages}");
    assert!(app.agent_names().is_empty());
}

#[gpui::test]
fn a_bot_asking_to_trust_its_folder_is_shown_waiting_as_other_agents_are(cx: &mut TestAppContext) {
    let place = Place::new();
    place.claude_that_asks_to_trust();
    place.make("keeper", None, "");
    let mut app = place.open(cx, "benterm.sock");
    app.click("bot-0");
    let pane = app.started_pane("keeper");

    app.wait_until("the bot waits to be trusted", |app| {
        app.root(|root, cx| {
            root.session_rows(cx).iter().any(|row| {
                row.pane.get() == pane && row.state == SessionState::Waiting(WaitReason::Trust)
            })
        })
    });
}

#[gpui::test]
fn a_bot_starts_a_new_conversation_after_a_restart(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make("keeper", None, "");
    let mut app = place.open(cx, "benterm.sock");
    app.click("bot-0");
    let pane = app.started_pane("keeper");
    app.args_in(pane);
    // Opened as a tab by the user, the bot's terminal is kept in the
    // session file, as it was before the shelf.
    app.keys("cmd-o");
    assert_eq!(app.focused_pane(), pane);
    app.window
        .update(&mut app.cx, |root, _, cx| {
            root.terminal(cx).update(cx, |view, cx| {
                view.report_hook(
                    &HookEvent::new("claude", "SessionStart").with_session("abc"),
                    cx,
                );
            });
        })
        .unwrap();

    let file = place.session();
    app.wait_until("the session is saved with the bot's tab", |_| {
        let Ok(text) = std::fs::read(&file) else {
            return false;
        };
        Session::from_json(&text).unwrap().workspaces[0].tabs.len() == 2
    });
    app.pass_time();
    app.window
        .update(&mut app.cx, |_, window, _| window.remove_window())
        .unwrap();
    let session = Session::from_json(&std::fs::read(&file).unwrap()).unwrap();
    for tab in &session.workspaces[0].tabs {
        if let Node::Terminal(terminal) = &tab.root {
            assert_eq!(terminal.conversation, None, "nothing is taken up again");
        }
    }

    let mut app = place.open(cx, "reopened.sock");
    assert_eq!(app.bot_pane("keeper"), None);
    assert_eq!(app.tab_count(), 2, "its tab comes back, without the bot");
    app.click("bot-0");
    let pane = app.started_pane("keeper");
    assert_eq!(app.tab_count(), 2, "the bot starts again behind the window");
    let args = app.args_in(pane);
    assert!(!args.contains(&"--resume".to_owned()), "{args:?}");
    assert_eq!(args[..2], ["--permission-mode", "dontAsk"]);
}

/// The constraints lifted in the form, by the mouse and by the keyboard,
/// are kept in the record after a restart, and the bot is started with
/// them from its next start: the one running keeps what it was started
/// with.
#[gpui::test]
fn constraints_lifted_in_the_form_are_kept_and_take_effect_at_the_next_start(
    cx: &mut TestAppContext,
) {
    let place = Place::new();
    place.make("keeper", None, "見回る");
    let mut app = place.open(cx, "benterm.sock");
    app.click("bot-0");
    let pane = app.started_pane("keeper");
    let before = bot_settings(&place.launch("keeper", Vec::new()));
    assert_eq!(app.args_in(pane)[3], before);

    app.click("bot-edit-0");
    app.draw();
    assert!(
        app.cx
            .debug_bounds("bot-constraint-github_write-warning")
            .is_some(),
        "the row of writing to GitHub says it goes out and cannot be taken back"
    );
    for selector in [
        "bot-constraint-issue_add-warning",
        "bot-constraint-worker_approval-warning",
    ] {
        assert!(app.cx.debug_bounds(selector).is_some(), "{selector}");
    }
    // Tab takes the keyboard to the constraints, which come into view.
    app.keys("tab tab tab tab tab tab");
    app.click("bot-constraint-web");
    // From Web, four rows up is reading with git.
    app.keys("up up up up space");
    app.keys("cmd-enter");
    assert!(!app.root(|root, _| root.bot_form().is_some()));
    let lifted = vec![BotConstraint::GitRead, BotConstraint::Web];
    assert_eq!(place.store().bots().unwrap()[0].lifted, lifted);
    // The bot that runs is not started again.
    assert_eq!(app.bot_pane("keeper"), Some(pane));
    assert_eq!(app.args_in(pane)[3], before);

    app.pass_time();
    app.window
        .update(&mut app.cx, |_, window, _| window.remove_window())
        .unwrap();
    let mut app = place.open(cx, "reopened.sock");
    app.click("bot-edit-0");
    let shown = app.root(|root, cx| root.bot_form().map(|form| form.read(cx).lifted()));
    assert_eq!(shown, Some(lifted.clone()));
    app.keys("escape");
    app.click("bot-0");
    let pane = app.started_pane("keeper");
    let launch = place.launch("keeper", lifted);
    assert_eq!(app.args_in(pane)[3], bot_settings(&launch));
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

/// The hook of a bot runs the `bot-gate` of the benterm on the PATH,
/// which the app tries once before it starts the bot: without one, or
/// with one that lets a write outside the home through, the bot is not
/// started and the bar says why.
#[gpui::test]
fn a_bot_whose_gate_does_not_deny_outside_its_home_is_not_started(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make("keeper", None, "");
    let benterm = place.root.join("fake/benterm");
    std::fs::remove_file(&benterm).unwrap();
    let mut app = place.open(cx, "benterm.sock");
    app.click("bot-0");
    assert_eq!(app.bot_pane("keeper"), None);
    let notice = app.notice();
    assert!(
        notice.contains("benterm") && notice.contains("PATH"),
        "{notice}"
    );

    executable(&benterm, "#!/bin/sh\ncat > /dev/null\n");
    app.click("bot-0");
    assert_eq!(app.bot_pane("keeper"), None);
    let notice = app.notice();
    assert!(notice.contains("bot-gate"), "{notice}");

    fake_bot_gate(&benterm);
    app.click("bot-0");
    let pane = app.started_pane("keeper");
    let settings: serde_json::Value = serde_json::from_str(&app.args_in(pane)[3]).unwrap();
    let hook = &settings["hooks"]["PreToolUse"][0]["hooks"][0];
    let home = place.store().bots().unwrap()[0]
        .home
        .canonicalize()
        .unwrap();
    assert_eq!(
        hook["command"],
        format!("'{}' 'bot-gate' '{}'", benterm.display(), home.display())
    );
}

#[gpui::test]
fn the_palette_offers_no_move_to_a_tab_for_the_terminal_of_a_bot(cx: &mut TestAppContext) {
    let place = Place::new();
    // On the window of before, where the bot's terminal is in a tab.
    old_look_file(&place.root.join("config/config.toml"));
    place.make("keeper", None, "");
    let mut app = place.open(cx, "benterm.sock");
    app.click("bot-0");
    let pane = app.started_pane("keeper");
    app.args_in(pane);
    assert_eq!(app.focused_pane(), pane);
    // There is another tab the pane could go to.
    assert!(app.tab_count() > 1);

    app.keys("cmd-k");
    let names: Vec<String> = app.root(|root, cx| {
        let palette = root.command_palette().expect("the palette is open");
        palette
            .read(cx)
            .shown(cx)
            .into_iter()
            .map(|c| c.name)
            .collect()
    });

    assert!(
        !names.iter().any(|name| name.starts_with("Pane: Move To")),
        "{names:?}"
    );
}

/// With the shelf, the terminal of a bot runs behind the window: starting
/// it from its card adds no tab and no pane, and the card opens the
/// terminal in the peek, where what is typed goes to the bot. Closed, the
/// peek gives the keyboard back to the pane it was taken from.
#[gpui::test]
fn with_the_shelf_a_bot_runs_behind_the_window_and_its_card_opens_the_peek(
    cx: &mut TestAppContext,
) {
    let place = Place::new();
    let got = place.root.join("got");
    place.claude(&format!(
        "echo started\nread line\necho \"$line\" > {}\nsleep 100\n",
        got.display()
    ));
    place.make_here("keeper");
    let mut app = place.open(cx, "benterm.sock");
    app.wait_for_card();
    let (tabs, panes, front) = (app.tab_count(), app.pane_count(), app.focused_pane());

    app.click("shelf-bot-0");
    let pane = app.started_pane("keeper");
    app.args_in(pane);

    assert_eq!(app.tab_count(), tabs, "no tab is added for the bot");
    assert_eq!(app.pane_count(), panes, "no pane is added for the bot");
    assert!(app.behind(pane), "the bot's terminal is behind the window");
    assert_eq!(
        app.peeked(),
        Some(pane),
        "the peek shows the bot's terminal"
    );
    assert!(app.has_keyboard(pane));
    app.draw();
    assert!(
        app.cx.debug_bounds("shelf-bot-0").is_some(),
        "the card stays"
    );

    app.cx.simulate_input("hello");
    app.keys("enter");
    app.wait_until("the bot is given the line", |_| {
        std::fs::read_to_string(&got).is_ok_and(|text| text.trim() == "hello")
    });

    app.keys("cmd-.");
    assert_eq!(app.peeked(), None);
    assert_eq!(app.focused_pane(), front);
    assert!(app.has_keyboard(front), "the keyboard is back in its pane");

    app.click("shelf-bot-0");
    assert_eq!(app.bot_pane("keeper"), Some(pane), "the same bot");
    assert_eq!(app.peeked(), Some(pane));
    assert_eq!(app.tab_count(), tabs);
    assert!(app.behind(pane));
    assert_eq!(app.agent_names().len(), 1);
}

/// A second press on the card of the bot in the peek closes the peek and
/// gives the keyboard back to the pane it was taken from. The card is
/// marked as the one open while the peek shows the bot.
#[gpui::test]
fn a_second_press_on_the_card_of_the_bot_in_the_peek_closes_it(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make_here("keeper");
    let mut app = place.open(cx, "benterm.sock");
    app.wait_for_card();
    let front = app.focused_pane();
    app.draw();
    assert!(app.cx.debug_bounds("shelf-bot-0-peeked").is_none());

    app.click("shelf-bot-0");
    let pane = app.started_pane("keeper");
    assert_eq!(app.peeked(), Some(pane));
    app.draw();
    assert!(app.cx.debug_bounds("shelf-bot-0-peeked").is_some());

    app.click("shelf-bot-0");
    assert_eq!(app.peeked(), None);
    assert_eq!(app.focused_pane(), front);
    assert!(app.has_keyboard(front), "the keyboard is back in its pane");
    assert_eq!(app.bot_pane("keeper"), Some(pane), "the bot still runs");
    app.draw();
    assert!(app.cx.debug_bounds("shelf-bot-0-peeked").is_none());
}

/// With the shelf, `Bot: name` of the palette opens the peek as the card
/// does, also for a bot whose card is not on the shelf.
#[gpui::test]
fn with_the_shelf_the_palette_opens_a_bot_without_a_card_in_the_peek(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make("keeper", None, "");
    let mut app = place.open(cx, "benterm.sock");
    let tabs = app.tab_count();

    app.click("bot-0");
    let pane = app.started_pane("keeper");

    assert_eq!(app.tab_count(), tabs);
    assert!(app.behind(pane));
    assert_eq!(app.peeked(), Some(pane));
}

/// A bot's terminal the user opened as a tab from the peek stays in its
/// tab: its card goes to the tab, and does not put it behind again.
#[gpui::test]
fn the_terminal_of_a_bot_opened_as_a_tab_stays_in_its_tab(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make_here("keeper");
    let mut app = place.open(cx, "benterm.sock");
    app.wait_for_card();
    let tabs = app.tab_count();
    app.click("shelf-bot-0");
    let pane = app.started_pane("keeper");
    app.args_in(pane);

    app.keys("cmd-o");
    assert_eq!(app.tab_count(), tabs + 1);
    assert_eq!(app.focused_pane(), pane);
    assert!(!app.behind(pane));

    app.keys("cmd-t");
    assert_ne!(app.focused_pane(), pane);
    app.click("shelf-bot-0");

    assert_eq!(app.peeked(), None);
    assert_eq!(app.focused_pane(), pane, "the card goes to the tab");
    assert!(!app.behind(pane));
    assert_eq!(app.tab_count(), tabs + 2, "only the new tab was added");
}

/// A bot behind the window is not kept in the session file, as it was
/// not before, so after a restart there is no tab or pane for it, and the
/// bot is not running until it is chosen again, behind the window.
#[gpui::test]
fn with_the_shelf_a_bot_behind_the_window_leaves_no_tab_after_a_restart(cx: &mut TestAppContext) {
    let place = Place::new();
    let home = place.make_here("keeper");
    let mut app = place.open(cx, "benterm.sock");
    app.wait_for_card();
    app.click("shelf-bot-0");
    let pane = app.started_pane("keeper");
    app.args_in(pane);
    app.keys("cmd-.");

    let file = place.session();
    app.wait_until("the session is saved", |_| file.exists());
    app.pass_time();
    app.window
        .update(&mut app.cx, |_, window, _| window.remove_window())
        .unwrap();
    let session = Session::from_json(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(session.workspaces.len(), 1);
    assert_eq!(session.workspaces[0].tabs.len(), 1);
    let home = home.canonicalize().unwrap();
    for tab in &session.workspaces[0].tabs {
        if let Node::Terminal(terminal) = &tab.root {
            assert_ne!(terminal.cwd.as_deref(), home.to_str());
        }
    }

    let mut app = place.open(cx, "reopened.sock");
    assert_eq!(app.bot_pane("keeper"), None);
    assert_eq!(app.tab_count(), 1);
    app.wait_for_card();
    app.click("shelf-bot-0");
    let pane = app.started_pane("keeper");
    assert_eq!(app.tab_count(), 1);
    assert!(app.behind(pane));
    assert_eq!(app.peeked(), Some(pane));
}

/// On the window of before, a bot's terminal still opens in a tab.
#[gpui::test]
fn without_the_shelf_a_bot_opens_in_a_tab(cx: &mut TestAppContext) {
    let place = Place::new();
    old_look_file(&place.root.join("config/config.toml"));
    place.make("keeper", None, "");
    let mut app = place.open(cx, "benterm.sock");
    let tabs = app.tab_count();

    app.click("bot-0");
    let pane = app.started_pane("keeper");

    assert_eq!(app.tab_count(), tabs + 1);
    assert_eq!(app.focused_pane(), pane);
    assert!(!app.behind(pane));
    assert_eq!(app.peeked(), None);
}
