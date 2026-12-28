//! Choosing the repositories of a bot in its form: those of
//! `[auto_issues]` and of the open workspaces are offered, the one of
//! the focused pane is chosen for a new bot, one that another bot looks
//! after cannot be chosen, and a folder that is not offered is typed.
//!
//! The window is a real one, with real git repositories without a
//! remote in a temporary directory.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

use benterm_task::Bot;
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, NewBot, StartedTerminal, bind_keys, ipc};
use gpui::{Action, Modifiers, TestAppContext, VisualTestContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(10);

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("config")).unwrap();
        Self { _dir: dir, root }
    }

    /// A repository `name` with one commit.
    fn repo(&self, name: &str) -> PathBuf {
        let path = self.root.join(name);
        std::fs::create_dir(&path).unwrap();
        git(&path, &["init", "-q", "-b", "main"]);
        std::fs::write(path.join("README.md"), "one\n").unwrap();
        git(&path, &["add", "README.md"]);
        git(&path, &["commit", "-q", "-m", "one"]);
        path
    }

    /// A folder in no repository.
    fn folder(&self, name: &str) -> PathBuf {
        let path = self.root.join(name);
        std::fs::create_dir(&path).unwrap();
        path
    }

    /// Opens a window with `listed` in `[auto_issues]`, or without the
    /// table when there is none, and its pane in `workspace`.
    fn open(&self, cx: &mut TestAppContext, listed: &[&Path], workspace: &Path) -> App {
        let config = self.root.join("config");
        let mut settings = String::new();
        if !listed.is_empty() {
            let roles = config.join("roles");
            std::fs::create_dir_all(&roles).unwrap();
            std::fs::write(
                roles.join("worker.toml"),
                "name = \"worker\"\nagent = \"claude\"\nprompt = \"p\"\n",
            )
            .unwrap();
            let items: Vec<String> = listed
                .iter()
                .map(|path| format!("{{ path = {path:?}, role = \"worker\" }}"))
                .collect();
            settings = format!("[auto_issues]\nrepositories = [{}]\n", items.join(", "));
        }
        let file = config.join("config.toml");
        std::fs::write(&file, settings).unwrap();
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let mut pty = PtyConfig::command("/bin/sh", ["-c", "echo ready; exec sleep 100"]);
        pty.cwd = Some(workspace.to_path_buf());
        let socket = self.root.join("benterm.sock");
        let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
        let feed = ConfigFeed::watch(&file);
        let session = self.root.join("state/session.json");
        let window = cx
            .update(|cx| {
                ipc::open_session_window(pty, start, Some(socket), Some(session), feed, cx)
            })
            .unwrap();
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.update(|window, _| window.activate_window());
        vcx.run_until_parked();
        let mut app = App { window, cx: vcx };
        let count = listed.len();
        app.wait_until("the settings", |app| {
            app.root(|root, _| root.auto_repositories().len()) == count
        });
        app
    }
}

struct App {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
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

    fn form_open(&mut self) -> bool {
        self.root(|root, _| root.bot_form().is_some())
    }

    /// The repositories the form offers, each with the bot that looks
    /// after it, if another does.
    fn offered(&mut self) -> Vec<(PathBuf, Option<String>)> {
        self.root(|root, cx| {
            let form = root.bot_form().expect("the form is open");
            form.read(cx)
                .repository_choices()
                .iter()
                .map(|choice| (choice.root.clone(), choice.taken_by.clone()))
                .collect()
        })
    }

    fn chosen(&mut self) -> Vec<PathBuf> {
        self.root(|root, cx| {
            let form = root.bot_form().expect("the form is open");
            form.read(cx).chosen_repositories()
        })
    }

    /// Opens the form for a new bot and waits until the repositories
    /// are found.
    fn new_bot(&mut self) {
        self.dispatch(NewBot);
        assert!(self.form_open(), "the form opens");
        self.wait_until("the repositories", |app| {
            app.root(|root, cx| {
                !root
                    .bot_form()
                    .expect("the form is open")
                    .read(cx)
                    .finding_repositories()
            })
        });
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
}

#[gpui::test]
fn the_repositories_of_the_settings_and_of_the_workspaces_are_offered(cx: &mut TestAppContext) {
    let place = Place::new();
    let listed = place.repo("listed");
    let open = place.repo("open");
    std::fs::create_dir(open.join("src")).unwrap();
    place.repo("elsewhere");
    let mut app = place.open(cx, &[&listed], &open.join("src"));

    app.new_bot();
    // The main checkouts, and not a repository that is only on the disk.
    assert_eq!(app.offered(), [(listed, None), (open.clone(), None)]);
    // The one of the focused pane is chosen already.
    assert_eq!(app.chosen(), [open]);
}

#[gpui::test]
fn the_keys_alone_choose_the_repositories_of_a_new_bot(cx: &mut TestAppContext) {
    let place = Place::new();
    let listed = place.repo("listed");
    let open = place.repo("open");
    let mut app = place.open(cx, &[&listed], &open);

    app.new_bot();
    app.type_text("keeper");
    // Past the roles to the repositories offered, on the first.
    app.keys("tab tab space");
    assert_eq!(app.chosen(), [listed.clone(), open.clone()]);
    // The one of the pane is taken away again.
    app.keys("down space");
    assert_eq!(app.chosen(), std::slice::from_ref(&listed));
    app.keys("cmd-enter");

    assert!(!app.form_open(), "the bot is saved");
    let bots = app.bots();
    assert_eq!(bots[0].name, "keeper");
    assert_eq!(bots[0].repositories, [listed]);
}

#[gpui::test]
fn a_click_chooses_a_repository_or_takes_it_away(cx: &mut TestAppContext) {
    let place = Place::new();
    let listed = place.repo("listed");
    let open = place.repo("open");
    let mut app = place.open(cx, &[&listed], &open);

    app.new_bot();
    app.click("bot-repository-0");
    assert_eq!(app.chosen(), [listed.clone(), open.clone()]);
    app.click("bot-repository-1");
    assert_eq!(app.chosen(), [listed]);
}

#[gpui::test]
fn without_auto_issues_the_open_workspace_is_offered(cx: &mut TestAppContext) {
    let place = Place::new();
    let open = place.repo("open");
    let mut app = place.open(cx, &[], &open);

    app.new_bot();
    assert_eq!(app.offered(), [(open.clone(), None)]);
    assert_eq!(app.chosen(), std::slice::from_ref(&open));
    app.type_text("keeper");
    app.keys("cmd-enter");

    assert!(!app.form_open(), "the bot is saved");
    assert_eq!(app.bots()[0].repositories, [open]);
}

#[gpui::test]
fn a_repository_another_bot_looks_after_cannot_be_chosen(cx: &mut TestAppContext) {
    let place = Place::new();
    let open = place.repo("open");
    let mut app = place.open(cx, &[], &open);
    app.new_bot();
    app.type_text("first");
    app.keys("cmd-enter");
    assert_eq!(app.bots()[0].repositories, std::slice::from_ref(&open));

    app.new_bot();
    // Offered, with the bot that looks after it, and not chosen.
    assert_eq!(app.offered(), [(open.clone(), Some("first".to_owned()))]);
    assert!(app.chosen().is_empty());
    assert!(app.drawn("bot-repository-0-taken"));
    app.type_text("second");
    app.keys("tab tab space");
    assert!(app.chosen().is_empty());
    app.click("bot-repository-0");
    assert!(app.chosen().is_empty());
    app.keys("cmd-enter");

    assert!(!app.form_open(), "the bot is saved");
    let second = app.bots().into_iter().find(|bot| bot.name == "second");
    assert!(second.expect("the second bot").repositories.is_empty());
}

#[gpui::test]
fn a_folder_that_is_not_offered_is_typed(cx: &mut TestAppContext) {
    let place = Place::new();
    let open = place.repo("open");
    let other = place.folder("other");
    let mut app = place.open(cx, &[], &open);

    app.new_bot();
    app.type_text("keeper");
    // Past the roles and the repositories offered to the folders typed.
    app.keys("tab tab tab");
    app.type_text(other.to_str().unwrap());
    app.keys("cmd-enter");

    assert!(!app.form_open(), "the bot is saved");
    assert_eq!(app.bots()[0].repositories, [open, other]);
}

#[gpui::test]
fn a_typed_folder_that_is_not_there_is_still_refused(cx: &mut TestAppContext) {
    let place = Place::new();
    let open = place.repo("open");
    let mut app = place.open(cx, &[], &open);

    app.new_bot();
    app.type_text("keeper");
    app.keys("tab tab tab");
    app.type_text(place.root.join("gone").to_str().unwrap());
    app.keys("cmd-enter");

    assert!(app.form_open(), "the form stays open");
    assert!(app.bots().is_empty());
}
