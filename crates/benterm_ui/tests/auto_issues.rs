//! The repositories of `[auto_issues]`, followed as the settings file and
//! the roles change. The git repositories are real.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, open_terminal_window};
use gpui::{TestAppContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(10);

struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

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

impl Place {
    /// The role `worker`, and a config directory without a file.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("config/roles")).unwrap();
        let place = Self { _dir: dir, root };
        place.add_role("worker");
        place
    }

    fn add_role(&self, name: &str) {
        std::fs::write(
            self.root.join(format!("config/roles/{name}.toml")),
            format!("name = {name:?}\nagent = \"claude\"\nprompt = \"p\"\n"),
        )
        .unwrap();
    }

    fn repository(&self, name: &str) -> PathBuf {
        let path = self.root.join(name);
        std::fs::create_dir(&path).unwrap();
        git(&path, &["init", "-q", "-b", "main"]);
        path
    }

    /// Saves the settings file with `items` in the list: a path, and the
    /// rest of the entry.
    fn save(&self, items: &[(&Path, &str)]) {
        let items: Vec<String> = items
            .iter()
            .map(|(path, rest)| format!("{{ path = {:?}, {rest} }}", path.to_str().unwrap()))
            .collect();
        std::fs::write(
            self.root.join("config/config.toml"),
            format!("[auto_issues]\nrepositories = [{}]\n", items.join(", ")),
        )
        .unwrap();
    }

    fn open(&self, cx: &mut TestAppContext) -> WindowHandle<BentermWindow> {
        cx.executor().allow_parking();
        let feed = ConfigFeed::watch(&self.root.join("config/config.toml"));
        let pty = PtyConfig::command("/bin/sh", ["-c", "exec sleep 100"]);
        cx.update(|cx| open_terminal_window(pty, feed, cx)).unwrap()
    }
}

/// Lets the app run until the folders of the repositories in use and the
/// messages are these.
fn wait_for(
    window: WindowHandle<BentermWindow>,
    cx: &mut TestAppContext,
    folders: &[&Path],
    messages: &[String],
) {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        cx.run_until_parked();
        let (used, shown) = window
            .read_with(cx, |root, _| {
                let used = root.auto_repositories().iter().map(|r| r.path.clone());
                (used.collect::<Vec<_>>(), root.shown_messages())
            })
            .unwrap();
        if used == folders && shown == messages {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "in use: {used:?}, shown: {shown:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn left_out(path: &Path, reason: &str) -> String {
    format!(
        "auto_issues.repositories: {} is left out: {reason}",
        path.display()
    )
}

#[gpui::test]
fn a_repository_is_used_once_it_is_listed_and_no_longer_once_it_is_not(cx: &mut TestAppContext) {
    let place = Place::new();
    let (app, notes) = (place.repository("app"), place.repository("notes"));
    let window = place.open(cx);
    wait_for(window, cx, &[], &[]);

    place.save(&[(&app, "role = \"worker\"")]);
    wait_for(window, cx, &[&app], &[]);

    place.save(&[
        (&app, "role = \"worker\""),
        (&notes, "role = \"worker\", without_approval = true"),
    ]);
    wait_for(window, cx, &[&app, &notes], &[]);
    let approvals = window
        .read_with(cx, |root, _| {
            let repositories = root.auto_repositories().iter();
            repositories.map(|r| r.without_approval).collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(approvals, [false, true]);

    place.save(&[(&notes, "role = \"worker\"")]);
    wait_for(window, cx, &[&notes], &[]);
    place.save(&[]);
    wait_for(window, cx, &[], &[]);
}

#[gpui::test]
fn only_the_repositories_that_cannot_be_used_are_left_out(cx: &mut TestAppContext) {
    let place = Place::new();
    let app = place.repository("app");
    let other = place.repository("other");
    let missing = place.root.join("missing");
    let plain = place.root.join("plain");
    std::fs::create_dir(&plain).unwrap();
    let inside = app.join("src");
    std::fs::create_dir(&inside).unwrap();
    let role = "role = \"worker\"";
    place.save(&[
        (&missing, role),
        (&plain, role),
        (&inside, role),
        (&other, "role = \"worker\", heavy_role = \"architect\""),
        (&app, role),
        (&app, "role = \"worker\", without_approval = true"),
    ]);
    let window = place.open(cx);
    let mut messages = vec![
        left_out(
            &missing,
            "the folder cannot be opened: No such file or directory (os error 2)",
        ),
        left_out(
            &plain,
            &format!(
                "{} is not in the checkout of a git repository",
                plain.display()
            ),
        ),
        left_out(
            &inside,
            &format!(
                "it is not the main checkout of its repository, which is {}",
                app.display()
            ),
        ),
        left_out(&other, "there is no role \"architect\""),
        left_out(&app, "it is listed more than once"),
    ];
    wait_for(window, cx, &[&app], &messages);

    // A role that comes later is enough, without a save of the settings.
    place.add_role("architect");
    messages.remove(3);
    wait_for(window, cx, &[&other, &app], &messages);
}

#[gpui::test]
fn no_file_in_a_repository_changes_the_settings(cx: &mut TestAppContext) {
    let place = Place::new();
    let app = place.repository("app");
    let other = place.repository("other");
    let text = format!(
        "[auto_issues]\nrepositories = [\n\
         {{ path = {app:?}, role = \"worker\", without_approval = true }},\n\
         {{ path = {other:?}, role = \"worker\", without_approval = true }},\n]\n"
    );
    std::fs::create_dir(app.join(".benterm")).unwrap();
    for file in ["config.toml", "benterm.toml", ".benterm/config.toml"] {
        std::fs::write(app.join(file), &text).unwrap();
    }
    place.save(&[(&app, "role = \"worker\"")]);
    let window = place.open(cx);
    wait_for(window, cx, &[&app], &[]);
    let asks = |cx: &mut TestAppContext| {
        window
            .read_with(cx, |root, _| !root.auto_repositories()[0].without_approval)
            .unwrap()
    };
    assert!(asks(cx));

    // A folder whose `.git` names another repository does not bring that
    // one in.
    std::fs::remove_dir_all(app.join(".git")).unwrap();
    std::fs::write(
        app.join(".git"),
        format!("gitdir: {}\n", other.join(".git").display()),
    )
    .unwrap();
    place.add_role("architect");
    let deadline = Instant::now() + TIMEOUT;
    loop {
        cx.run_until_parked();
        let (used, shown) = window
            .read_with(cx, |root, _| {
                (root.auto_repositories().to_vec(), root.shown_messages())
            })
            .unwrap();
        assert!(used.iter().all(|r| r.path == app && !r.without_approval));
        if used.is_empty() && shown.len() == 1 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "in use: {used:?}, shown: {shown:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}
