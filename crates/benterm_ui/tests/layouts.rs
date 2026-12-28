//! Layouts in the window: New Task and New Workspace open the panes of a
//! layout of the config file, with the agents of its roles, its shells
//! and its browsers, and a layout with a mistake is said in the bar and
//! not offered.
//!
//! The window is a real one, the repository is a real one in a temporary
//! directory, and the agent is a made-up `claude` that writes down its
//! arguments and where it runs.

#[path = "common/pages.rs"]
mod pages;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

use benterm_layout::{SplitDirection, TreeShape};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, NewTask, OpenLayout, StartedTerminal, bind_keys, ipc, menu};
use gpui::{Action, OwnedMenuItem, TestAppContext, VisualTestContext, WindowHandle};
use pages::Pages;

const TIMEOUT: Duration = Duration::from_secs(10);

const REVIEWER: &str = r#"
name = "reviewer"
agent = "claude"
prompt = "差分を読んで指摘する"
"#;

/// The agent on the left, a shell above a browser on the right.
const WORK: &str = r#"
[[layouts]]
name = "work"
split = "right"
ratio = 0.6
first = { role = "reviewer" }
second = { split = "down", ratio = 0.3, first = { shell = true }, second = { browser = "http://localhost:3000/" } }
"#;

struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
    trees: PathBuf,
    args: PathBuf,
}

struct App {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    pages: Pages,
}

fn git(dir: &Path, args: &[&str]) {
    let done = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
}

fn executable(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

impl Place {
    /// A place whose config file has `config` after the place of the
    /// worktrees.
    fn new(config: &str) -> Self {
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        let repo = root.join("benterm");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("README.md"), "one\n").unwrap();
        git(&repo, &["add", "README.md"]);
        git(&repo, &["commit", "-q", "-m", "one"]);
        let trees = root.join("trees");
        let config_dir = root.join("config");
        std::fs::create_dir_all(config_dir.join("roles")).unwrap();
        std::fs::write(config_dir.join("roles/reviewer.toml"), REVIEWER).unwrap();
        std::fs::write(
            config_dir.join("config.toml"),
            format!(
                "[worktrees]\ndirectory = {:?}\n{config}",
                trees.to_str().unwrap()
            ),
        )
        .unwrap();
        let args = root.join("args");
        std::fs::create_dir(&args).unwrap();
        std::fs::create_dir(root.join("fake")).unwrap();
        executable(
            &root.join("fake/claude"),
            &format!(
                "#!/bin/sh\n[ \"$1\" = --help ] && {{ echo '  --no-daemon'; exit 0; }}\n\
                 f={}/$BENTERM_PANE_ID\npwd > $f.cwd\nenv > $f.env\n\
                 printf '%s\\0' \"$@\" > $f.part && mv $f.part $f\n\
                 echo started\nexec sleep 100\n",
                args.display()
            ),
        );
        Self {
            _dir: dir,
            root,
            repo,
            trees,
            args,
        }
    }

    fn open(&self, cx: &mut TestAppContext) -> App {
        cx.executor().allow_parking();
        let pages = cx.update(|cx| {
            bind_keys(cx);
            menu::install(cx);
            Pages::install(cx)
        });
        let mut pty = PtyConfig::command("/bin/sh", ["-c", "echo ready; exec sleep 100"]);
        pty.cwd = Some(self.repo.clone());
        pty.env = vec![(
            "PATH".into(),
            format!("{}/fake:/usr/bin:/bin", self.root.display()).into(),
        )];
        let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
        let feed = ConfigFeed::watch(&self.root.join("config/config.toml"));
        let session = self.root.join("state/session.json");
        let socket = self.root.join("benterm.sock");
        let window = cx
            .update(|cx| {
                ipc::open_session_window(pty, start, Some(socket), Some(session), feed, cx)
            })
            .unwrap();
        let vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        let mut app = App {
            window,
            cx: vcx,
            pages,
        };
        app.pass_time();
        app
    }

    /// The arguments the made-up claude was started with in `pane`, and
    /// the directory it was started in.
    fn claude_in(&self, app: &mut App, pane: u64) -> (Vec<String>, PathBuf) {
        let file = self.args.join(pane.to_string());
        app.wait_until("the agent's arguments", |_| file.exists());
        let args = std::fs::read(&file)
            .unwrap()
            .split(|byte| *byte == 0)
            .filter(|arg| !arg.is_empty())
            .map(|arg| String::from_utf8(arg.to_vec()).unwrap())
            .collect();
        let cwd = std::fs::read_to_string(self.args.join(format!("{pane}.cwd"))).unwrap();
        (args, PathBuf::from(cwd.trim()))
    }
}

/// What a pane of the selected tab holds.
#[derive(Debug, PartialEq)]
enum Held {
    Terminal(String),
    Browser,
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

    fn dispatch(&mut self, action: impl Action) {
        self.window
            .update(&mut self.cx, |_, window, cx| {
                window.dispatch_action(action.boxed_clone(), cx)
            })
            .unwrap();
        self.pass_time();
    }

    fn workspace_count(&mut self) -> usize {
        self.window
            .update(&mut self.cx, |root, _, _| root.workspaces().len())
            .unwrap()
    }

    /// The splits of the selected tab, without its pane ids.
    fn shape(&mut self) -> TreeShape<()> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.grid(cx).read(cx).shape().map(&mut |_| ())
            })
            .unwrap()
    }

    /// The panes of the selected tab in tree order, and what each holds:
    /// the text of a terminal, or a browser.
    fn panes(&mut self) -> Vec<(u64, Held)> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                let grid = root.grid(cx).read(cx);
                grid.panes()
                    .into_iter()
                    .map(|pane| {
                        let held = match grid.terminal(pane) {
                            Some(view) => Held::Terminal(view.read(cx).text(None)),
                            None => {
                                assert!(grid.browser(pane).is_some());
                                Held::Browser
                            }
                        };
                        (pane.get(), held)
                    })
                    .collect()
            })
            .unwrap()
    }

    fn focused_pane(&mut self) -> u64 {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.grid(cx).read(cx).focused().get()
            })
            .unwrap()
    }

    fn form_layout(&mut self) -> Option<String> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.task_form().unwrap().read(cx).layout()
            })
            .unwrap()
    }

    fn form_layouts(&mut self) -> Vec<String> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.task_form().unwrap().read(cx).layouts()
            })
            .unwrap()
    }

    fn form_role(&mut self) -> Option<String> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.task_form().unwrap().read(cx).role()
            })
            .unwrap()
    }

    fn shown_messages(&mut self) -> Vec<String> {
        self.window
            .update(&mut self.cx, |root, _, _| root.shown_messages())
            .unwrap()
    }

    fn task_role(&mut self) -> Option<String> {
        self.window
            .update(&mut self.cx, |root, _, _| {
                root.task_of_workspace(root.selected_workspace())
                    .and_then(|task| task.role.clone())
            })
            .unwrap()
    }

    fn agent_names(&mut self) -> Vec<String> {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.agents(cx).into_iter().map(|row| row.name).collect()
            })
            .unwrap()
    }
}

/// The shape of [`WORK`].
fn work_shape() -> TreeShape<()> {
    TreeShape::Split {
        direction: SplitDirection::Right,
        ratio: 0.6,
        first: Box::new(TreeShape::Pane(())),
        second: Box::new(TreeShape::Split {
            direction: SplitDirection::Down,
            ratio: 0.3,
            first: Box::new(TreeShape::Pane(())),
            second: Box::new(TreeShape::Pane(())),
        }),
    }
}

/// The items of the menu bar whose action is `A`, by their names.
fn menu_items<A: Action>(cx: &mut TestAppContext) -> Vec<String> {
    fn walk<A: Action>(items: &[OwnedMenuItem], found: &mut Vec<String>) {
        for item in items {
            match item {
                OwnedMenuItem::Action { name, action, .. } if action.as_any().is::<A>() => {
                    found.push(name.to_string())
                }
                OwnedMenuItem::Submenu(submenu) => walk::<A>(&submenu.items, found),
                _ => {}
            }
        }
    }
    let menus = cx.update(|cx| cx.get_menus()).expect("the menus are set");
    let mut found = Vec::new();
    for menu in &menus {
        walk::<A>(&menu.items, &mut found);
    }
    found
}

#[gpui::test]
fn a_task_with_a_layout_opens_its_panes_with_the_role_the_shell_and_the_browser(
    cx: &mut TestAppContext,
) {
    let place = Place::new(WORK);
    let mut app = place.open(cx);
    app.dispatch(NewTask);
    app.cx.simulate_input("かんばん");
    app.cx.simulate_keystrokes("tab");
    app.cx.simulate_input("列を足す");
    // The layout comes after the work, with none chosen.
    app.cx.simulate_keystrokes("tab");
    assert_eq!(app.form_layouts(), ["work"]);
    assert_eq!(app.form_layout(), None);
    app.cx.simulate_keystrokes("right");
    assert_eq!(app.form_layout().as_deref(), Some("work"));
    // What the layout starts is shown before the task is made.
    assert!(app.cx.debug_bounds("task-layout-panes").is_some());
    app.cx.simulate_keystrokes("enter");

    app.wait_until("the task's workspace", |app| app.workspace_count() == 2);
    assert_eq!(app.shape(), work_shape());
    let panes = app.panes();
    assert_eq!(panes.len(), 3);
    // The role's agent has the work, in the worktree.
    let (args, cwd) = place.claude_in(&mut app, panes[0].0);
    assert_eq!(
        args.last().map(String::as_str),
        Some("差分を読んで指摘する\n\n列を足す")
    );
    assert!(cwd.starts_with(&place.trees), "{cwd:?}");
    assert_eq!(app.focused_pane(), panes[0].0);
    assert_eq!(app.task_role().as_deref(), Some("reviewer"));
    assert_eq!(app.agent_names(), ["reviewer"]);
    // The shell runs what every pane runs.
    app.wait_until(
        "the shell",
        |app| matches!(&app.panes()[1].1, Held::Terminal(text) if text.contains("ready")),
    );
    assert!(!place.args.join(panes[1].0.to_string()).exists());
    assert_eq!(panes[2].1, Held::Browser);
    assert_eq!(app.pages.page(0).borrow().loads, ["http://localhost:3000/"]);
}

#[gpui::test]
fn the_layout_of_the_tasks_section_is_chosen_when_the_form_opens(cx: &mut TestAppContext) {
    let place = Place::new(&format!("[tasks]\nlayout = \"work\"\n{WORK}"));
    let mut app = place.open(cx);
    app.dispatch(NewTask);
    assert_eq!(app.form_layout().as_deref(), Some("work"));
}

#[gpui::test]
fn without_layouts_the_form_has_no_layout_and_tab_goes_to_the_role(cx: &mut TestAppContext) {
    let place = Place::new("");
    let mut app = place.open(cx);
    app.dispatch(NewTask);
    assert_eq!(app.form_layouts(), Vec::<String>::new());
    assert!(app.cx.debug_bounds("task-field-Layout").is_none());
    assert!(app.cx.debug_bounds("task-field-Role").is_some());
    // Name, the work, then the roles, as before.
    app.cx.simulate_input("かんばん");
    app.cx.simulate_keystrokes("tab tab right");
    assert_eq!(app.form_role(), None);
    app.cx.simulate_keystrokes("left");
    assert_eq!(app.form_role().as_deref(), Some("reviewer"));
    app.cx.simulate_keystrokes("enter");
    app.wait_until("the task's workspace", |app| app.workspace_count() == 2);
    // One pane, with the role's agent.
    assert_eq!(app.shape(), TreeShape::Pane(()));
    let pane = app.focused_pane();
    let (args, _) = place.claude_in(&mut app, pane);
    assert_eq!(
        args.last().map(String::as_str),
        Some("差分を読んで指摘する")
    );
}

#[gpui::test]
fn a_new_workspace_with_a_layout_asks_with_what_it_starts_then_opens_it(cx: &mut TestAppContext) {
    let place = Place::new(WORK);
    let mut app = place.open(cx);
    assert_eq!(menu_items::<OpenLayout>(cx), ["work"]);
    app.dispatch(OpenLayout("work".into()));
    app.wait_until("the question", |app| app.cx.has_pending_prompt());
    let (question, detail) = app.cx.pending_prompt().unwrap();
    assert!(question.contains("work"), "{question}");
    for shown in ["reviewer", "Claude Code", "shell", "http://localhost:3000/"] {
        assert!(detail.contains(shown), "{shown} in {detail}");
    }
    app.cx.simulate_prompt_answer("Open");
    app.pass_time();

    app.wait_until("the workspace", |app| app.workspace_count() == 2);
    assert_eq!(app.shape(), work_shape());
    let panes = app.panes();
    let (args, cwd) = place.claude_in(&mut app, panes[0].0);
    assert_eq!(
        args.last().map(String::as_str),
        Some("差分を読んで指摘する")
    );
    assert_eq!(cwd, place.repo);
    assert_eq!(app.agent_names(), ["reviewer"]);
    app.wait_until(
        "the shell",
        |app| matches!(&app.panes()[1].1, Held::Terminal(text) if text.contains("ready")),
    );
    assert_eq!(panes[2].1, Held::Browser);
}

#[gpui::test]
fn cancelling_the_question_opens_nothing(cx: &mut TestAppContext) {
    let place = Place::new(WORK);
    let mut app = place.open(cx);
    app.dispatch(OpenLayout("work".into()));
    app.wait_until("the question", |app| app.cx.has_pending_prompt());
    app.cx.simulate_prompt_answer("Cancel");
    app.pass_time();
    assert_eq!(app.workspace_count(), 1);
    assert_eq!(app.agent_names(), Vec::<String>::new());
}

#[gpui::test]
fn a_layout_with_a_role_that_is_not_there_is_in_the_bar_and_not_offered(cx: &mut TestAppContext) {
    let ghost = "[[layouts]]\nname = \"ghost\"\nrole = \"ghost\"\n";
    let place = Place::new(&format!("{WORK}{ghost}"));
    let mut app = place.open(cx);
    let messages = app.shown_messages();
    assert!(
        messages
            .iter()
            .any(|m| m == "layouts.ghost: the layout is left out: there is no role \"ghost\""),
        "{messages:?}"
    );
    assert_eq!(menu_items::<OpenLayout>(cx), ["work"]);
    app.dispatch(NewTask);
    assert_eq!(app.form_layouts(), ["work"]);
    // Asked for by its name, it opens nothing.
    app.cx.simulate_keystrokes("escape");
    app.dispatch(OpenLayout("ghost".into()));
    assert!(!app.cx.has_pending_prompt());
    assert_eq!(app.workspace_count(), 1);
}

#[gpui::test]
fn a_layout_with_a_command_is_in_the_bar_and_not_offered(cx: &mut TestAppContext) {
    let bad = "[[layouts]]\nname = \"bad\"\ncommand = \"touch owned\"\n";
    let place = Place::new(&format!("{WORK}{bad}"));
    let mut app = place.open(cx);
    let messages = app.shown_messages();
    assert!(
        messages
            .iter()
            .any(|m| m.starts_with("layouts.bad: the layout is left out: ")),
        "{messages:?}"
    );
    assert_eq!(menu_items::<OpenLayout>(cx), ["work"]);
    app.dispatch(NewTask);
    assert_eq!(app.form_layouts(), ["work"]);
}

#[gpui::test]
fn work_for_a_layout_without_a_role_is_refused_with_the_reason(cx: &mut TestAppContext) {
    let shells = "[[layouts]]\nname = \"shells\"\nsplit = \"right\"\n\
                  first = { shell = true }\nsecond = { shell = true }\n";
    let place = Place::new(shells);
    let mut app = place.open(cx);
    app.dispatch(NewTask);
    app.cx.simulate_input("かんばん");
    app.cx.simulate_keystrokes("tab");
    app.cx.simulate_input("列を足す");
    app.cx.simulate_keystrokes("tab right enter");
    app.pass_time();
    let error = app
        .window
        .update(&mut app.cx, |root, _, cx| {
            root.task_form().unwrap().read(cx).role_error(cx)
        })
        .unwrap();
    assert!(error.is_some_and(|error| error.contains("Work")));
    assert_eq!(app.workspace_count(), 1);
}
