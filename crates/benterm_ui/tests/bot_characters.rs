//! The character of a bot in the window: picked by its name when the
//! bot is made, chosen again in the form with the keyboard or the mouse,
//! and drawn beside the bot's name in the sidebar, in the Needs You list
//! and in the header of its terminal. A record that names a character
//! that is not here shows the one the name picks.
//!
//! The window is a real one, and `claude` is a made-up one.

#[path = "common/bot_rows.rs"]
mod bot_rows;

#[path = "common/old_look.rs"]
mod old_look;
use old_look::old_look_file;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use benterm_characters::{Character, NAMES};
use benterm_task::{
    Bot, BotAsks, BotQuestion, BotStore, BotValues, bot_asks_path_beside, bots_path_beside,
};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, NewBot, StartedTerminal, bind_keys, ipc};
use gpui::{Action, Modifiers, TestAppContext, VisualTestContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(10);

struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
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
        std::fs::create_dir_all(root.join("config/roles")).unwrap();
        std::fs::write(root.join("config/config.toml"), "").unwrap();
        std::fs::create_dir_all(root.join("fake")).unwrap();
        fake_bot_gate(&root.join("fake/benterm"));
        // A made-up claude that waits, as Claude Code does.
        let claude = root.join("fake/claude");
        std::fs::write(&claude, "#!/bin/sh\nsleep 100\n").unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { _dir: dir, root }
    }

    fn session(&self) -> PathBuf {
        self.root.join("state/session.json")
    }

    fn make(&self, name: &str, character: Option<&str>) -> Bot {
        BotStore::open(Some(&bots_path_beside(&self.session())))
            .create(BotValues {
                name: name.into(),
                character: character.map(str::to_owned),
                ..BotValues::default()
            })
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
        // High enough that the form shows the characters without a
        // scroll, below the repositories offered.
        vcx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(900.)));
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

    fn bots(&mut self) -> Vec<Bot> {
        self.root(|root, _| root.bots().to_vec())
    }

    fn form_character(&mut self) -> String {
        self.root(|root, _cx| {
            root.bot_form()
                .expect("the form is open")
                .read(_cx)
                .character()
                .to_owned()
        })
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        let _ = self
            .window
            .update(&mut self.cx, |_, window, _| window.refresh());
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, selector: String) -> bool {
        self.draw();
        self.cx.debug_bounds(selector.leak()).is_some()
    }

    fn click(&mut self, selector: String) {
        self.draw();
        // The rows of the bots are not drawn with the shelf; what their
        // buttons do is run as the menu of a card and the palette run it.
        if bot_rows::press_bot_row(&selector, self.window, &mut self.cx) {
            self.pass_time();
            return;
        }
        let selector: &'static str = selector.leak();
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
}

/// The character `by` places after `from` in the form's list.
fn after(from: Character, by: usize) -> &'static str {
    NAMES[(from.index() + by) % NAMES.len()]
}

#[gpui::test]
fn a_bot_made_with_the_form_has_the_character_its_name_picks(cx: &mut TestAppContext) {
    let place = Place::new();
    // On the window of before: the picture is looked for on the row of the Bots part.
    old_look_file(&place.root.join("config/config.toml"));
    let mut app = place.open(cx);
    app.dispatch(NewBot);
    app.cx.simulate_input("keeper");
    app.pass_time();
    let picked = Character::of_bot("keeper").name();
    assert_eq!(
        app.form_character(),
        picked,
        "the form shows it while the name is typed"
    );
    app.keys("cmd-enter");

    let bots = app.bots();
    assert_eq!(bots[0].character.as_deref(), Some(picked));
    assert!(app.drawn(format!("bot-character-0-{picked}")));
}

#[gpui::test]
fn the_keyboard_chooses_another_character_in_the_form(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.dispatch(NewBot);
    app.cx.simulate_input("keeper");
    app.pass_time();
    // Past the role, the repositories offered and typed, and the purpose.
    app.keys("tab tab tab tab tab");
    app.keys("right");
    let picked = Character::of_bot("keeper");
    assert_eq!(app.form_character(), after(picked, 1));
    app.keys("down");
    assert_eq!(app.form_character(), after(picked, 7));
    app.keys("left up");
    assert_eq!(app.form_character(), picked.name());
    app.keys("right");
    // A name typed after the choice does not take it away.
    app.keys("shift-tab shift-tab shift-tab shift-tab shift-tab");
    app.cx.simulate_input("2");
    app.pass_time();
    assert_eq!(app.form_character(), after(picked, 1));
    app.keys("cmd-enter");

    assert_eq!(app.bots()[0].character.as_deref(), Some(after(picked, 1)));
}

#[gpui::test]
fn a_click_chooses_the_character_of_a_bot_again(cx: &mut TestAppContext) {
    let place = Place::new();
    // On the window of before: the picture is looked for on the row of the Bots part.
    old_look_file(&place.root.join("config/config.toml"));
    place.make("keeper", Some("tofu-kozo"));
    let mut app = place.open(cx);
    app.click("bot-edit-0".to_owned());
    assert_eq!(app.form_character(), "tofu-kozo");
    assert!(app.drawn("bot-character-choice-tofu-kozo-chosen".to_owned()));

    app.click("bot-character-choice-shrimp-ryu".to_owned());
    assert_eq!(app.form_character(), "shrimp-ryu");
    app.keys("cmd-enter");

    assert_eq!(app.bots()[0].character.as_deref(), Some("shrimp-ryu"));
    assert!(app.drawn("bot-character-0-shrimp-ryu".to_owned()));
}

#[gpui::test]
fn a_character_that_is_not_here_is_shown_as_the_one_the_name_picks(cx: &mut TestAppContext) {
    let place = Place::new();
    // On the window of before: the picture is looked for on the row of the Bots part.
    old_look_file(&place.root.join("config/config.toml"));
    place.make("keeper", Some("gone"));
    let mut app = place.open(cx);
    let picked = Character::of_bot("keeper").name();
    assert!(app.drawn(format!("bot-character-0-{picked}")));
    app.click("bot-edit-0".to_owned());
    assert_eq!(app.form_character(), picked);
}

#[gpui::test]
fn the_needs_you_list_shows_the_character_beside_the_name(cx: &mut TestAppContext) {
    let place = Place::new();
    // On the window of before: the picture is looked for on the row of the Bots part.
    old_look_file(&place.root.join("config/config.toml"));
    place.make("keeper", Some("tofu-kozo"));
    BotAsks::open(Some(&bot_asks_path_beside(&place.session())))
        .ask(
            "keeper",
            vec![BotQuestion {
                text: "どちらで直しますか".into(),
                options: vec!["A".into(), "B".into()],
            }],
        )
        .unwrap();
    let mut app = place.open(cx);
    app.click("bots-needs-you".to_owned());
    assert!(app.drawn("needs-you-character-keeper-tofu-kozo".to_owned()));
}

#[gpui::test]
fn the_header_of_a_bots_terminal_shows_its_character_and_name(cx: &mut TestAppContext) {
    let place = Place::new();
    // On the window of before, where the bot's terminal is in a pane with
    // its header; with the shelf it is behind the window.
    old_look_file(&place.root.join("config/config.toml"));
    place.make("keeper", Some("tofu-kozo"));
    let mut app = place.open(cx);
    app.click("bot-0".to_owned());
    let mut pane = None;
    app.wait_until("the bot's agent", |app| {
        pane = app.root(|root, _| root.bot_agent("keeper").map(|pane| pane.get()));
        pane.is_some()
    });
    let pane = pane.unwrap();
    app.wait_until("the header", |app| {
        app.drawn(format!("pane-bot-character-{pane}-tofu-kozo"))
    });
    assert!(app.drawn(format!("pane-bot-name-{pane}")));

    // Chosen again while it runs, the header has the new one.
    app.click("bot-edit-0".to_owned());
    app.click("bot-character-choice-shrimp-ryu".to_owned());
    app.keys("cmd-enter");
    assert!(app.drawn(format!("pane-bot-character-{pane}-shrimp-ryu")));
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
