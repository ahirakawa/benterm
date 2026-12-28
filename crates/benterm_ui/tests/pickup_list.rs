//! The list of the marked issues: what is read of real files in real git
//! repositories, and where a window shows it.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

use benterm_config::{AutoRepository, ConfigEvent, load_file};
use benterm_task::{
    Closed, IssueOrigin, IssueSource, Mark, MarkStore, PickupMode, PullRequestLink, Recorded,
    TaskStore, Worktree, read_local_issues,
};
use benterm_terminal::PtyConfig;
use benterm_ui::local_issues::LOCAL_POLL_INTERVAL;
use benterm_ui::pickup_list::{PickupList, read};
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, MainView, StartedTerminal, bind_keys, ipc};
use gpui::{Modifiers, TestAppContext, VisualTestContext, WindowHandle};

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
    assert!(output.status.success(), "git {args:?}: {output:?}");
}

fn write_issues(checkout: &Path, issues: &str) {
    std::fs::create_dir_all(checkout.join(".benterm")).unwrap();
    std::fs::write(
        checkout.join(".benterm/issues.json"),
        format!(r#"{{"version": 1, "issues": [{issues}]}}"#),
    )
    .unwrap();
}

struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
    marks: MarkStore,
    tasks: TaskStore,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("config/roles")).unwrap();
        std::fs::write(
            root.join("config/roles/worker.toml"),
            "name = \"worker\"\nagent = \"claude\"\nprompt = \"p\"\n",
        )
        .unwrap();
        Self {
            _dir: dir,
            marks: MarkStore::open(Some(&root.join("state/issue-marks.json"))),
            tasks: TaskStore::open(Some(&root.join("state/tasks.json"))),
            root,
        }
    }

    fn repository(&self, name: &str, issues: &str) -> PathBuf {
        let path = self.root.join(name);
        std::fs::create_dir(&path).unwrap();
        git(&path, &["init", "-q", "-b", "main"]);
        write_issues(&path, issues);
        path
    }

    /// Marks an issue as the file says it now, later than every one
    /// marked before.
    fn mark(&self, repository: &Path, number: u64, marks: &[Mark]) {
        std::thread::sleep(Duration::from_millis(2));
        let issues = read_local_issues(repository).unwrap();
        let issue = issues.issue(number).unwrap();
        self.marks.set(repository, issue, marks).unwrap();
    }

    /// A task of the issue `number` of `source`.
    fn task(&self, repository: &Path, source: IssueSource, number: u64) -> u64 {
        let recorded = Recorded {
            name: format!("t{number}"),
            repository: repository.to_owned(),
            base_branch: "main".into(),
            base_commit: "0".repeat(40),
            branch: format!("b{number}"),
            worktree: self.root.join("trees").join(number.to_string()),
            role: None,
            issue: Some(IssueOrigin { source, number }),
            batch: None,
        };
        self.tasks.add(recorded).unwrap().id
    }

    fn read(&self, repositories: &[(&Path, bool)]) -> PickupList {
        let repositories: Vec<AutoRepository> = repositories
            .iter()
            .map(|(path, without_approval)| AutoRepository {
                path: path.to_path_buf(),
                without_approval: *without_approval,
                role: "worker".into(),
                heavy_role: "worker".into(),
                checks: Vec::new(),
                allow_codex_worker: false,
                allow_antigravity_worker: false,
            })
            .collect();
        read(&repositories, &self.marks, &self.tasks)
    }

    /// Saves the settings with `repositories` listed and `rest` before.
    fn save(&self, rest: &str, repositories: &[&Path]) {
        let items: Vec<String> = repositories
            .iter()
            .map(|path| format!("{{ path = {path:?}, role = \"worker\" }}"))
            .collect();
        let text = format!(
            "{rest}\n[auto_issues]\nrepositories = [{}]\n",
            items.join(", ")
        );
        std::fs::write(self.config(), text).unwrap();
    }

    fn config(&self) -> PathBuf {
        self.root.join("config/config.toml")
    }

    fn open(&self, cx: &mut TestAppContext) -> App {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
        let pty = PtyConfig::command("/bin/sh", ["-c", "sleep 100"]);
        let feed = ConfigFeed::watch(&self.config());
        let session = Some(self.root.join("state/session.json"));
        let window = cx
            .update(|cx| ipc::open_session_window(pty, start, None, session, feed, cx))
            .unwrap();
        let cx = VisualTestContext::from_window(window.into(), cx);
        App { window, cx }
    }
}

struct App {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
}

impl App {
    fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.cx.run_until_parked();
            if done(self) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The names of the repositories and the numbers of the rows; nothing
    /// when there is no list.
    fn listed(&mut self) -> Option<Vec<(String, u64)>> {
        self.window
            .read_with(&self.cx, |root, _| root.pickup_list().map(numbers))
            .unwrap()
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.window
            .update(&mut self.cx, |_, window, _| window.refresh())
            .unwrap();
        self.cx.run_until_parked();
        self.cx.debug_bounds(selector).is_some()
    }

    fn show(&mut self, view: MainView) {
        self.window
            .update(&mut self.cx, |root, window, cx| {
                root.show_view(view, window, cx)
            })
            .unwrap();
        self.cx.run_until_parked();
    }

    /// The view shown, and the issue selected on the Issues tab.
    fn issue_shown(&mut self) -> (MainView, Option<u64>) {
        self.window
            .read_with(&self.cx, |root, cx| {
                let selected = root
                    .issue_graph_view()
                    .and_then(|view| view.read(cx).selected_node());
                (root.main_view(), selected)
            })
            .unwrap()
    }
}

fn numbers(list: &PickupList) -> Vec<(String, u64)> {
    let name = |path: &Path| path.file_name().unwrap().to_str().unwrap().to_owned();
    let rows = list.rows.iter();
    rows.map(|row| (name(&row.repository), row.number))
        .collect()
}

fn row(name: &str, number: u64) -> (String, u64) {
    (name.to_owned(), number)
}

#[test]
fn the_marked_issues_of_all_repositories_are_in_the_order_they_were_marked() {
    let place = Place::new();
    let three = r#"{"number": 1, "title": "One"}, {"number": 2, "title": "Two"},
        {"number": 3, "title": "Three", "marks": ["auto"], "labels": ["benterm:auto"]}"#;
    let app = place.repository("app", three);
    let notes = place.repository("notes", three);
    place.mark(&notes, 2, &[Mark::Auto]);
    place.mark(&app, 2, &[Mark::Auto]);
    place.mark(&notes, 1, &[Mark::Implement, Mark::Auto]);
    place.mark(&app, 1, &[Mark::Plan, Mark::Auto, Mark::Heavy]);

    // A repository that is not listed is left out, as are the issues
    // marked in the file alone.
    let list = place.read(&[(&app, false)]);
    assert_eq!(numbers(&list), [row("app", 2), row("app", 1)]);

    let list = place.read(&[(&app, false), (&notes, true)]);
    let order = [
        row("notes", 2),
        row("app", 2),
        row("notes", 1),
        row("app", 1),
    ];
    assert_eq!(numbers(&list), order);
    let modes: Vec<_> = list.rows.iter().map(|row| row.mode.unwrap()).collect();
    // `auto` waits for an approval where the settings do not let it go
    // without one.
    let expected = [
        PickupMode::WithoutApproval,
        PickupMode::WithApproval,
        PickupMode::WithApproval,
        PickupMode::PlanOnly,
    ];
    assert_eq!(modes, expected);
    assert!(list.rows.iter().all(|row| row.reasons.is_empty()));
    assert_eq!(list.rows[0].title, "Two");
}

#[test]
fn an_issue_that_is_not_taken_up_is_listed_with_the_reasons() {
    let place = Place::new();
    let before = r#"{"number": 1, "title": "Blocker"},
        {"number": 2, "title": "Waits", "blocked_by": [1]},
        {"number": 3, "title": "Had a task"},
        {"number": 4, "title": "Proposed"},
        {"number": 5, "title": "Heavy alone"},
        {"number": 6, "title": "Changes"},
        {"number": 7, "title": "Goes away"},
        {"number": 8, "title": "Is closed"},
        {"number": 9, "title": "Same number on GitHub"}"#;
    let app = place.repository("app", before);
    place.mark(&app, 2, &[Mark::Implement]);
    place.mark(&app, 3, &[Mark::Plan]);
    place.mark(&app, 4, &[Mark::Auto, Mark::Proposal]);
    place.mark(&app, 5, &[Mark::Heavy]);
    for number in 6..=9 {
        place.mark(&app, number, &[Mark::Implement]);
    }
    let task = place.task(&app, IssueSource::Local, 3);
    let link = PullRequestLink {
        repository: "o/app".into(),
        number: 12,
    };
    place.tasks.link_pull_request(task, link).unwrap();
    let closed = Closed::new(1, Worktree::Removed);
    place.tasks.set_closed(task, closed).unwrap();
    place.task(&app, IssueSource::Github, 9);
    let after = before
        .replace("Changes", "Changed")
        .replace(
            r#""title": "Is closed""#,
            r#""title": "Is closed", "state": "closed""#,
        )
        .replace(r#"{"number": 7, "title": "Goes away"},"#, "");
    write_issues(&app, &after);

    let list = place.read(&[(&app, false)]);
    let reasons: Vec<(u64, Vec<&str>)> = list
        .rows
        .iter()
        .map(|row| (row.number, row.reasons.iter().map(String::as_str).collect()))
        .collect();
    let expected: [(u64, Vec<&str>); 8] = [
        (2, vec!["先に終える #1 が残っています"]),
        (
            3,
            vec!["タスク 1 を作ったことがあります", "PR #12 があります"],
        ),
        (4, vec!["提案のラベルが付いています"]),
        (5, vec!["plan、implement、auto のどれも付いていません"]),
        (6, vec!["ラベルを付けたあとで「タイトル」が変わりました"]),
        (7, vec!["ファイルにこの Issue がありません"]),
        (8, vec!["閉じています"]),
        (9, vec![]),
    ];
    assert_eq!(reasons, expected);
    // In the words of the Issues tab.
    assert_eq!(list.counts(), "Ready 1 · Not ready 7");
    assert_eq!(
        list.rows[0].not_ready().as_deref(),
        Some("Not ready · 先に終える #1 が残っています")
    );
    assert_eq!(
        list.rows[1].not_ready().as_deref(),
        Some("Not ready · タスク 1 を作ったことがあります。PR #12 があります")
    );
    assert_eq!(list.rows[7].not_ready(), None);
    // Marks that no longer hold say nothing of how far to go.
    assert_eq!(list.rows[4].mode, None);
    assert_eq!(list.rows[4].title, "Changed");
    assert_eq!(list.rows[5].title, "Goes away");
}

#[test]
fn a_repository_that_cannot_be_read_does_not_hide_the_others() {
    let place = Place::new();
    let one = r#"{"number": 1, "title": "One"}"#;
    let damaged = place.repository("damaged", one);
    let empty = place.repository("empty", one);
    let app = place.repository("app", one);
    for repository in [&damaged, &app] {
        place.mark(repository, 1, &[Mark::Plan]);
    }
    std::fs::write(damaged.join(".benterm/issues.json"), "{").unwrap();
    // Without issues and marks there is nothing to tell.
    std::fs::remove_dir_all(empty.join(".benterm")).unwrap();

    let list = place.read(&[(&damaged, false), (&empty, false), (&app, false)]);
    assert_eq!(numbers(&list), [row("app", 1)]);
    let [(path, why)] = &list.unreadable[..] else {
        panic!("{:?}", list.unreadable);
    };
    assert_eq!(path, &damaged);
    assert!(
        why.starts_with(".benterm/issues.json の形式が正しくありません"),
        "{why}"
    );

    // Without the tasks it is not known which issues had one.
    std::fs::write(place.root.join("state/tasks.json"), "{").unwrap();
    let list = place.read(&[(&app, false)]);
    assert_eq!((list.rows.len(), list.unreadable.len()), (0, 1));
    let why = &list.unreadable[0].1;
    assert!(why.starts_with("タスクの記録を読めませんでした"), "{why}");
}

#[test]
fn the_file_of_a_worktree_is_not_read() {
    let place = Place::new();
    let app = place.repository("app", r#"{"number": 1, "title": "In the main checkout"}"#);
    place.mark(&app, 1, &[Mark::Auto]);
    git(&app, &["commit", "-q", "--allow-empty", "-m", "one"]);
    // Also a worktree in the main checkout itself.
    for tree in [place.root.join("tree"), app.join("tree")] {
        git(
            &app,
            &["worktree", "add", "-q", "--detach", tree.to_str().unwrap()],
        );
        write_issues(&tree, r#"{"number": 1, "title": "By an agent"}"#);
    }
    let list = place.read(&[(&app, true)]);
    assert_eq!(list.rows.len(), 1);
    assert_eq!(list.rows[0].title, "In the main checkout");
    assert!(list.rows[0].reasons.is_empty());
}

#[gpui::test]
fn a_mark_is_listed_while_the_issues_tab_is_closed_and_a_row_opens_its_issue(
    cx: &mut TestAppContext,
) {
    let place = Place::new();
    let repository = place.repository(
        "app",
        r#"{"number": 1, "title": "One"}, {"number": 2, "title": "Two"},
           {"number": 3, "title": "Three", "state": "closed"}"#,
    );
    place.save("", &[&repository]);
    let mut app = place.open(cx);
    app.wait_until("the first read", |app| app.listed() == Some(vec![]));
    app.show(MainView::ProgressBoard);
    assert!(app.drawn("pickups"));
    assert!(!app.drawn("pickup-0"));
    // The list says what becomes of them.
    assert!(app.drawn("pickups-bots"));

    place.mark(&repository, 2, &[Mark::Plan]);
    place.mark(&repository, 3, &[Mark::Plan]);
    place.mark(&repository, 1, &[Mark::Plan]);
    assert!(LOCAL_POLL_INTERVAL < Duration::from_secs(10));
    app.cx.executor().advance_clock(LOCAL_POLL_INTERVAL);
    let all = vec![row("app", 2), row("app", 3), row("app", 1)];
    app.wait_until("the marks", |app| app.listed().as_ref() == Some(&all));
    assert_eq!(app.issue_shown(), (MainView::ProgressBoard, None));
    assert!(app.drawn("pickup-2"));
    assert!(app.drawn("pickup-reason-1"));
    assert!(!app.drawn("pickup-reason-0"));

    let bounds = app.cx.debug_bounds("pickup-0").unwrap();
    app.cx.simulate_click(bounds.center(), Modifiers::none());
    app.wait_until("#2 on the Issues tab", |app| {
        app.issue_shown() == (MainView::Issues, Some(2))
    });

    // From the keyboard, to a closed issue, which the graph was told to
    // hide.
    app.window
        .update(&mut app.cx, |root, _, cx| {
            let view = root.issue_graph_view().unwrap();
            view.update(cx, |view, cx| view.toggle_hide_done(cx));
        })
        .unwrap();
    app.show(MainView::ProgressBoard);
    app.cx.simulate_keystrokes("i i shift-i i enter");
    app.wait_until("an issue on the Issues tab", |app| {
        app.issue_shown() == (MainView::Issues, Some(1))
    });
    app.show(MainView::ProgressBoard);
    app.cx.simulate_keystrokes("shift-i enter");
    app.wait_until("#3 on the Issues tab", |app| {
        app.issue_shown() == (MainView::Issues, Some(3))
    });
}

#[gpui::test]
fn saving_the_settings_keeps_the_list_and_takes_out_only_what_is_no_longer_listed(
    cx: &mut TestAppContext,
) {
    let place = Place::new();
    let one = r#"{"number": 1, "title": "One"}"#;
    let (first, second) = (place.repository("app", one), place.repository("notes", one));
    place.mark(&first, 1, &[Mark::Plan]);
    place.mark(&second, 1, &[Mark::Plan]);
    place.save("", &[&first, &second]);
    let mut app = place.open(cx);
    let both = Some(vec![row("app", 1), row("notes", 1)]);
    app.wait_until("both", |app| app.listed() == both);

    // What the window has right after it took the file, before the check.
    let saved = |app: &mut App| {
        let loaded = load_file(&place.config());
        app.window
            .update(&mut app.cx, |root, _, cx| {
                root.apply_config(ConfigEvent::Applied(loaded), cx);
                let used = root.auto_repositories().len();
                (used, root.pickup_list().map(numbers))
            })
            .unwrap()
    };
    let used = |app: &mut App| {
        let count = |root: &BentermWindow, _: &gpui::App| root.auto_repositories().len();
        app.window.read_with(&app.cx, count).unwrap()
    };
    place.save("[palette]\naccent = \"#ff0000\"\n", &[&first, &second]);
    assert_eq!(saved(&mut app), (0, both.clone()));
    app.wait_until("the check", |app| {
        assert_eq!(app.listed(), both);
        used(app) == 2
    });
    assert_eq!(app.listed(), both);

    place.save("", &[&second]);
    let rest = Some(vec![row("notes", 1)]);
    assert_eq!(saved(&mut app), (0, rest.clone()));
    app.wait_until("the check", |app| {
        assert_eq!(app.listed(), rest);
        used(app) == 1
    });

    app.show(MainView::ProgressBoard);
    assert!(app.drawn("pickups"));
    place.save("", &[]);
    assert_eq!(saved(&mut app), (0, None));
    assert!(!app.drawn("pickups"));
}

#[gpui::test]
fn without_a_repository_the_board_is_as_before(cx: &mut TestAppContext) {
    let place = Place::new();
    let mut app = place.open(cx);
    app.show(MainView::ProgressBoard);
    app.cx.simulate_keystrokes("i enter");
    assert!(!app.drawn("pickups"));
    assert_eq!(app.listed(), None);
    assert_eq!(app.issue_shown(), (MainView::ProgressBoard, None));
}
