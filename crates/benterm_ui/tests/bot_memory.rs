//! The history of a bot's memory in the window: when a turn of the bot
//! ends, a changed `MEMORY.md` is kept outside its home; the button
//! History of its row lists the versions with the diff of each, and
//! Restore puts the chosen one back, which is kept too.
//!
//! The window is a real one, and `claude` is a made-up one that waits.
//! The bot's turns are its hooks, reported to its terminal; the bot's
//! writes to its memory are made by the test.

#[path = "common/bot_rows.rs"]
mod bot_rows;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use benterm_agent::HookEvent;
use benterm_task::{
    BotStore, BotValues, MemoryHistory, MemoryVersion, bot_memory_history_path_beside,
    bots_path_beside,
};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, StartedTerminal, bind_keys, ipc};
use gpui::{Modifiers, TestAppContext, VisualTestContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(10);

struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

struct App {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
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
        executable(
            &root.join("fake/claude"),
            "#!/bin/sh\necho started\nsleep 100\n",
        );
        Self { _dir: dir, root }
    }

    fn session(&self) -> PathBuf {
        self.root.join("state/session.json")
    }

    /// The memory file of a new bot named `name`.
    fn make(&self, name: &str) -> PathBuf {
        BotStore::open(Some(&bots_path_beside(&self.session())))
            .create(BotValues {
                name: name.into(),
                ..BotValues::default()
            })
            .unwrap()
            .memory_path()
    }

    /// The versions the file holds for the bot named `name`.
    fn versions(&self, name: &str) -> Vec<MemoryVersion> {
        MemoryHistory::open(Some(&bot_memory_history_path_beside(&self.session())))
            .versions(name)
            .unwrap()
    }

    fn open(&self, cx: &mut TestAppContext) -> App {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let mut pty = PtyConfig::command("/bin/sh", ["-i"]);
        pty.cwd = Some(self.root.clone());
        pty.env = vec![(
            "PATH".into(),
            format!("{}:/usr/bin:/bin", self.root.join("fake").display()).into(),
        )];
        let socket = self.root.join("benterm.sock");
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
        App { window, cx: vcx }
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

    fn click(&mut self, selector: &str) {
        self.draw();
        // The rows of the bots are not drawn with the shelf; what their
        // buttons do is run as the menu of a card and the palette run it.
        if bot_rows::press_bot_row(selector, self.window, &mut self.cx) {
            self.pass_time();
            return;
        }
        let bounds = self
            .cx
            .debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        self.cx.simulate_click(bounds.center(), Modifiers::none());
        self.pass_time();
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.draw();
        self.cx.debug_bounds(selector).is_some()
    }

    /// Starts the bot of the first row and waits for its agent.
    fn start_bot(&mut self, name: &str) {
        self.click("bot-0");
        self.wait_until("the bot's agent", |app| {
            app.root(|root, _| root.bot_agent(name).is_some())
        });
    }

    /// Reports the hook `name` of Claude Code to the bot's terminal, which
    /// runs behind the window.
    fn hook(&mut self, name: &str) {
        let event = HookEvent::new("claude", name).with_session("abc");
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.bots()
                    .iter()
                    .find_map(|bot| root.bot_agent(&bot.name))
                    .and_then(|bot| root.terminal_with_id(bot, cx))
                    .unwrap()
                    .update(cx, |view, cx| view.report_hook(&event, cx));
            })
            .unwrap();
        self.pass_time();
    }
}

#[gpui::test]
fn a_turn_that_changed_the_memory_leaves_the_version_before(cx: &mut TestAppContext) {
    let place = Place::new();
    let memory = place.make("keeper");
    std::fs::write(&memory, "before\n").unwrap();
    let mut app = place.open(cx);
    app.start_bot("keeper");
    let contents = |place: &Place| -> Vec<String> {
        place
            .versions("keeper")
            .into_iter()
            .map(|version| version.content)
            .collect()
    };
    assert_eq!(contents(&place), ["before\n"], "kept when the bot starts");

    app.hook("UserPromptSubmit");
    std::fs::write(&memory, "after\n").unwrap();
    // In the middle of the turn nothing is kept yet.
    app.pass_time();
    assert_eq!(contents(&place), ["before\n"]);
    app.hook("Stop");
    app.wait_until("the changed memory is kept", |_| {
        contents(&place).len() == 2
    });
    assert_eq!(contents(&place), ["before\n", "after\n"]);

    // A turn that changed nothing keeps nothing.
    app.hook("UserPromptSubmit");
    app.hook("Stop");
    app.pass_time();
    assert_eq!(contents(&place).len(), 2);
}

#[gpui::test]
fn the_history_shows_the_changes_and_puts_a_version_back(cx: &mut TestAppContext) {
    let place = Place::new();
    let memory = place.make("keeper");
    std::fs::write(&memory, "good\n").unwrap();
    let mut app = place.open(cx);
    app.start_bot("keeper");
    app.hook("UserPromptSubmit");
    std::fs::write(&memory, "good\nbad\n").unwrap();
    app.hook("Stop");
    app.wait_until("the change is kept", |_| {
        place.versions("keeper").len() == 2
    });

    app.click("bot-history-0");
    assert!(app.root(|root, _| root.memory_history_is_open()));
    // The newest first, with the lines it added.
    assert!(app.drawn("memory-version-0"));
    assert!(app.drawn("memory-version-1"));
    assert!(app.drawn("memory-diff-added-0"));
    assert!(!app.drawn("memory-diff-removed-0"));

    let good = place.versions("keeper")[0].clone();
    app.click("memory-version-1");
    app.click("memory-restore");
    assert_eq!(std::fs::read_to_string(&memory).unwrap(), "good\n");
    let versions = place.versions("keeper");
    assert_eq!(versions.len(), 3);
    assert_eq!(versions[2].content, "good\n");
    assert_eq!(versions[2].restored_from, Some(good.id));
    // The list shows the restore at its top, with the line it took away.
    assert!(app.drawn("memory-restored-0"));
    app.click("memory-version-0");
    assert!(app.drawn("memory-diff-removed-0"));

    app.cx.simulate_keystrokes("escape");
    app.pass_time();
    assert!(!app.root(|root, _| root.memory_history_is_open()));
}

#[gpui::test]
fn the_history_of_a_bot_without_changes_says_when_they_come(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make("keeper");
    let mut app = place.open(cx);
    app.click("bot-history-0");
    assert!(app.drawn("memory-history-empty"));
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
