//! What the Workspaces and Bots parts of the sidebar of before did, done
//! with the rack and the shelf: a workspace is renamed in a field over
//! the window, and a bot is edited, stopped and its memory looked at from
//! the menu of its card and from the command palette, which reaches the
//! bots that are not on the shelf too.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

use benterm_task::{BotStore, BotValues, bots_path_beside};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, StartedTerminal, bind_keys, ipc};
use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, WindowHandle};

struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
}

struct App {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
}

impl Place {
    /// A repository the window's shell starts in, and two bots: `keeper`
    /// looks after the repository and is on the shelf, `far` looks
    /// after none and is not.
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("config/roles")).unwrap();
        std::fs::write(root.join("config/config.toml"), "").unwrap();
        let repo = root.join("repo");
        std::fs::create_dir(&repo).unwrap();
        let init = Command::new("git")
            .args(["init", "-q"])
            .arg(&repo)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
        assert!(init.success());
        let place = Self {
            _dir: dir,
            root,
            repo,
        };
        let store = BotStore::open(Some(&bots_path_beside(&place.session())));
        store
            .create(BotValues {
                name: "keeper".into(),
                repositories: vec![place.repo.clone()],
                ..BotValues::default()
            })
            .unwrap();
        store
            .create(BotValues {
                name: "far".into(),
                ..BotValues::default()
            })
            .unwrap();
        place
    }

    fn session(&self) -> PathBuf {
        self.root.join("state/session.json")
    }

    fn open(&self, cx: &mut TestAppContext) -> App {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let mut pty = PtyConfig::command("/bin/sh", ["-c", "sleep 100"]);
        pty.cwd = Some(self.repo.clone());
        let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
        let feed = ConfigFeed::watch(&self.root.join("config/config.toml"));
        let window = cx
            .update(|cx| ipc::open_session_window(pty, start, None, Some(self.session()), feed, cx))
            .unwrap();
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.update(|window, _| window.activate_window());
        vcx.run_until_parked();
        let mut app = App { window, cx: vcx };
        app.draw();
        app
    }
}

impl App {
    fn root<T>(&mut self, read: impl FnOnce(&BentermWindow, &gpui::App) -> T) -> T {
        self.window.read_with(&self.cx, read).unwrap()
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        self.cx.run_until_parked();
    }

    fn bounds(&mut self, selector: &str) -> Option<gpui::Bounds<gpui::Pixels>> {
        self.draw();
        self.cx
            .debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.draw();
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.draw();
    }

    fn terminal_has_keyboard(&mut self) -> bool {
        let handle = self
            .window
            .update(&mut self.cx, |root, _, cx| {
                root.terminal(cx).read(cx).focus_handle().clone()
            })
            .unwrap();
        self.cx.update(|window, _| handle.is_focused(window))
    }

    fn name(&mut self) -> String {
        self.root(|root, _| root.workspace_name(root.selected_workspace()).unwrap())
    }

    /// The names of the menu opened with the right button on `selector`.
    fn menu_of(&mut self, selector: &str) -> Vec<String> {
        let at = self.bounds(selector).expect("drawn").center();
        self.cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        self.cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        self.draw();
        self.window
            .update(&mut self.cx, |root, _, cx| {
                let menu = root.context_menu().expect("the menu is open");
                menu.read(cx)
                    .items()
                    .iter()
                    .map(|item| item.name.clone())
                    .collect()
            })
            .unwrap()
    }

    fn choose_in_menu(&mut self, names: &[String], name: &str) {
        let index = names
            .iter()
            .position(|item| item == name)
            .unwrap_or_else(|| panic!("the menu has no {name}: {names:?}"));
        let at = self
            .bounds(&format!("context-menu-item-{index}"))
            .expect("drawn")
            .center();
        self.cx.simulate_click(at, Modifiers::none());
        self.draw();
    }

    /// Runs the command `name` of the palette.
    fn run_from_palette(&mut self, name: &str) {
        self.keys("cmd-k");
        let shown: Vec<String> = self.root(|root, cx| {
            let palette = root.command_palette().expect("the palette is open");
            palette
                .read(cx)
                .shown(cx)
                .into_iter()
                .map(|command| command.name)
                .collect()
        });
        assert!(
            shown.iter().any(|shown| shown == name),
            "{name} in {shown:?}"
        );
        self.type_text(name);
        self.keys("enter");
    }

    fn form_of(&mut self) -> Option<String> {
        self.root(|root, cx| root.bot_form().map(|form| form.read(cx).name(cx)))
    }

    fn stopped(&mut self, name: &str) -> bool {
        self.root(|root, _| {
            root.bots()
                .iter()
                .find(|bot| bot.name == name)
                .unwrap()
                .stopped
        })
    }
}

#[gpui::test]
fn the_key_for_a_new_name_gives_a_field_over_the_window(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    let before = app.name();

    app.keys("cmd-shift-r");
    let field = app.bounds("workspace-rename").expect("the field is drawn");
    let window = app.cx.update(|window, _| window.viewport_size());
    assert!(field.bottom() <= window.height && field.right() <= window.width);
    // The old name is chosen, and what is typed takes its place.
    app.type_text("tidy");
    app.keys("enter");
    assert_eq!(app.name(), "tidy");
    assert!(app.bounds("workspace-rename").is_none());
    assert!(app.terminal_has_keyboard());

    // Escape keeps the name.
    app.keys("cmd-shift-r");
    app.type_text("other");
    app.keys("escape");
    assert_eq!(app.name(), "tidy");
    assert!(app.bounds("workspace-rename").is_none());
    assert!(app.terminal_has_keyboard());
    assert_ne!(before, "tidy");
}

#[gpui::test]
fn the_menu_of_the_card_of_a_bot_edits_stops_and_shows_its_memory(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    // Only keeper looks after the repository of the workspace.
    assert!(
        app.bounds("shelf-bot-0").is_some(),
        "keeper is on the shelf"
    );
    assert!(app.bounds("shelf-bot-1").is_none(), "far is not");
    let card = "shelf-bot-0".to_owned();

    let names = app.menu_of(&card);
    assert_eq!(names, ["Open", "Edit", "Stop", "Memory History"]);
    app.choose_in_menu(&names, "Edit");
    assert_eq!(app.form_of().as_deref(), Some("keeper"));
    app.keys("escape");
    assert_eq!(app.form_of(), None);

    let names = app.menu_of(&card);
    app.choose_in_menu(&names, "Stop");
    assert!(app.stopped("keeper"));
    let names = app.menu_of(&card);
    assert_eq!(names, ["Open", "Edit", "Resume", "Memory History"]);
    app.choose_in_menu(&names, "Resume");
    assert!(!app.stopped("keeper"));

    let names = app.menu_of(&card);
    app.choose_in_menu(&names, "Memory History");
    assert!(app.root(|root, _| root.memory_history_is_open()));
}

#[gpui::test]
fn the_palette_reaches_a_bot_that_is_not_on_the_shelf(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);

    app.run_from_palette("Edit Bot: far");
    assert_eq!(app.form_of().as_deref(), Some("far"));
    app.keys("escape");

    app.run_from_palette("Stop Bot: far");
    assert!(app.stopped("far"));
    app.run_from_palette("Resume Bot: far");
    assert!(!app.stopped("far"));

    app.run_from_palette("Bot Memory History: far");
    assert!(app.root(|root, _| root.memory_history_is_open()));
    app.keys("escape");

    // Opening one is offered for every bot.
    app.keys("cmd-k");
    let shown: Vec<String> = app.root(|root, cx| {
        root.command_palette()
            .unwrap()
            .read(cx)
            .shown(cx)
            .into_iter()
            .map(|command| command.name)
            .collect()
    });
    assert!(shown.iter().any(|name| name == "Bot: far"), "{shown:?}");
    assert!(shown.iter().any(|name| name == "Bot: keeper"), "{shown:?}");
}
