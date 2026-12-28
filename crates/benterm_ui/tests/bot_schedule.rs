//! A bot on a schedule in the window: when the time its form gives has
//! come, within an hour, the app starts it in the background with the
//! request of its form and the settings of a look around, which keep it
//! to reading. The older times are written down as missed. Nothing
//! starts while all the work is stopped or while the bot looks around;
//! turning the schedule off or deleting the bot ends the run, and
//! failures in a row turn it off and leave a line in Needs You.
//!
//! The window is a real one, and `claude` is a made-up one that writes
//! down its arguments.

#[path = "common/bot_rows.rs"]
mod bot_rows;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use benterm_task::{
    Bot, BotLaunch, BotStore, BotValues, LookAround, MemoryOnDelete, SCHEDULE_RUNS_PER_DAY,
    Schedule, ScheduleOutcome, ScheduleRepeat, bots_path_beside,
};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BOT_WORK_INTERVAL, BentermWindow, NeedsYou, StartedTerminal, bind_keys, ipc};
use gpui::{Modifiers, TestAppContext, VisualTestContext, WindowHandle};
use serde_json::Value;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

const REQUEST: &str = "未完了の issue を読んで、次に手を付けるものを1つ選んで";

/// Every hour on the hour, so that the last time is always within the
/// hour and the one before it is missed.
fn hourly() -> Schedule {
    Schedule {
        on: true,
        repeat: ScheduleRepeat::Hourly,
        minute: 0,
        request: REQUEST.into(),
        ..Schedule::default()
    }
}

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

    fn make(&self, name: &str, schedule: Schedule, look_around: LookAround) {
        self.store()
            .create(BotValues {
                name: name.into(),
                repositories: vec![self.root.join("repo")],
                purpose: "決まった時刻に読む".into(),
                schedule,
                look_around,
                ..BotValues::default()
            })
            .unwrap();
    }

    /// Changes the record of the first bot as if its schedule was turned
    /// on two hours ago, with `more` written into it besides.
    fn edit(&self, more: impl FnOnce(&mut Value)) {
        let path = bots_path_beside(&self.session());
        let mut file: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        file["bots"][0]["schedule_since_ms"] = (now_ms() - 2 * 3_600_000).into();
        more(&mut file["bots"][0]);
        std::fs::write(&path, serde_json::to_string(&file).unwrap()).unwrap();
    }

    fn bot(&self) -> Bot {
        self.store().bots().unwrap().remove(0)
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

    fn scheduled(&mut self, name: &str) -> Option<u64> {
        self.root(|root, _| root.bot_on_schedule(name).map(|pane| pane.get()))
    }

    fn scheduled_pane(&mut self, name: &str) -> u64 {
        let mut pane = None;
        self.wait_until("the run on the schedule", |app| {
            pane = app.scheduled(name);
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
fn a_bot_on_a_schedule_runs_its_request_in_the_background_to_read_only(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make("keeper", hourly(), LookAround::default());
    place.edit(|_| {});
    let mut app = place.open(cx);
    let pane = app.scheduled_pane("keeper");

    let args = app.args_in(pane);
    assert!(args.contains(&"-p".to_owned()), "{args:?}");
    let at = args.iter().position(|arg| arg == "--settings").unwrap();
    assert_eq!(
        args[at + 1],
        benterm_task::look_around_settings(&place.launch("keeper"))
    );
    let prompt = args.last().unwrap();
    assert!(prompt.contains(REQUEST), "{prompt}");
    assert!(prompt.contains("benterm bot ask"), "{prompt}");
    assert_eq!(app.root(|root, _| root.bot_agent("keeper")), None);
    assert_eq!(app.looking("keeper"), None, "it is no look around");

    // The hour before was missed, and this one runs once.
    let outcomes: Vec<ScheduleOutcome> = place
        .bot()
        .schedule_history
        .iter()
        .map(|run| run.outcome)
        .collect();
    assert_eq!(
        outcomes,
        [ScheduleOutcome::Missed, ScheduleOutcome::Running],
        "{:?}",
        place.bot().schedule_history
    );
    app.tick();
    app.tick();
    assert_eq!(app.scheduled("keeper"), Some(pane));
    assert_eq!(place.bot().schedule_history.len(), 2);
}

#[gpui::test]
fn a_bot_whose_schedule_is_off_is_not_started(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make(
        "keeper",
        Schedule {
            on: false,
            ..hourly()
        },
        LookAround::default(),
    );
    place.edit(|_| {});
    let mut app = place.open(cx);
    for _ in 0..5 {
        app.tick();
    }
    assert_eq!(app.scheduled("keeper"), None);
    assert!(place.bot().schedule_history.is_empty());
}

#[gpui::test]
fn nothing_runs_on_a_schedule_while_all_the_work_is_stopped(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make(
        "keeper",
        Schedule {
            on: false,
            ..hourly()
        },
        LookAround::default(),
    );
    let mut app = place.open(cx);
    app.window
        .update(&mut app.cx, |root, window, cx| {
            root.stop_bot_work(window, cx)
        })
        .unwrap();
    place.edit(|bot| bot["schedule"]["on"] = true.into());
    for _ in 0..5 {
        app.tick();
    }
    assert_eq!(app.scheduled("keeper"), None);

    app.window
        .update(&mut app.cx, |root, window, cx| {
            root.resume_bot_work(window, cx)
        })
        .unwrap();
    app.scheduled_pane("keeper");
}

#[gpui::test]
fn the_schedule_waits_while_the_bot_looks_around(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make("keeper", hourly(), all_day());
    place.edit(|_| {});
    let mut app = place.open(cx);
    app.wait_until("the look around", |app| app.looking("keeper").is_some());
    for _ in 0..5 {
        app.tick();
    }
    assert_eq!(app.scheduled("keeper"), None);
}

#[gpui::test]
fn turning_the_schedule_off_ends_the_run(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make("keeper", hourly(), LookAround::default());
    place.edit(|_| {});
    let mut app = place.open(cx);
    app.scheduled_pane("keeper");
    let bot = place.bot();
    place
        .store()
        .change(
            "keeper",
            BotValues {
                name: bot.name.clone(),
                repositories: bot.repositories.clone(),
                purpose: bot.purpose.clone(),
                schedule: Schedule {
                    on: false,
                    ..hourly()
                },
                ..BotValues::default()
            },
        )
        .unwrap();
    app.wait_until("the run to end", |app| app.scheduled("keeper").is_none());
    assert_eq!(
        place.bot().schedule_history.last().unwrap().outcome,
        ScheduleOutcome::Stopped
    );
}

#[gpui::test]
fn deleting_the_bot_ends_the_run(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make("keeper", hourly(), LookAround::default());
    place.edit(|_| {});
    let mut app = place.open(cx);
    app.scheduled_pane("keeper");
    place
        .store()
        .delete("keeper", MemoryOnDelete::Keep)
        .unwrap();
    app.wait_until("the run to end", |app| app.scheduled("keeper").is_none());
}

#[gpui::test]
fn failures_in_a_row_turn_the_schedule_off_and_say_so_in_needs_you(cx: &mut TestAppContext) {
    let place = Place::new();
    place.claude("exit 1\n");
    place.make("keeper", hourly(), LookAround::default());
    place.edit(|bot| bot["schedule_failures"] = 2.into());
    let mut app = place.open(cx);
    app.wait_until("the schedule to turn off", |_| !place.bot().schedule.on);
    assert_eq!(
        place.bot().schedule_history.last().unwrap().outcome,
        ScheduleOutcome::Failed
    );
    let rows = app.root(|root, cx| root.needs_you(cx));
    assert!(
        rows.iter().any(|row| matches!(
            row,
            NeedsYou::Question(ask)
                if ask.bot == "keeper" && ask.questions[0].text.contains("スケジュール")
        )),
        "{rows:?}"
    );
}

#[gpui::test]
fn a_bot_with_twenty_four_runs_in_a_day_is_held(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make("keeper", hourly(), LookAround::default());
    let now = now_ms();
    place.edit(|bot| {
        let runs: Vec<Value> = (0..SCHEDULE_RUNS_PER_DAY as u64)
            .map(|at| {
                let at_ms = now - 23 * 3_600_000 + at * 60_000;
                serde_json::json!({"slot_ms": at_ms, "at_ms": at_ms, "outcome": "done"})
            })
            .collect();
        bot["schedule_history"] = runs.into();
        // The hour before has been taken care of.
        bot["schedule_done_ms"] = (now - 3_600_000 - 3_600_000 / 2).into();
    });
    let mut app = place.open(cx);
    app.wait_until("the limit", |_| {
        place.bot().schedule_history.last().unwrap().outcome == ScheduleOutcome::Limit
    });
    assert_eq!(app.scheduled("keeper"), None);
}

/// The form turns the schedule on, chooses when, takes the request, and
/// shows the last runs.
#[gpui::test]
fn the_form_gives_the_schedule_and_its_request(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make("keeper", Schedule::default(), LookAround::default());
    place.edit(|bot| {
        bot["schedule_history"] = serde_json::json!([
            {"slot_ms": 1_798_156_800_000_u64, "at_ms": 1_798_156_800_000_u64, "outcome": "missed", "missed": 2}
        ]);
    });
    let mut app = place.open(cx);
    app.click("bot-edit-0");
    app.draw();
    let shown = app.root(|root, cx| root.bot_form().map(|form| form.read(cx).schedule(cx)));
    assert_eq!(shown, Some(Schedule::default()));
    app.draw();
    assert!(app.cx.debug_bounds("bot-schedule-history").is_some());

    // Tab takes the keyboard to the schedule, past looking around.
    app.keys("tab tab tab tab tab tab tab tab");
    app.click("bot-schedule-on");
    // Without a request it is not saved.
    app.keys("cmd-enter");
    assert!(app.root(|root, cx| {
        root.bot_form()
            .and_then(|form| form.read(cx).error())
            .is_some()
    }));
    app.click("bot-schedule-repeat-weekly");
    app.click("bot-schedule-weekday-2");
    app.click("bot-schedule-hour-7");
    // The arrows: down to the minutes, then the next choice of them.
    app.keys("down right");
    app.click("bot-field-schedule-request");
    app.keys("a b c");
    app.keys("cmd-enter");
    assert!(!app.root(|root, _| root.bot_form().is_some()));
    let saved = place.bot().schedule;
    assert_eq!(
        saved,
        Schedule {
            on: true,
            repeat: ScheduleRepeat::Weekly,
            weekday: 2,
            hour: 7,
            minute: 15,
            request: "abc".into(),
        }
    );
}

#[gpui::test]
fn a_stopped_bot_does_not_run_on_its_schedule(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make("keeper", hourly(), LookAround::default());
    place.edit(|bot| bot["stopped"] = true.into());
    let mut app = place.open(cx);
    for _ in 0..5 {
        app.tick();
    }
    assert_eq!(app.scheduled("keeper"), None);
    assert!(place.bot().schedule_history.is_empty());
}

#[gpui::test]
fn stopping_a_bot_ends_its_run_on_the_schedule(cx: &mut TestAppContext) {
    let place = Place::new();
    place.make("keeper", hourly(), LookAround::default());
    place.edit(|_| {});
    let mut app = place.open(cx);
    app.scheduled_pane("keeper");
    app.window
        .update(&mut app.cx, |root, window, cx| {
            root.stop_bot("keeper", window, cx)
        })
        .unwrap();
    app.wait_until("the run to end", |app| app.scheduled("keeper").is_none());
    assert_eq!(
        place.bot().schedule_history.last().unwrap().outcome,
        ScheduleOutcome::Stopped
    );
}
