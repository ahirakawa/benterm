//! Writing local issues down from anywhere in the window, and from
//! `issue.add` and `issue.list` of the socket, in real git repositories
//! without a remote in a temporary directory.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use benterm_ipc::{AddIssue, Client, ClientError, ErrorCode, IssueInfo, ListIssues, Method};
use benterm_task::{LocalIssues, local_issues_path, read_local_issues};
use benterm_terminal::PtyConfig;
use benterm_ui::issue_graph::IssueGroup;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, CaptureIssue, bind_keys, ipc, menu};
use gpui::{TestAppContext, VisualTestContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(10);

/// #1 is ready with a low priority, #2 is closed, #3 has a high
/// priority and waits for #1, #4 has no priority, and #5 is ready with
/// a high priority, made after #3.
const ONE: &str = r#"{
  "version": 1,
  "issues": [
    { "number": 1, "title": "Fix the build", "priority": "low", "created_at_ms": 100 },
    { "number": 2, "title": "Closed one", "state": "closed", "priority": "normal" },
    { "number": 3, "title": "Write the docs", "priority": "high", "blocked_by": [1],
      "created_at_ms": 300 },
    { "number": 4, "title": "Look at this", "created_at_ms": 400 },
    { "number": 5, "title": "Ship it", "priority": "high", "created_at_ms": 500 }
  ]
}"#;

/// #1 is ready with a normal priority, made between #1 and #3 of `ONE`.
const TWO: &str = r#"{
  "version": 1,
  "issues": [
    { "number": 1, "title": "Fix the script", "priority": "normal", "created_at_ms": 200 }
  ]
}"#;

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
    dir: tempfile::TempDir,
}

impl Place {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().canonicalize().unwrap().join(name)
    }

    /// A repository `name` with one commit, and `issues` as its issues
    /// file if any.
    fn repo(&self, name: &str, issues: Option<&str>) -> PathBuf {
        let path = self.path(name);
        std::fs::create_dir(&path).unwrap();
        git(&path, &["init", "-q", "-b", "main"]);
        std::fs::write(path.join("README.md"), "one\n").unwrap();
        git(&path, &["add", "README.md"]);
        git(&path, &["commit", "-q", "-m", "one"]);
        if let Some(issues) = issues {
            let file = local_issues_path(&path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, issues).unwrap();
        }
        path
    }

    /// A folder in no repository.
    fn folder(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        std::fs::create_dir(&path).unwrap();
        path
    }
}

fn issues(repository: &Path) -> LocalIssues {
    read_local_issues(repository).unwrap()
}

fn titles(repository: &Path) -> Vec<String> {
    match read_local_issues(repository) {
        Ok(issues) => issues.issues.into_iter().map(|issue| issue.title).collect(),
        Err(_) => Vec::new(),
    }
}

struct App {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    socket: PathBuf,
    _state: tempfile::TempDir,
}

impl App {
    /// Opens a window with `listed` in `[auto_issues]`, `more` put at
    /// the end of the settings, and the pane of its workspace in
    /// `workspace`.
    fn open(cx: &mut TestAppContext, listed: &[&Path], more: &str, workspace: &Path) -> Self {
        // The app takes a socket only in a folder of the user alone.
        let state = tempfile::Builder::new()
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir()
            .unwrap();
        let config = state.path().join("config");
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
        let file = config.join("config.toml");
        let settings = format!(
            "[auto_issues]\nrepositories = [{}]\n{more}",
            items.join(", ")
        );
        std::fs::write(&file, settings).unwrap();
        cx.executor().allow_parking();
        cx.update(|cx| {
            bind_keys(cx);
            menu::install(cx);
        });
        let mut pty = PtyConfig::command("/bin/sh", ["-c", "sleep 100"]);
        pty.cwd = Some(workspace.to_path_buf());
        let socket = state.path().join("benterm.sock");
        let start: ipc::StartTerminal = Rc::new(benterm_ui::StartedTerminal::spawn);
        let feed = ConfigFeed::watch(&file);
        let session = state.path().join("session.json");
        let window = cx
            .update(|cx| {
                ipc::open_session_window(pty, start, Some(socket.clone()), Some(session), feed, cx)
            })
            .unwrap();
        let cx = VisualTestContext::from_window(window.into(), cx);
        let mut app = Self {
            window,
            cx,
            socket,
            _state: state,
        };
        app.cx
            .simulate_resize(gpui::size(gpui::px(1400.), gpui::px(900.)));
        let count = listed.len();
        app.wait_until("the settings", |app| {
            app.window
                .read_with(&app.cx, |root, _| root.auto_repositories().len())
                .unwrap()
                == count
        });
        app
    }

    fn pass_time(&mut self) {
        self.cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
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
            self.pass_time();
            if let Ok(result) = answer.recv_timeout(Duration::from_millis(5)) {
                return result;
            }
            assert!(Instant::now() < deadline, "no answer before the timeout");
        }
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.pass_time();
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.pass_time();
    }

    fn open_together(&mut self) {
        self.window
            .update(&mut self.cx, |root, window, cx| {
                root.open_all_local_issues(window, cx)
            })
            .unwrap();
        self.wait_until("the issues", |app| {
            app.rows().iter().any(|(_, rows)| !rows.is_empty())
        });
    }

    /// The rows under each heading, by the name of the repository and
    /// the number.
    fn rows(&mut self) -> Vec<(IssueGroup, Vec<(String, u64)>)> {
        self.window
            .read_with(&self.cx, |root, cx| {
                let Some(view) = root.issue_graph_view() else {
                    return Vec::new();
                };
                view.read(cx)
                    .rows_together()
                    .into_iter()
                    .map(|(group, rows)| {
                        let rows = rows.into_iter().map(|(root, number)| (name(&root), number));
                        (group, rows.collect())
                    })
                    .collect()
            })
            .unwrap()
    }

    fn rows_of(&mut self, group: IssueGroup) -> Vec<(String, u64)> {
        let rows = self.rows();
        let found = rows.into_iter().find(|(of, _)| *of == group);
        found.map(|(_, rows)| rows).unwrap_or_default()
    }

    fn capture_open(&mut self) -> bool {
        self.window
            .read_with(&self.cx, |root, _| root.issue_capture().is_some())
            .unwrap()
    }

    /// What the line has: its text, its repository, the repositories to
    /// choose from, what it says of the last save, and its error.
    fn capture(&mut self) -> Capture {
        self.window
            .read_with(&self.cx, |root, cx| {
                let capture = root.issue_capture().expect("the line is open");
                let capture = capture.read(cx);
                Capture {
                    text: capture.text(cx),
                    repository: capture.repository().map(name),
                    repositories: capture.repositories().iter().map(|r| name(r)).collect(),
                    notice: capture.notice(),
                    error: capture.error(),
                }
            })
            .unwrap()
    }

    fn click(&mut self, selector: &'static str) {
        self.window
            .update(&mut self.cx, |_, window, _| window.refresh())
            .unwrap();
        self.cx.run_until_parked();
        let bounds = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is not drawn"));
        self.cx
            .simulate_click(bounds.center(), gpui::Modifiers::none());
        self.pass_time();
    }

    fn open_capture(&mut self) {
        self.keys("cmd-alt-i");
        assert!(self.capture_open());
        self.wait_until("the repositories", |app| {
            !app.capture().repositories.is_empty()
        });
    }
}

#[derive(Debug)]
struct Capture {
    text: String,
    repository: Option<String>,
    repositories: Vec<String>,
    notice: Option<String>,
    error: Option<String>,
}

fn name(path: &Path) -> String {
    path.file_name().unwrap().to_string_lossy().into_owned()
}

fn row(name: &str, number: u64) -> (String, u64) {
    (name.to_owned(), number)
}

fn rows_of(listed: &[IssueInfo]) -> Vec<(String, u64)> {
    listed
        .iter()
        .map(|issue| (name(Path::new(&issue.repository)), issue.number))
        .collect()
}

#[gpui::test]
fn the_key_opens_a_line_that_saves_a_title_and_stays_open(cx: &mut TestAppContext) {
    let place = Place::new();
    let one = place.repo("one", Some(ONE));
    let two = place.repo("two", None);
    std::fs::create_dir(two.join("src")).unwrap();
    let mut app = App::open(cx, &[&one], "", &two.join("src"));

    app.open_capture();
    let capture = app.capture();
    // The repository of the pane first, among those of the settings and
    // of the workspaces.
    assert_eq!(capture.repository.as_deref(), Some("two"));
    assert_eq!(capture.repositories, ["one", "two"]);

    app.type_text("Scroll jumps");
    app.keys("enter");
    app.wait_until("the issue", |_| titles(&two) == ["Scroll jumps"]);
    assert!(app.capture_open());
    let capture = app.capture();
    assert_eq!(capture.text, "");
    assert!(capture.notice.unwrap().contains("#1"));

    // And the next one, without opening it again.
    app.type_text("Tab bar flickers");
    app.keys("enter");
    app.wait_until("the second issue", |_| titles(&two).len() == 2);
    assert_eq!(titles(&two), ["Scroll jumps", "Tab bar flickers"]);
    let made = issues(&two);
    assert!(made.issues.iter().all(|issue| issue.priority.is_none()));
    assert!(made.issues.iter().all(|issue| issue.description.is_none()));

    app.keys("escape");
    assert!(!app.capture_open());
}

#[gpui::test]
fn the_repository_is_changed_in_the_line(cx: &mut TestAppContext) {
    let place = Place::new();
    let one = place.repo("one", Some(ONE));
    let two = place.repo("two", None);
    let mut app = App::open(cx, &[&one], "", &two);

    app.open_capture();
    assert_eq!(app.capture().repository.as_deref(), Some("two"));
    app.keys("up");
    assert_eq!(app.capture().repository.as_deref(), Some("one"));
    // A click chooses too, and the line keeps the keyboard.
    app.click("issue-capture-repository-1");
    assert_eq!(app.capture().repository.as_deref(), Some("two"));
    app.click("issue-capture-repository-0");
    assert_eq!(app.capture().repository.as_deref(), Some("one"));
    app.type_text("Into one");
    app.keys("enter");
    app.wait_until("the issue", |_| titles(&one).len() == 6);
    assert_eq!(titles(&one)[5], "Into one");
    assert!(titles(&two).is_empty());
}

#[gpui::test]
fn without_a_repository_nothing_is_saved_until_one_is_chosen(cx: &mut TestAppContext) {
    let place = Place::new();
    let one = place.repo("one", Some(ONE));
    let elsewhere = place.folder("elsewhere");
    let mut app = App::open(cx, &[&one], "", &elsewhere);

    app.open_capture();
    assert_eq!(app.capture().repository, None);
    app.type_text("Somewhere");
    app.keys("enter");
    let capture = app.capture();
    assert!(capture.error.unwrap().contains("リポジトリ"));
    assert_eq!(capture.text, "Somewhere");
    assert_eq!(titles(&one).len(), 5);

    app.keys("down");
    assert_eq!(app.capture().repository.as_deref(), Some("one"));
    app.keys("enter");
    app.wait_until("the issue", |_| titles(&one).len() == 6);
}

#[gpui::test]
fn an_empty_title_is_not_saved(cx: &mut TestAppContext) {
    let place = Place::new();
    let one = place.repo("one", None);
    let mut app = App::open(cx, &[&one], "", &one);

    app.open_capture();
    app.type_text("   ");
    app.keys("enter");
    assert!(app.capture().error.unwrap().contains("タイトル"));
    assert!(titles(&one).is_empty());
}

#[gpui::test]
fn the_key_is_changed_with_the_keys_of_the_settings(cx: &mut TestAppContext) {
    let place = Place::new();
    let one = place.repo("one", None);
    let keys = "[keys]\n\"cmd-alt-j\" = \"Main View: Capture Issue\"\n";
    let mut app = App::open(cx, &[&one], keys, &one);

    app.keys("cmd-alt-j");
    assert!(app.capture_open());
}

#[gpui::test]
fn the_command_opens_the_line_too(cx: &mut TestAppContext) {
    let place = Place::new();
    let one = place.repo("one", None);
    let mut app = App::open(cx, &[&one], "", &one);

    app.window
        .update(&mut app.cx, |_, window, cx| {
            window.dispatch_action(Box::new(CaptureIssue), cx)
        })
        .unwrap();
    app.pass_time();
    assert!(app.capture_open());
}

#[gpui::test]
fn an_issue_written_down_is_in_the_inbox_without_a_priority_or_a_mark(cx: &mut TestAppContext) {
    let place = Place::new();
    let one = place.repo("one", Some(ONE));
    let mut app = App::open(cx, &[&one], "", &one);
    app.open_together();
    assert_eq!(app.rows_of(IssueGroup::Inbox), [row("one", 4)]);

    let added = app
        .call(AddIssue {
            repository: one.to_str().unwrap().to_owned(),
            title: "From the socket".into(),
            body: Some("With a body.".into()),
            caller: None,
        })
        .unwrap();
    assert_eq!(added.number, 6);
    assert_eq!(added.repository, one.to_str().unwrap());

    let made = issues(&one);
    let made = made.issue(6).unwrap();
    assert_eq!(made.priority, None);
    assert_eq!(made.description.as_deref(), Some("With a body."));
    // On the tab within the time it reads the file again.
    app.wait_until("the issue on the tab", |app| {
        app.rows_of(IssueGroup::Inbox).len() == 2
    });
    assert_eq!(
        app.rows_of(IssueGroup::Inbox),
        [row("one", 4), row("one", 6)]
    );
    let marks = app
        .window
        .read_with(&app.cx, |root, cx| {
            root.issue_graph_view().unwrap().read(cx).marks(6)
        })
        .unwrap();
    assert!(marks.is_empty());
}

#[gpui::test]
fn an_issue_is_written_in_the_main_checkout_and_not_in_a_worktree(cx: &mut TestAppContext) {
    let place = Place::new();
    let one = place.repo("one", None);
    let tree = place.path("tree");
    git(
        &one,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "work",
            tree.to_str().unwrap(),
        ],
    );
    let mut app = App::open(cx, &[&one], "", &one);

    let added = app
        .call(AddIssue {
            repository: tree.join(".").to_str().unwrap().to_owned(),
            title: "From a worker".into(),
            body: None,
            caller: None,
        })
        .unwrap();
    assert_eq!(added.number, 1);
    assert_eq!(added.repository, one.to_str().unwrap());
    assert_eq!(titles(&one), ["From a worker"]);
    assert!(!local_issues_path(&tree).exists());
}

#[gpui::test]
fn a_title_the_form_would_refuse_is_refused(cx: &mut TestAppContext) {
    let place = Place::new();
    let one = place.repo("one", None);
    let elsewhere = place.folder("elsewhere");
    let mut app = App::open(cx, &[&one], "", &one);
    let add = |repository: &Path, title: &str| AddIssue {
        repository: repository.to_str().unwrap().to_owned(),
        title: title.to_owned(),
        body: None,
        caller: None,
    };

    for request in [
        add(&one, "  "),
        add(&one, "two\nlines"),
        add(&one, &"a".repeat(benterm_task::CAPTURED_TITLE_LIMIT + 1)),
        add(&elsewhere, "Fix"),
        add(Path::new("relative"), "Fix"),
    ] {
        let error = app.call(request.clone()).unwrap_err();
        match error {
            ClientError::Api(error) => {
                assert_eq!(error.code, ErrorCode::InvalidParams, "{request:?}");
                assert!(error.message.is_ascii(), "{}", error.message);
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(titles(&one).is_empty());
}

#[gpui::test]
fn the_ready_issues_are_listed_in_the_order_of_the_tab(cx: &mut TestAppContext) {
    let place = Place::new();
    let one = place.repo("one", Some(ONE));
    let two = place.repo("two", Some(TWO));
    let mut app = App::open(cx, &[&one], "", &two);
    app.open_together();

    let ready = app
        .call(ListIssues {
            repository: None,
            ready: true,
            caller: None,
        })
        .unwrap()
        .issues;
    let shown = app.rows_of(IssueGroup::Ready);
    assert_eq!(shown, [row("one", 5), row("two", 1), row("one", 1)]);
    assert_eq!(rows_of(&ready), shown);
    assert!(ready.iter().all(|issue| issue.heading == "Ready"));
    assert_eq!(ready[0].priority.as_deref(), Some("high"));

    // Every open issue, under its heading in the order of the tab, and
    // none of Done.
    let open = app.call(ListIssues::default()).unwrap().issues;
    let shown: Vec<(String, u64)> = app
        .rows()
        .into_iter()
        .filter(|(group, _)| *group != IssueGroup::Done)
        .flat_map(|(_, rows)| rows)
        .collect();
    assert_eq!(rows_of(&open), shown);
    assert_eq!(
        shown,
        [
            row("one", 4),
            row("one", 5),
            row("two", 1),
            row("one", 1),
            row("one", 3)
        ]
    );
    assert_eq!(open[0].heading, "Inbox");
    assert_eq!(open[4].heading, "Not ready");
    assert_eq!(open[4].blocked_by, [1]);
}

#[gpui::test]
fn a_repository_is_listed_alone_when_it_is_given(cx: &mut TestAppContext) {
    let place = Place::new();
    let one = place.repo("one", Some(ONE));
    let two = place.repo("two", Some(TWO));
    let empty = place.repo("empty", None);
    let mut app = App::open(cx, &[&one], "", &two);

    let listed = app
        .call(ListIssues {
            repository: Some(two.join(".").to_str().unwrap().to_owned()),
            ready: false,
            caller: None,
        })
        .unwrap()
        .issues;
    assert_eq!(rows_of(&listed), [row("two", 1)]);
    assert_eq!(listed[0].repository, two.to_str().unwrap());

    // A repository without the file has no issues.
    let listed = app
        .call(ListIssues {
            repository: Some(empty.to_str().unwrap().to_owned()),
            ready: false,
            caller: None,
        })
        .unwrap()
        .issues;
    assert!(listed.is_empty());

    let elsewhere = place.folder("elsewhere");
    let error = app
        .call(ListIssues {
            repository: Some(elsewhere.to_str().unwrap().to_owned()),
            ready: false,
            caller: None,
        })
        .unwrap_err();
    assert!(matches!(error, ClientError::Api(error) if error.code == ErrorCode::InvalidParams));
}

#[gpui::test]
fn the_key_runs_nothing_else(cx: &mut TestAppContext) {
    let place = Place::new();
    let one = place.repo("one", None);
    let mut app = App::open(cx, &[&one], "", &one);

    let keys = app.call(benterm_ipc::ListKeys {}).unwrap().keys;
    let ours: Vec<_> = keys
        .iter()
        .filter(|key| key.command == "Main View: Capture Issue")
        .collect();
    assert_eq!(ours.len(), 1, "{keys:?}");
    let others: Vec<_> = keys
        .iter()
        .filter(|key| key.key == ours[0].key && key.command != ours[0].command)
        .collect();
    assert!(others.is_empty(), "{others:?}");
}

#[gpui::test]
fn the_list_says_the_issue_of_github_an_issue_is_linked_to(cx: &mut TestAppContext) {
    let place = Place::new();
    let one = place.repo(
        "one",
        Some(
            r#"{"version": 1, "issues": [
                {"number": 1, "title": "Linked", "github": {"repository": "octo/app", "number": 12}},
                {"number": 2, "title": "Alone"}
            ]}"#,
        ),
    );
    let mut app = App::open(cx, &[&one], "", &one);
    let listed = app
        .call(ListIssues {
            repository: Some(one.to_str().unwrap().to_owned()),
            ready: false,
            caller: None,
        })
        .unwrap()
        .issues;
    let linked = listed.iter().find(|issue| issue.number == 1).unwrap();
    let github = linked.github.as_ref().unwrap();
    assert_eq!(
        (github.repository.as_str(), github.number),
        ("octo/app", 12)
    );
    let alone = listed.iter().find(|issue| issue.number == 2).unwrap();
    assert_eq!(alone.github, None);
}
