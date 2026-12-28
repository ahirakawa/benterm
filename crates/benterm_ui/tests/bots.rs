//! The bots in the window: the Bots part of the sidebar, the form that
//! makes and changes a bot, and the question before one is deleted.
//! What the window does is kept in the records beside the session file,
//! so the bots are still there after a restart.
//!
//! The window is a real one, with a session file in a temporary
//! directory.

#[path = "common/bot_rows.rs"]
mod bot_rows;

#[path = "common/old_look.rs"]
mod old_look;
use old_look::old_look_file;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use benterm_task::{
    BOT_MEMORY_FILE, Bot, BotConstraint, BotStore, BotValues, bot_homes_beside, bots_path_beside,
};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{
    BOT_ROLE_NOTE, BOTS_EMPTY_TOOLTIP, BentermWindow, NewBot, StartedTerminal, bind_keys, ipc,
};
use gpui::{Action, Modifiers, TestAppContext, VisualTestContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(10);

struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
    /// Two folders a bot can look after.
    repos: [PathBuf; 2],
}

struct App {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        let repos = [root.join("benterm"), root.join("other")];
        for repo in &repos {
            std::fs::create_dir(repo).unwrap();
        }
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join("config.toml"), "").unwrap();
        Self {
            _dir: dir,
            root,
            repos,
        }
    }

    fn session(&self) -> PathBuf {
        self.root.join("state/session.json")
    }

    fn home(&self, name: &str) -> PathBuf {
        bot_homes_beside(&self.session()).join(name)
    }

    fn open(&self, cx: &mut TestAppContext) -> App {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let mut pty = PtyConfig::command("/bin/sh", ["-c", "echo ready; exec sleep 100"]);
        pty.cwd = Some(self.root.clone());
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
        std::thread::sleep(Duration::from_millis(5));
        self.cx.executor().advance_clock(Duration::from_millis(5));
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

    fn bots(&mut self) -> Vec<Bot> {
        self.root(|root, _| root.bots().to_vec())
    }

    fn names(&mut self) -> Vec<String> {
        self.bots().into_iter().map(|bot| bot.name).collect()
    }

    fn form_open(&mut self) -> bool {
        self.root(|root, _| root.bot_form().is_some())
    }

    fn form_error(&mut self) -> Option<String> {
        self.root(|root, cx| root.bot_form().and_then(|form| form.read(cx).error()))
    }

    fn form_name(&mut self) -> String {
        self.root(|root, cx| root.bot_form().expect("the form is open").read(cx).name(cx))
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
        self.pass_time();
    }

    fn dispatch(&mut self, action: impl Action) {
        self.window
            .update(&mut self.cx, |_, window, cx| {
                window.dispatch_action(action.boxed_clone(), cx)
            })
            .unwrap();
        self.pass_time();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.pass_time();
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.pass_time();
    }

    /// Makes a bot with the form: its name, the repositories one a line
    /// and its purpose.
    fn make(&mut self, name: &str, repositories: &[&PathBuf], purpose: &str) {
        self.dispatch(NewBot);
        assert!(self.form_open(), "the form opens");
        self.type_text(name);
        // Past the roles and the repositories offered to the folders
        // typed.
        self.keys("tab tab tab");
        for (at, repository) in repositories.iter().enumerate() {
            if at > 0 {
                self.keys("enter");
            }
            self.type_text(repository.to_str().unwrap());
        }
        self.keys("tab");
        self.type_text(purpose);
        self.keys("cmd-enter");
    }

    /// Answers the question the window asks with the button `answer`.
    fn answer(&mut self, answer: &str) {
        self.wait_until("the question", |app| app.cx.has_pending_prompt());
        self.cx.simulate_prompt_answer(answer);
        self.pass_time();
    }
}

#[gpui::test]
fn the_bots_section_is_its_heading_while_there_is_none(cx: &mut TestAppContext) {
    let place = Place::new();
    // On the window of before: the heading and the rows of the Bots
    // part are looked at.
    old_look_file(&place.root.join("config/config.toml"));
    let mut app = place.open(cx);
    assert!(app.drawn("bots-heading"));
    // How to make one is said by the tooltip of +.
    assert!(!app.drawn("bots-empty"));
    assert!(!app.drawn("bot-list"));
    assert!(!app.drawn("bot-0"));
    assert!(BOTS_EMPTY_TOOLTIP.contains("Bot はまだありません"));
    app.click("bots-new");
    assert!(app.form_open());
}

/// A role's prompt is put in the bot's first message, where it can
/// differ from the bot's rules; so a new bot starts with none, and the
/// row of roles says where the prompt goes (#692).
#[gpui::test]
fn a_new_bot_starts_with_no_role_and_the_row_says_where_its_prompt_goes(cx: &mut TestAppContext) {
    let place = Place::new();
    let roles = place.root.join("config/roles");
    std::fs::create_dir_all(&roles).unwrap();
    std::fs::write(
        roles.join("implementer.toml"),
        "name = \"implementer\"\nagent = \"claude\"\nprompt = \"あなたは実装の担当です。\"\n",
    )
    .unwrap();
    let mut app = place.open(cx);
    app.dispatch(NewBot);
    assert!(app.form_open());
    assert!(app.drawn("bot-role-1"), "the role is a choice");
    let role = app.root(|root, cx| root.bot_form().expect("the form is open").read(cx).role());
    assert_eq!(role, None);
    assert!(app.drawn("bot-role-note"));
    assert!(BOT_ROLE_NOTE.contains("prompt"), "{BOT_ROLE_NOTE}");
    assert!(BOT_ROLE_NOTE.contains("依頼文"), "{BOT_ROLE_NOTE}");
}

#[gpui::test]
fn a_bot_made_with_the_form_is_listed_and_has_its_home(cx: &mut TestAppContext) {
    let place = Place::new();
    // On the window of before: the heading and the rows of the Bots
    // part are looked at.
    old_look_file(&place.root.join("config/config.toml"));
    let mut app = place.open(cx);
    app.make(
        "keeper",
        &[&place.repos[0], &place.repos[1]],
        "Issue を読んで直し方を考える",
    );
    assert!(!app.form_open(), "{:?}", app.form_error());

    let bots = app.bots();
    assert_eq!(bots.len(), 1);
    assert_eq!(bots[0].name, "keeper");
    assert_eq!(bots[0].repositories, place.repos);
    assert_eq!(bots[0].purpose, "Issue を読んで直し方を考える");
    assert_eq!(bots[0].home, place.home("keeper"));
    let memory = place.home("keeper").join(BOT_MEMORY_FILE);
    assert_eq!(std::fs::read_to_string(memory).unwrap(), "");
    assert!(app.drawn("bot-0"));
    assert!(!app.drawn("bots-empty"));
}

#[gpui::test]
fn the_bots_are_still_there_after_a_restart(cx: &mut TestAppContext) {
    let place = Place::new();
    // On the window of before: the heading and the rows of the Bots
    // part are looked at.
    old_look_file(&place.root.join("config/config.toml"));
    let mut app = place.open(cx);
    app.make("keeper", &[&place.repos[0]], "見回る");
    app.make("watcher", &[], "");
    assert_eq!(app.names(), ["keeper", "watcher"]);
    app.cx.cx.quit();
    drop(app);

    let mut app = place.open(cx);
    assert_eq!(app.names(), ["keeper", "watcher"]);
    assert_eq!(app.bots()[0].purpose, "見回る");
    assert!(app.drawn("bot-0"));
    assert!(app.drawn("bot-1"));
}

#[gpui::test]
fn the_form_changes_the_name_and_the_purpose(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.make("keeper", &[&place.repos[0]], "見回る");
    std::fs::write(place.home("keeper").join(BOT_MEMORY_FILE), "メモ\n").unwrap();

    app.click("bot-edit-0");
    assert_eq!(app.form_name(), "keeper");
    app.keys("cmd-a");
    app.type_text("watcher");
    // Past the roles and the repositories to the purpose.
    app.keys("tab tab tab tab cmd-a");
    app.type_text("PR を見る");
    app.keys("cmd-enter");
    assert!(!app.form_open(), "{:?}", app.form_error());

    let bots = app.bots();
    assert_eq!(bots[0].name, "watcher");
    assert_eq!(bots[0].purpose, "PR を見る");
    assert_eq!(bots[0].repositories, [place.repos[0].clone()]);
    assert_eq!(
        std::fs::read_to_string(place.home("watcher").join(BOT_MEMORY_FILE)).unwrap(),
        "メモ\n"
    );
}

#[gpui::test]
fn the_form_changes_the_repositories(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.make("keeper", &[&place.repos[0]], "");

    app.click("bot-edit-0");
    // The repository it had is chosen among those offered: Space takes
    // it away, and the other is typed below.
    app.keys("tab tab space tab");
    app.type_text(place.repos[1].to_str().unwrap());
    app.keys("cmd-enter");
    assert!(!app.form_open(), "{:?}", app.form_error());
    assert_eq!(app.bots()[0].repositories, [place.repos[1].clone()]);
}

#[gpui::test]
fn a_name_that_is_taken_or_no_folder_name_is_refused_with_why(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.make("keeper", &[], "");

    app.make("Keeper", &[], "");
    assert!(app.form_open());
    let error = app.form_error().expect("the form says why");
    assert!(error.contains("keeper"), "{error}");
    assert!(error.contains("使われています"), "{error}");

    app.keys("escape");
    app.make("a/b", &[], "");
    let error = app.form_error().expect("the form says why");
    assert!(error.contains("「/」"), "{error}");
    assert_eq!(app.names(), ["keeper"]);
}

#[gpui::test]
fn a_repository_that_another_bot_looks_after_is_refused(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.make("keeper", &[&place.repos[0]], "");
    app.make("watcher", &[&place.repos[0]], "");
    assert!(app.form_open());
    let error = app.form_error().expect("the form says why");
    assert!(error.contains("keeper"), "{error}");
    assert!(error.contains("受け持って"), "{error}");
    assert_eq!(app.names(), ["keeper"]);
}

#[gpui::test]
fn a_folder_that_is_not_there_is_refused(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    let missing = place.root.join("missing");
    app.make("keeper", &[&missing], "");
    assert!(app.form_open());
    let error = app.form_error().expect("the form says why");
    assert!(error.contains("missing"), "{error}");
    assert_eq!(app.names(), Vec::<String>::new());
}

#[gpui::test]
fn deleting_a_bot_asks_whether_its_memory_is_kept(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.make("keeper", &[], "");
    app.make("watcher", &[], "");
    std::fs::write(place.home("keeper").join(BOT_MEMORY_FILE), "メモ\n").unwrap();

    app.click("bot-edit-0");
    app.click("bot-form-delete");
    app.answer("Cancel");
    assert_eq!(app.names(), ["keeper", "watcher"]);

    app.click("bot-form-delete");
    app.answer("Keep Memory");
    assert_eq!(app.names(), ["watcher"]);
    assert!(!app.form_open());
    assert_eq!(
        std::fs::read_to_string(place.home("keeper").join(BOT_MEMORY_FILE)).unwrap(),
        "メモ\n"
    );

    // With the keyboard.
    app.click("bot-edit-0");
    app.keys("cmd-backspace");
    app.answer("Delete Memory");
    assert_eq!(app.names(), Vec::<String>::new());
    assert!(!place.home("watcher").exists());
}

/// The form of a new bot opens with the seven constraints a new bot
/// starts without already marked, and says which three stay. Made
/// without a change, the bot has those seven lifted.
#[gpui::test]
fn a_new_bot_made_without_a_change_has_the_seven_lifted(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.dispatch(NewBot);
    let shown = app.root(|root, cx| root.bot_form().map(|form| form.read(cx).lifted()));
    assert_eq!(shown, Some(BotConstraint::FOR_A_NEW_BOT.to_vec()));
    app.draw();
    assert!(app.drawn("bot-constraints-new-note"));
    app.keys("escape");

    app.make("keeper", &[], "");
    assert!(!app.form_open(), "{:?}", app.form_error());
    let lifted = app.bots()[0].lifted.clone();
    assert_eq!(lifted, BotConstraint::FOR_A_NEW_BOT);
    for kept in [
        BotConstraint::GithubWrite,
        BotConstraint::WorkerApproval,
        BotConstraint::Ask,
    ] {
        assert!(!lifted.contains(&kept), "{kept:?}");
    }
}

/// A mark taken off in the form of a new bot leaves that constraint on.
#[gpui::test]
fn a_mark_taken_off_in_a_new_bot_keeps_that_constraint(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.dispatch(NewBot);
    app.type_text("keeper");
    // Tab takes the keyboard to the constraints, which come into view.
    app.keys("tab tab tab tab tab tab");
    app.click("bot-constraint-web");
    app.keys("cmd-enter");
    assert!(!app.form_open(), "{:?}", app.form_error());
    let expected: Vec<BotConstraint> = BotConstraint::FOR_A_NEW_BOT
        .into_iter()
        .filter(|one| *one != BotConstraint::Web)
        .collect();
    assert_eq!(app.bots()[0].lifted, expected);
}

/// A bot made before opens in its form with the marks of its record,
/// and without the note of a new bot.
#[gpui::test]
fn a_bot_made_before_opens_with_the_marks_of_its_record(cx: &mut TestAppContext) {
    let place = Place::new();
    BotStore::open(Some(&bots_path_beside(&place.session())))
        .create(BotValues {
            name: "keeper".into(),
            role: None,
            repositories: Vec::new(),
            purpose: String::new(),
            character: None,
            lifted: vec![BotConstraint::Web],
            look_around: Default::default(),
            schedule: Default::default(),
        })
        .unwrap();
    let mut app = place.open(cx);
    app.click("bot-edit-0");
    let shown = app.root(|root, cx| root.bot_form().map(|form| form.read(cx).lifted()));
    assert_eq!(shown, Some(vec![BotConstraint::Web]));
    app.draw();
    assert!(!app.drawn("bot-constraints-new-note"));
    app.keys("cmd-enter");
    assert!(!app.form_open(), "{:?}", app.form_error());
    assert_eq!(app.bots()[0].lifted, [BotConstraint::Web]);
}
