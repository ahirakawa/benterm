//! The Issues tab over the local issues of several repositories at once:
//! those of `[auto_issues]` and those of the open workspaces, in real git
//! repositories without a remote in a temporary directory.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

use benterm_task::{LocalIssueState, LocalIssues, Mark, local_issues_path, read_local_issues};
use benterm_terminal::PtyConfig;
use benterm_ui::issue_graph::IssueGroup;
use benterm_ui::issue_graph_view::IssueGraphEvent;
use benterm_ui::local_issues::LOCAL_POLL_INTERVAL;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, TaskFormValues, bind_keys, open_terminal_window};
use gpui::{Modifiers, TestAppContext, VisualTestContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(10);

/// #1 is open and ready with a low priority, #2 is closed, and #3 has a
/// high priority, made after #1 and changed before it.
const ONE: &str = r#"{
  "version": 1,
  "issues": [
    { "number": 1, "title": "Fix the build", "priority": "low",
      "description": "The window freezes", "created_at_ms": 100, "updated_at_ms": 900 },
    { "number": 2, "title": "Closed one", "state": "closed", "priority": "normal" },
    { "number": 3, "title": "Write the docs", "priority": "high",
      "created_at_ms": 300, "updated_at_ms": 300 }
  ]
}"#;

/// #1 has the number of an issue of `ONE`, a normal priority, and was
/// made between the two of `ONE`.
const TWO: &str = r#"{
  "version": 1,
  "issues": [
    { "number": 1, "title": "Fix the BUILD script", "priority": "normal",
      "created_at_ms": 200, "updated_at_ms": 500 }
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

/// Repositories with one commit and no remote, side by side.
struct Repos {
    dir: tempfile::TempDir,
}

impl Repos {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().canonicalize().unwrap().join(name)
    }

    /// A repository `name`, with `issues` as its issues file if any.
    fn repo(&self, name: &str, issues: Option<&str>) -> PathBuf {
        let path = self.path(name);
        std::fs::create_dir(&path).unwrap();
        git(&path, &["init", "-q", "-b", "main"]);
        std::fs::write(path.join("README.md"), "one\n").unwrap();
        git(&path, &["add", "README.md"]);
        git(&path, &["commit", "-q", "-m", "one"]);
        if let Some(issues) = issues {
            write(&path, issues);
        }
        path
    }
}

fn write(repository: &Path, issues: &str) {
    let file = local_issues_path(repository);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, issues).unwrap();
}

fn issues(repository: &Path) -> LocalIssues {
    read_local_issues(repository).unwrap()
}

struct App {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    _config: tempfile::TempDir,
}

impl App {
    /// Opens a window with `listed` in `[auto_issues]`, and the pane of
    /// its workspace in `workspace`.
    fn open(cx: &mut TestAppContext, listed: &[&Path], workspace: &Path) -> Self {
        let config = tempfile::tempdir().unwrap();
        let roles = config.path().join("roles");
        std::fs::create_dir(&roles).unwrap();
        std::fs::write(
            roles.join("worker.toml"),
            "name = \"worker\"\nagent = \"claude\"\nprompt = \"p\"\n",
        )
        .unwrap();
        let items: Vec<String> = listed
            .iter()
            .map(|path| format!("{{ path = {path:?}, role = \"worker\" }}"))
            .collect();
        let file = config.path().join("config.toml");
        let settings = format!("[auto_issues]\nrepositories = [{}]\n", items.join(", "));
        std::fs::write(&file, settings).unwrap();
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let mut pty = PtyConfig::command("/bin/sh", ["-c", "sleep 100"]);
        pty.cwd = Some(workspace.to_path_buf());
        let feed = ConfigFeed::watch(&file);
        let window = cx.update(|cx| open_terminal_window(pty, feed, cx)).unwrap();
        let cx = VisualTestContext::from_window(window.into(), cx);
        let mut app = Self {
            window,
            cx,
            _config: config,
        };
        // Wide enough for the details beside the list.
        app.cx
            .simulate_resize(gpui::size(gpui::px(1400.), gpui::px(900.)));
        app.wait_until("the settings", |app| {
            app.window
                .read_with(&app.cx, |root, _| root.auto_repositories().len())
                .unwrap()
                > 0
        });
        app
    }

    /// Opens the local issues of every repository on the Issues tab.
    fn open_together(&mut self) {
        self.window
            .update(&mut self.cx, |root, window, cx| {
                root.open_all_local_issues(window, cx)
            })
            .unwrap();
        self.wait_until("the issues", |app| !app.rows().is_empty());
    }

    /// The rows under each heading, by the name of the repository and
    /// the number, also those under a closed heading.
    fn rows(&mut self) -> Vec<(IssueGroup, Vec<(String, u64)>)> {
        self.window
            .read_with(&self.cx, |root, cx| {
                let Some(view) = root.issue_graph_view() else {
                    return Vec::new();
                };
                let rows = view.read(cx).rows_together();
                rows.into_iter()
                    .map(|(group, rows)| {
                        let rows = rows.into_iter().map(|(root, number)| {
                            let name = root.file_name().unwrap().to_string_lossy();
                            (name.into_owned(), number)
                        });
                        (group, rows.collect())
                    })
                    .collect()
            })
            .unwrap()
    }

    /// The rows of the heading `group`.
    fn rows_of(&mut self, group: IssueGroup) -> Vec<(String, u64)> {
        let rows = self.rows();
        let found = rows.into_iter().find(|(of, _)| *of == group);
        found.map(|(_, rows)| rows).unwrap_or_default()
    }

    /// Every row from the top, under every heading.
    fn all_rows(&mut self) -> Vec<(String, u64)> {
        self.rows().into_iter().flat_map(|(_, rows)| rows).collect()
    }

    /// The repository and the number of the selected issue.
    fn selected(&mut self) -> Option<(String, u64)> {
        self.window
            .read_with(&self.cx, |root, cx| {
                let view = root.issue_graph_view()?.read(cx);
                let root = view.selected_repository()?;
                let name = root.file_name()?.to_string_lossy().into_owned();
                Some((name, view.selected_node()?))
            })
            .unwrap()
    }

    fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.cx.run_until_parked();
            if done(self) {
                break;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
        self.redraw();
    }

    fn redraw(&mut self) {
        self.window
            .update(&mut self.cx, |_, window, _| window.refresh())
            .unwrap();
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, selector: &str) -> bool {
        self.redraw();
        let selector: &'static str = selector.to_owned().leak();
        self.cx.debug_bounds(selector).is_some()
    }

    fn click(&mut self, selector: &str) {
        self.redraw();
        let selector: &'static str = selector.to_owned().leak();
        let bounds = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is not drawn"));
        self.cx.simulate_click(bounds.center(), Modifiers::none());
        self.cx.run_until_parked();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn asked_tasks(&mut self) -> Rc<RefCell<Vec<TaskFormValues>>> {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let seen = asked.clone();
        self.window
            .update(&mut self.cx, |root, _, cx| {
                let view = root.issue_graph_view().unwrap();
                cx.subscribe(&view, move |_, _, event: &IssueGraphEvent, _| {
                    if let IssueGraphEvent::NewTask(values) = event {
                        seen.borrow_mut().push(values.clone());
                    }
                })
                .detach();
            })
            .unwrap();
        asked
    }

    /// The title the form for a local issue holds, while it is open.
    fn form_title(&mut self) -> Option<String> {
        self.window
            .read_with(&self.cx, |root, cx| {
                let form = root.issue_graph_view()?.read(cx).issue_form()?;
                Some(form.read(cx).title(cx))
            })
            .unwrap()
    }

    /// The title of the issue the user is asked to mark, once asked.
    fn asked_to_mark(&mut self) -> String {
        let asked = |app: &mut Self| {
            app.window
                .read_with(&app.cx, |root, cx| {
                    let form = root.issue_graph_view()?.read(cx).mark_form()?;
                    let form = form.read(cx);
                    form.in_git()?.clone().unwrap();
                    Some(form.issue().title.clone())
                })
                .unwrap()
        };
        self.wait_until("the question", |app| asked(app).is_some());
        asked(self).unwrap()
    }

    /// The marks that hold of the issue `number` of the repository of the
    /// selected issue.
    fn marks(&mut self, number: u64) -> Vec<Mark> {
        self.window
            .read_with(&self.cx, |root, cx| {
                root.issue_graph_view().unwrap().read(cx).marks(number)
            })
            .unwrap()
    }
}

fn row(name: &str, number: u64) -> (String, u64) {
    (name.to_owned(), number)
}

#[gpui::test]
fn the_issues_of_the_settings_and_of_the_workspace_are_listed_each_with_its_repository(
    cx: &mut TestAppContext,
) {
    let repos = Repos::new();
    let one = repos.repo("one", Some(ONE));
    let two = repos.repo("two", Some(TWO));
    // The workspace is in `two`, which the settings list too.
    std::fs::create_dir(two.join("src")).unwrap();
    let mut app = App::open(cx, &[&one, &two], &two.join("src"));
    app.open_together();

    // `two` once, and both of the issues #1.
    assert_eq!(
        app.rows_of(IssueGroup::Ready),
        [row("one", 3), row("two", 1), row("one", 1)]
    );
    assert_eq!(app.rows_of(IssueGroup::Done), [row("one", 2)]);
    for selector in [
        "issue-row-one#1",
        "issue-row-two#1",
        "issue-row-repository-one#1:one",
        "issue-row-repository-two#1:two",
    ] {
        assert!(app.drawn(selector), "{selector}");
    }
    // The graph is for one repository alone.
    assert!(!app.drawn("issue-graph-mode-graph"));
    // Done is closed at first, and opens.
    assert!(app.drawn("issue-group-Done"));
    assert!(!app.drawn("issue-row-one#2"));
    app.click("issue-group-toggle-Done");
    assert!(app.drawn("issue-row-one#2"));
    app.click("issue-group-toggle-Done");
    assert!(!app.drawn("issue-row-one#2"));

    // The tab for one repository, and the issues of GitHub, are still
    // there.
    let one_alone = one.clone();
    app.window
        .update(&mut app.cx, |root, window, cx| {
            root.open_local_issues_in(one_alone, window, cx)
        })
        .unwrap();
    app.wait_until("one repository", |app| app.drawn("issue-row-3"));
    assert!(app.drawn("issue-graph-mode-graph"));
    assert!(app.rows().is_empty());
}

#[gpui::test]
fn a_repository_without_a_folder_or_a_readable_file_is_said_in_a_line(cx: &mut TestAppContext) {
    let repos = Repos::new();
    let one = repos.repo("one", Some(ONE));
    let broken = repos.repo("broken", Some("{ not json"));
    let gone = repos.path("gone");
    // The repository of the workspace is not in the settings.
    let three = repos.repo("three", Some(TWO));
    let mut app = App::open(cx, &[&one, &broken, &gone], &three);
    app.open_together();

    assert_eq!(
        app.all_rows(),
        [row("one", 3), row("three", 1), row("one", 1), row("one", 2)]
    );
    assert!(app.drawn("issue-repository-problem-broken"));
    assert!(app.drawn("issue-repository-problem-gone"));
    assert!(!app.drawn("issue-repository-problem-one"));
    assert!(!app.drawn("issue-repository-problem-three"));

    // Mended, it is read again with the others.
    write(&broken, TWO);
    app.cx.executor().advance_clock(LOCAL_POLL_INTERVAL);
    app.wait_until("the mended file", |app| {
        app.all_rows().contains(&row("broken", 1))
    });
    assert!(!app.drawn("issue-repository-problem-broken"));
    assert!(app.drawn("issue-repository-problem-gone"));
}

#[gpui::test]
fn the_search_the_filters_and_the_order_choose_the_rows_and_their_order(cx: &mut TestAppContext) {
    let repos = Repos::new();
    let one = repos.repo("one", Some(ONE));
    let two = repos.repo("two", Some(TWO));
    let mut app = App::open(cx, &[&one, &two], &one);
    app.open_together();

    // The search looks into the titles and the descriptions.
    app.click("issue-search");
    app.cx.simulate_input("build");
    app.wait_until("the search", |app| {
        app.rows_of(IssueGroup::Ready).len() == 2
    });
    assert_eq!(
        app.rows_of(IssueGroup::Ready),
        [row("two", 1), row("one", 1)]
    );
    app.cx.simulate_input(" freezes");
    app.wait_until("the second word", |app| {
        app.rows_of(IssueGroup::Ready).len() == 1
    });
    assert_eq!(app.all_rows(), [row("one", 1)]);
    app.cx.simulate_input(" nothing");
    app.wait_until("no row", |app| app.all_rows().is_empty());
    assert!(app.drawn("issue-list-no-match"));
    app.click("issue-filter-clear");
    assert_eq!(app.all_rows().len(), 4);

    // The filters of the repositories and of the priorities.
    app.click("issue-filter-repository-two");
    assert_eq!(app.all_rows(), [row("two", 1)]);
    app.click("issue-filter-repository-one");
    assert_eq!(app.all_rows().len(), 4);
    app.click("issue-filter-repository-two");
    assert_eq!(
        app.rows_of(IssueGroup::Ready),
        [row("one", 3), row("one", 1)]
    );
    app.click("issue-filter-repository-one");
    assert_eq!(app.all_rows().len(), 4);
    app.click("issue-filter-priority-High");
    app.click("issue-filter-priority-Normal");
    assert_eq!(
        app.all_rows(),
        [row("one", 3), row("two", 1), row("one", 2)]
    );
    app.click("issue-filter-priority-High");
    assert_eq!(app.all_rows(), [row("two", 1), row("one", 2)]);
    app.click("issue-filter-clear");

    // The orders.
    assert_eq!(
        app.rows_of(IssueGroup::Ready),
        [row("one", 3), row("two", 1), row("one", 1)]
    );
    app.click("issue-order-created");
    assert_eq!(
        app.rows_of(IssueGroup::Ready),
        [row("one", 3), row("two", 1), row("one", 1)]
    );
    app.click("issue-order-updated");
    assert_eq!(
        app.rows_of(IssueGroup::Ready),
        [row("one", 1), row("two", 1), row("one", 3)]
    );
    app.click("issue-order-rank");
    assert_eq!(
        app.rows_of(IssueGroup::Ready),
        [row("one", 3), row("two", 1), row("one", 1)]
    );
}

#[gpui::test]
fn the_details_act_on_the_repository_of_the_selected_row(cx: &mut TestAppContext) {
    let repos = Repos::new();
    let one = repos.repo("one", Some(ONE));
    let two = repos.repo("two", Some(TWO));
    let mut app = App::open(cx, &[&one, &two], &one);
    app.open_together();
    let asked = app.asked_tasks();

    app.click("issue-row-two#1");
    assert_eq!(app.selected(), Some(row("two", 1)));
    assert!(app.drawn("issue-graph-detail-repository:two"));

    // The arrows go across the repositories.
    app.keys("up");
    assert_eq!(app.selected(), Some(row("one", 3)));
    app.keys("down down");
    assert_eq!(app.selected(), Some(row("one", 1)));

    // A task for the issue #1 of `two`, from the button of its row while
    // another row is selected.
    app.click("issue-row-action-two#1");
    {
        let asked = asked.borrow();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].repository, two.to_str().unwrap());
        assert_eq!(asked[0].branch, "local-issue-1");
        assert_eq!(asked[0].name, "Fix the BUILD script");
    }
    assert_eq!(app.selected(), Some(row("two", 1)));
    app.keys("escape");

    // Edit opens on the issue of the selected row.
    app.click("issue-row-two#1");
    app.keys("e");
    assert_eq!(app.form_title().as_deref(), Some("Fix the BUILD script"));
    app.keys("escape");
    app.click("issue-row-one#1");
    app.keys("e");
    assert_eq!(app.form_title().as_deref(), Some("Fix the build"));
    app.keys("escape");

    // The priority and Close change the file of its repository alone.
    app.click("issue-row-two#1");
    app.keys("1");
    app.wait_until("the priority", |_| {
        issues(&two).issue(1).unwrap().priority == Some(benterm_task::LocalIssuePriority::High)
    });
    app.keys("c");
    app.wait_until("the closed issue", |_| {
        issues(&two).issue(1).unwrap().state == LocalIssueState::Closed
    });
    let of_one = issues(&one);
    let of_one = of_one.issue(1).unwrap();
    assert_eq!(of_one.state, LocalIssueState::Open);
    assert_eq!(of_one.priority, Some(benterm_task::LocalIssuePriority::Low));
    app.wait_until("the closed row", |app| {
        app.rows_of(IssueGroup::Done).contains(&row("two", 1))
    });

    // The marks are of the selected row's repository.
    app.click("issue-row-one#1");
    app.keys("m enter");
    assert_eq!(app.asked_to_mark(), "Fix the build");
    app.keys("cmd-enter");
    app.wait_until("the mark", |app| app.marks(1) == [Mark::Plan]);
    app.click("issue-group-toggle-Done");
    app.click("issue-row-two#1");
    assert_eq!(app.selected(), Some(row("two", 1)));
    assert_eq!(app.marks(1), []);
}
