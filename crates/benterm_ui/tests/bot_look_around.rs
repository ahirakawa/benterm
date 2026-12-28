//! Looking around in the window: a bot whose form turned it on, that is
//! not running and has nothing waiting for it, is started by the app on
//! its own, in the background, with the settings that keep it to
//! reading. Nothing starts while all the work is stopped. A look around
//! that fails is counted, and the form turns it on and off and gives its
//! interval and its hours.
//!
//! The window is a real one, and `claude` is a made-up one that writes
//! down its arguments.

#[path = "common/bot_rows.rs"]
mod bot_rows;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use benterm_task::{BotLaunch, BotStore, BotValues, LookAround, bots_path_beside};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BOT_WORK_INTERVAL, BentermWindow, StartedTerminal, bind_keys, ipc};
use gpui::{Modifiers, TestAppContext, VisualTestContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(10);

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

/// Looking around at every hour of the day, so that the test does not
/// hang on the clock of the machine.
fn all_day() -> LookAround {
    LookAround {
        on: true,
        every_hours: 4,
        from_hour: 0,
        to_hour: 24,
    }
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
        std::fs::create_dir_all(root.join("repo")).unwrap();
        std::fs::create_dir_all(root.join("args")).unwrap();
        executable(
            &root.join("fake/benterm"),
            r#"#!/bin/sh
[ "$1" = bot-gate ] && [ -n "$2" ] || exit 1
grep -q "\"file_path\":\"$2/MEMORY.md\"" || echo '{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"x"}}'
"#,
        );
        let place = Self { _dir: dir, root };
        place.claude("sleep 100\n");
        place
    }

    /// A made-up claude that writes down its arguments, then does `then`.
    fn claude(&self, then: &str) {
        executable(
            &self.root.join("fake/claude"),
            &format!(
                "#!/bin/sh\nf={}/$BENTERM_PANE_ID\n\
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

    fn make(&self, name: &str, look_around: LookAround) {
        self.store()
            .create(BotValues {
                name: name.into(),
                repositories: vec![self.root.join("repo")],
                purpose: "見回る".into(),
                look_around,
                ..BotValues::default()
            })
            .unwrap();
    }

    fn launch(&self, name: &str) -> BotLaunch {
        let bot = self
            .store()
            .bots()
            .unwrap()
            .into_iter()
            .find(|bot| bot.name == name)
            .unwrap();
        BotLaunch {
            repositories: bot.repositories.clone(),
            home: bot.home.canonicalize().unwrap(),
            benterm: self.root.join("fake/benterm"),
            ..BotLaunch::default()
        }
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
        let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
        let feed = ConfigFeed::watch(&self.root.join("config/config.toml"));
        let window = cx
            .update(|cx| {
                ipc::open_session_window(
                    pty,
                    start,
                    Some(self.root.join("benterm.sock")),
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
        }
    }
}

impl App {
    /// Lets the app look at the bots once more.
    fn tick(&mut self) {
        self.cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
        self.cx.executor().advance_clock(BOT_WORK_INTERVAL);
        self.cx.run_until_parked();
    }

    fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.tick();
        }
    }

    fn root<T>(&mut self, read: impl FnOnce(&BentermWindow, &gpui::App) -> T) -> T {
        self.window.read_with(&self.cx, read).unwrap()
    }

    fn looking(&mut self, name: &str) -> Option<u64> {
        self.root(|root, _| root.bot_looking_around(name).map(|pane| pane.get()))
    }

    fn looking_pane(&mut self, name: &str) -> u64 {
        let mut pane = None;
        self.wait_until("the look around", |app| {
            pane = app.looking(name);
            pane.is_some()
        });
        pane.unwrap()
    }

    fn args_in(&mut self, pane: u64) -> Vec<String> {
        let args = self.root.join("args").join(pane.to_string());
        self.wait_until("the agent's arguments", |_| args.exists());
        std::fs::read_to_string(args)
            .unwrap()
            .split('\0')
            .filter(|arg| !arg.is_empty())
            .map(str::to_owned)
            .collect()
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
            self.cx.run_until_parked();
            return;
        }
        let bounds = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        self.cx.simulate_click(bounds.center(), Modifiers::none());
        self.cx.run_until_parked();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn a_bot_that_looks_around_is_started_in_the_background_to_read_only(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make("keeper", all_day());
    let mut app = place.open(cx);
    let pane = app.looking_pane("keeper");

    let args = app.args_in(pane);
    assert!(args.contains(&"-p".to_owned()), "{args:?}");
    let at = args.iter().position(|arg| arg == "--settings").unwrap();
    assert_eq!(
        args[at + 1],
        benterm_task::look_around_settings(&place.launch("keeper"))
    );
    let prompt = args.last().unwrap();
    assert!(prompt.contains("benterm bot ask"), "{prompt}");
    assert_eq!(
        app.root(|root, _| root.bot_agent("keeper")),
        None,
        "the bot itself is not running"
    );
    let bot = &place.store().bots().unwrap()[0];
    assert!(bot.look_around_started_ms.is_some());

    // Started, it is not started again until its interval has gone by.
    app.tick();
    app.tick();
    assert_eq!(app.looking("keeper"), Some(pane));
}

#[gpui::test]
fn a_bot_whose_look_around_is_off_is_not_started(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make(
        "keeper",
        LookAround {
            on: false,
            ..all_day()
        },
    );
    let mut app = place.open(cx);
    for _ in 0..5 {
        app.tick();
    }
    assert_eq!(app.looking("keeper"), None);
    assert_eq!(
        place.store().bots().unwrap()[0].look_around_started_ms,
        None
    );
}

#[gpui::test]
fn nothing_looks_around_while_all_the_work_is_stopped(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make(
        "keeper",
        LookAround {
            on: false,
            ..all_day()
        },
    );
    let mut app = place.open(cx);
    app.window
        .update(&mut app.cx, |root, window, cx| {
            root.stop_bot_work(window, cx)
        })
        .unwrap();
    // Turned on while the work is stopped.
    let bot = place.store().bots().unwrap().remove(0);
    place
        .store()
        .change(
            "keeper",
            BotValues {
                name: bot.name.clone(),
                repositories: bot.repositories.clone(),
                purpose: bot.purpose.clone(),
                look_around: all_day(),
                ..BotValues::default()
            },
        )
        .unwrap();
    for _ in 0..5 {
        app.tick();
    }
    assert_eq!(app.looking("keeper"), None);

    app.window
        .update(&mut app.cx, |root, window, cx| {
            root.resume_bot_work(window, cx)
        })
        .unwrap();
    app.looking_pane("keeper");
}

#[gpui::test]
fn a_look_around_that_fails_is_counted(cx: &mut TestAppContext) {
    let place = Place::new();
    place.claude("exit 1\n");
    place.make("keeper", all_day());
    let mut app = place.open(cx);
    app.wait_until("the failure", |_| {
        place.store().bots().unwrap()[0].look_around_failures == 1
    });
    assert!(place.store().bots().unwrap()[0].look_around.on);
    for _ in 0..5 {
        app.tick();
    }
    assert_eq!(
        place.store().bots().unwrap()[0].look_around_failures,
        1,
        "not started again before its interval"
    );
}

/// The form turns looking around on, and chooses its interval and its
/// hours, by the mouse and by the keyboard.
#[gpui::test]
fn the_form_turns_looking_around_on_and_gives_its_interval_and_hours(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make("keeper", LookAround::default());
    let mut app = place.open(cx);
    app.click("bot-edit-0");
    app.draw();
    let shown = app.root(|root, cx| root.bot_form().map(|form| form.read(cx).look_around()));
    assert_eq!(shown, Some(LookAround::default()));

    // Tab takes the keyboard to looking around, which comes into view.
    app.keys("tab tab tab tab tab tab tab");
    app.click("bot-look-around-on");
    app.click("bot-look-around-every-8");
    // The arrows: down to the hours, then the next choice of them.
    app.keys("down right");
    let shown = app
        .root(|root, cx| root.bot_form().map(|form| form.read(cx).look_around()))
        .unwrap();
    assert!(shown.on);
    assert_eq!(shown.every_hours, 8);
    assert_ne!((shown.from_hour, shown.to_hour), (8, 20));
    // Up twice to the switch, which Space turns off and on again.
    app.keys("up up space space");
    app.keys("cmd-enter");
    assert!(!app.root(|root, _| root.bot_form().is_some()));
    assert_eq!(place.store().bots().unwrap()[0].look_around, shown);
}

#[gpui::test]
fn a_stopped_bot_does_not_look_around_and_stopping_ends_its_look_around(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make("keeper", all_day());
    let mut app = place.open(cx);
    app.looking_pane("keeper");

    app.window
        .update(&mut app.cx, |root, window, cx| {
            root.stop_bot("keeper", window, cx)
        })
        .unwrap();
    app.wait_until("the look around ends", |app| {
        app.looking("keeper").is_none()
    });
    let started = place.store().bots().unwrap()[0].look_around_started_ms;
    for _ in 0..5 {
        app.tick();
    }
    assert_eq!(app.looking("keeper"), None);
    assert_eq!(
        place.store().bots().unwrap()[0].look_around_started_ms,
        started
    );
}
