//! What a bot may ask of the app: nothing that needs control. The bot's
//! agent runs `benterm list`, `benterm agent run` and `benterm task
//! create` from its own pane, and the app refuses each.
//!
//! The window is a real one without a display, the terminals run real
//! shells on PTYs, the commands are the real `benterm` binary, and the
//! agent is a made-up `claude` that runs them.

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use benterm_task::{BotStore, BotValues, bots_path_beside};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, StartedTerminal, bind_keys, ipc};
use gpui::{TestAppContext, VisualTestContext};

const TIMEOUT: Duration = Duration::from_secs(30);

fn executable(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[gpui::test]
fn the_agent_of_a_bot_cannot_list_start_agents_or_make_tasks(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let dir = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("config/benterm")).unwrap();
    let fake = root.join("fake");
    std::fs::create_dir(&fake).unwrap();
    let out = root.join("out");
    executable(
        &fake.join("claude"),
        &format!(
            "#!/bin/sh\nout={}\n\
             {{ benterm list; echo \"list=$?\"; }} > $out.part 2>&1\n\
             {{ benterm agent run --name worker -- true; echo \"agent-run=$?\"; }} >> $out.part 2>&1\n\
             {{ benterm task create job; echo \"task-create=$?\"; }} >> $out.part 2>&1\n\
             mv $out.part $out\nsleep 100\n",
            out.display()
        ),
    );

    let session = root.join("state/session.json");
    let home = BotStore::open(Some(&bots_path_beside(&session)))
        .create(BotValues {
            name: "keeper".into(),
            ..BotValues::default()
        })
        .unwrap()
        .home;

    let bin = Path::new(env!("CARGO_BIN_EXE_benterm"))
        .parent()
        .expect("the binary is in a directory");
    let mut path = OsString::from(&fake);
    path.push(":");
    path.push(bin);
    path.push(":/usr/bin:/bin");
    let mut shell = PtyConfig::command("/bin/sh", ["-i"]);
    shell.env = vec![
        ("PATH".into(), path),
        ("PS1".into(), "$ ".into()),
        ("ENV".into(), "".into()),
        ("XDG_CONFIG_HOME".into(), root.join("config").into()),
    ];
    let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
    let window = cx
        .update(|cx| {
            ipc::open_session_window(
                shell,
                start,
                Some(root.join("benterm.sock")),
                Some(session),
                ConfigFeed::defaults(),
                cx,
            )
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    window
        .update(&mut cx, |root: &mut BentermWindow, window, cx| {
            root.open_bot("keeper", window, cx)
        })
        .unwrap();

    let deadline = Instant::now() + TIMEOUT;
    while !out.exists() {
        assert!(Instant::now() < deadline, "the bot's commands did not end");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
        cx.executor().advance_clock(Duration::from_millis(5));
    }
    let said = std::fs::read_to_string(&out).unwrap();
    for (command, method) in [
        ("list", "pane.list"),
        ("agent-run", "agent.spawn"),
        ("task-create", "task.create"),
    ] {
        assert!(said.contains(&format!("{command}=1")), "{said}");
        assert!(
            said.contains(&format!("method {method} requires control permission")),
            "{said}"
        );
    }
    let agents = window
        .update(&mut cx, |root, _, cx| {
            root.agents(cx)
                .into_iter()
                .map(|row| row.name)
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(agents, ["keeper"]);
    assert!(
        std::fs::read_dir(&home).unwrap().count() == 1,
        "only the memory file"
    );
}

/// The bot's agent runs `benterm bot ask` from its own pane, with the
/// pane's credential its settings allow, and the question is in the
/// Needs You list.
#[gpui::test]
fn the_agent_of_a_bot_asks_the_user_with_bot_ask(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let dir = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("config/benterm")).unwrap();
    let fake = root.join("fake");
    std::fs::create_dir(&fake).unwrap();
    let out = root.join("out");
    executable(
        &fake.join("claude"),
        &format!(
            "#!/bin/sh\nout={}\n\
             {{ benterm bot ask --question 'どちらで直しますか' --option A --option B; \
             echo \"ask=$?\"; }} > $out.part 2>&1\n\
             mv $out.part $out\nsleep 100\n",
            out.display()
        ),
    );
    let session = root.join("state/session.json");
    BotStore::open(Some(&bots_path_beside(&session)))
        .create(BotValues {
            name: "keeper".into(),
            ..BotValues::default()
        })
        .unwrap();
    let bin = Path::new(env!("CARGO_BIN_EXE_benterm"))
        .parent()
        .expect("the binary is in a directory");
    let mut path = OsString::from(&fake);
    path.push(":");
    path.push(bin);
    path.push(":/usr/bin:/bin");
    let mut shell = PtyConfig::command("/bin/sh", ["-i"]);
    shell.env = vec![
        ("PATH".into(), path),
        ("PS1".into(), "$ ".into()),
        ("ENV".into(), "".into()),
        ("XDG_CONFIG_HOME".into(), root.join("config").into()),
    ];
    let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
    let window = cx
        .update(|cx| {
            ipc::open_session_window(
                shell,
                start,
                Some(root.join("benterm.sock")),
                Some(session),
                ConfigFeed::defaults(),
                cx,
            )
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    window
        .update(&mut cx, |root: &mut BentermWindow, window, cx| {
            root.open_bot("keeper", window, cx)
        })
        .unwrap();

    let deadline = Instant::now() + TIMEOUT;
    while !out.exists() {
        assert!(Instant::now() < deadline, "the bot's command did not end");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
        cx.executor().advance_clock(Duration::from_millis(5));
    }
    let said = std::fs::read_to_string(&out).unwrap();
    assert!(said.contains("ask=0"), "{said}");
    cx.run_until_parked();
    let rows = window
        .update(&mut cx, |root, _, cx| root.needs_you(cx))
        .unwrap();
    assert!(
        matches!(&rows[..], [benterm_ui::NeedsYou::Question(ask)]
            if ask.bot == "keeper" && ask.questions[0].options == ["A", "B"]),
        "{rows:?}"
    );
}

fn git(dir: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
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

/// The bot's agent asks for a worker with `benterm bot work`, in a
/// repository that does without approval. The app starts the worker
/// with its pane's credential alone, so it refuses the worker's `benterm
/// list`, `benterm agent run`, `benterm task create` and `benterm bot
/// work`, and takes its `benterm agent report` for the bot.
#[gpui::test]
fn the_worker_of_a_bot_cannot_list_start_agents_make_tasks_or_ask_for_work(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let dir = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let root = dir.path().canonicalize().unwrap();
    let repo = root.join("app");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("README.md"), "hello\n").unwrap();
    git(&repo, &["add", "README.md"]);
    git(&repo, &["commit", "-q", "-m", "first"]);
    let config = root.join("config/benterm");
    std::fs::create_dir_all(config.join("roles")).unwrap();
    std::fs::write(
        config.join("roles/implementer.toml"),
        "name = \"implementer\"\nagent = \"claude\"\nprompt = \"p\"\n",
    )
    .unwrap();
    std::fs::write(
        config.join("config.toml"),
        format!(
            "[worktrees]\ndirectory = {:?}\n[auto_issues]\nrepositories = [{{ path = {:?}, \
             role = \"implementer\", without_approval = true }}]\n",
            root.join("trees").to_str().unwrap(),
            repo.to_str().unwrap()
        ),
    )
    .unwrap();
    let fake = root.join("fake");
    std::fs::create_dir(&fake).unwrap();
    let out = root.join("out");
    // The worker runs in its worktree, below trees/; the bot in its home.
    executable(
        &fake.join("claude"),
        &format!(
            "#!/bin/sh\nout={out}\nrepo={repo}\n\
             case \"$PWD\" in\n\
             */trees/*)\n\
             {{ benterm list; echo \"list=$?\"; }} > $out.part 2>&1\n\
             {{ benterm agent run --name helper -- true; echo \"agent-run=$?\"; }} >> $out.part 2>&1\n\
             {{ benterm task create job; echo \"task-create=$?\"; }} >> $out.part 2>&1\n\
             {{ benterm bot work --repository $repo -- more; echo \"bot-work=$?\"; }} >> $out.part 2>&1\n\
             {{ benterm agent report --status pass -- done-by-worker; echo \"report=$?\"; }} >> $out.part 2>&1\n\
             mv $out.part $out\nsleep 100 ;;\n\
             *)\n\
             benterm bot work --repository $repo -- 'README を直す' > {asked} 2>&1\n\
             cat > {given} ;;\n\
             esac\n",
            out = out.display(),
            repo = repo.display(),
            asked = root.join("asked").display(),
            given = root.join("given").display(),
        ),
    );

    let session = root.join("state/session.json");
    BotStore::open(Some(&bots_path_beside(&session)))
        .create(BotValues {
            name: "keeper".into(),
            repositories: vec![repo.clone()],
            ..BotValues::default()
        })
        .unwrap();
    let bin = Path::new(env!("CARGO_BIN_EXE_benterm"))
        .parent()
        .expect("the binary is in a directory");
    let mut path = OsString::from(&fake);
    path.push(":");
    path.push(bin);
    path.push(":/usr/bin:/bin");
    let mut shell = PtyConfig::command("/bin/sh", ["-i"]);
    shell.env = vec![
        ("PATH".into(), path),
        ("PS1".into(), "$ ".into()),
        ("ENV".into(), "".into()),
        ("XDG_CONFIG_HOME".into(), root.join("config").into()),
    ];
    let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
    let window = cx
        .update(|cx| {
            ipc::open_session_window(
                shell,
                start,
                Some(root.join("benterm.sock")),
                Some(session),
                ConfigFeed::watch(&config.join("config.toml")),
                cx,
            )
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let deadline = Instant::now() + TIMEOUT;
    while window
        .read_with(&cx, |root, _| root.auto_repositories().is_empty())
        .unwrap()
    {
        assert!(Instant::now() < deadline, "the repository was not checked");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    window
        .update(&mut cx, |root: &mut BentermWindow, window, cx| {
            root.open_bot("keeper", window, cx)
        })
        .unwrap();

    while !out.exists() {
        assert!(
            Instant::now() < deadline,
            "the worker's commands did not end"
        );
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
        cx.executor().advance_clock(Duration::from_millis(5));
    }
    let asked = std::fs::read_to_string(root.join("asked")).unwrap();
    assert!(asked.ends_with(" queued\n"), "{asked}");
    let said = std::fs::read_to_string(&out).unwrap();
    for (command, method) in [
        ("list", "pane.list"),
        ("agent-run", "agent.spawn"),
        ("task-create", "task.create"),
    ] {
        assert!(said.contains(&format!("{command}=1")), "{said}");
        assert!(
            said.contains(&format!("method {method} requires control permission")),
            "{said}"
        );
    }
    assert!(said.contains("bot-work=1"), "{said}");
    assert!(said.contains("only a bot asks for work"), "{said}");
    assert!(said.contains("report=0"), "{said}");
    let works = benterm_task::BotWorks::open(Some(&benterm_task::bot_work_path_beside(
        &root.join("state/session.json"),
    )))
    .works()
    .unwrap();
    assert_eq!(works.len(), 1, "{works:?}");
    assert_eq!(works[0].state, benterm_task::BotWorkState::Reported);
}

/// A bot lists the local issues with `benterm issue list` only of the
/// repositories it looks after, each named with `--repository`. The app
/// refuses any other listing from its pane; whether the bot may run the
/// command at all is for the settings its form gives it.
#[gpui::test]
fn the_agent_of_a_bot_lists_the_issues_of_its_own_repositories_only(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let dir = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("config/benterm")).unwrap();
    let own = root.join("own");
    let other = root.join("other");
    for repository in [&own, &other] {
        std::fs::create_dir(repository).unwrap();
        git(repository, &["init", "-q", "-b", "main"]);
        git(
            repository,
            &["commit", "-q", "--allow-empty", "-m", "first"],
        );
    }
    let fake = root.join("fake");
    std::fs::create_dir(&fake).unwrap();
    let out = root.join("out");
    executable(
        &fake.join("claude"),
        &format!(
            "#!/bin/sh\nout={out}.$BENTERM_PANE_ID\n\
             {{ benterm issue list --repository {own}; echo \"own=$?\"; }} > $out.part 2>&1\n\
             {{ benterm issue list --repository {other}; echo \"other=$?\"; }} >> $out.part 2>&1\n\
             {{ benterm issue list; echo \"all=$?\"; }} >> $out.part 2>&1\n\
             mv $out.part $out.done\nsleep 100\n",
            out = out.display(),
            own = own.display(),
            other = other.display(),
        ),
    );

    let session = root.join("state/session.json");
    let store = BotStore::open(Some(&bots_path_beside(&session)));
    store
        .create(BotValues {
            name: "lifted".into(),
            repositories: vec![own.clone()],
            lifted: vec![benterm_task::BotConstraint::IssueList],
            ..BotValues::default()
        })
        .unwrap();
    store
        .create(BotValues {
            name: "kept".into(),
            repositories: vec![other.clone()],
            ..BotValues::default()
        })
        .unwrap();

    let bin = Path::new(env!("CARGO_BIN_EXE_benterm"))
        .parent()
        .expect("the binary is in a directory");
    let mut path = OsString::from(&fake);
    path.push(":");
    path.push(bin);
    path.push(":/usr/bin:/bin");
    let mut shell = PtyConfig::command("/bin/sh", ["-i"]);
    shell.env = vec![
        ("PATH".into(), path),
        ("PS1".into(), "$ ".into()),
        ("ENV".into(), "".into()),
        ("XDG_CONFIG_HOME".into(), root.join("config").into()),
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
    ];
    let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
    let window = cx
        .update(|cx| {
            ipc::open_session_window(
                shell,
                start,
                Some(root.join("benterm.sock")),
                Some(session),
                ConfigFeed::defaults(),
                cx,
            )
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let mut panes = Vec::new();
    for name in ["lifted", "kept"] {
        window
            .update(&mut cx, |root: &mut BentermWindow, window, cx| {
                root.open_bot(name, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        let pane = window
            .update(&mut cx, |root, _, _| root.bot_agent(name))
            .unwrap()
            .expect("the bot runs");
        panes.push(pane.get());
    }

    let said = |pane: u64| root.join(format!("out.{pane}.done"));
    let deadline = Instant::now() + TIMEOUT;
    while !panes.iter().all(|pane| said(*pane).exists()) {
        assert!(Instant::now() < deadline, "the bots' commands did not end");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
        cx.executor().advance_clock(Duration::from_millis(5));
    }
    let lifted = std::fs::read_to_string(said(panes[0])).unwrap();
    assert!(lifted.contains("own=0"), "{lifted}");
    assert!(lifted.contains("other=1"), "{lifted}");
    assert!(lifted.contains("all=1"), "{lifted}");
    assert!(lifted.contains("does not look after"), "{lifted}");
    let kept = std::fs::read_to_string(said(panes[1])).unwrap();
    assert!(kept.contains("own=1"), "{kept}");
    assert!(kept.contains("other=0"), "{kept}");
    assert!(kept.contains("all=1"), "{kept}");
}

/// A bot looking around runs `benterm bot ask` from its pane, and the
/// question is in the Needs You list; `bot work` and `issue add` from the
/// same pane are refused by the app, whatever its form lifted and its
/// settings let through. Its form lifted the listing of the issues, so
/// it lists those of its own repository only.
#[gpui::test]
fn a_bot_looking_around_asks_the_user_and_nothing_else(cx: &mut TestAppContext) {
    let said = look_around_said(cx, benterm_task::BotConstraint::ALL.to_vec());
    for refused in ["work=1", "add=1", "other=1"] {
        assert!(said.contains(refused), "{said}");
    }
    // Its form lifted the listing: it lists the issues of its own
    // repository, and of no other.
    assert!(said.contains("list=0"), "{said}");
}

/// A bot whose form did not lift the listing of the issues lists none
/// while it looks around, not even those of its own repository.
#[gpui::test]
fn a_bot_looking_around_lists_no_issue_unless_its_form_lifted_that(cx: &mut TestAppContext) {
    let said = look_around_said(cx, Vec::new());
    for refused in ["work=1", "add=1", "list=1", "other=1"] {
        assert!(said.contains(refused), "{said}");
    }
}

/// What the commands of a look around of a bot that lifted `lifted` said,
/// once its question is in the Needs You list.
fn look_around_said(cx: &mut TestAppContext, lifted: Vec<benterm_task::BotConstraint>) -> String {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let dir = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("config/benterm")).unwrap();
    let repository = root.join("repo");
    std::fs::create_dir(&repository).unwrap();
    git(&repository, &["init", "-q", "-b", "main"]);
    git(
        &repository,
        &["commit", "-q", "--allow-empty", "-m", "first"],
    );
    let fake = root.join("fake");
    std::fs::create_dir(&fake).unwrap();
    let out = root.join("out");
    let repo = repository.display();
    let other = root.join("other");
    std::fs::create_dir(&other).unwrap();
    let other = other.display();
    executable(
        &fake.join("claude"),
        &format!(
            "#!/bin/sh\nout={}\n\
             {{ benterm bot ask --question 'README が古い'; echo \"ask=$?\"; }} > $out.part 2>&1\n\
             {{ benterm bot work --repository {repo} -- 直す; echo \"work=$?\"; }} >> $out.part 2>&1\n\
             {{ benterm issue add --repository {repo} -- 直す; echo \"add=$?\"; }} >> $out.part 2>&1\n\
             {{ benterm issue list --repository {repo}; echo \"list=$?\"; }} >> $out.part 2>&1\n\
             {{ benterm issue list --repository {other}; echo \"other=$?\"; }} >> $out.part 2>&1\n\
             mv $out.part $out\n",
            out.display()
        ),
    );
    let session = root.join("state/session.json");
    BotStore::open(Some(&bots_path_beside(&session)))
        .create(BotValues {
            name: "keeper".into(),
            repositories: vec![repository.clone()],
            lifted,
            look_around: benterm_task::LookAround {
                on: true,
                every_hours: 4,
                from_hour: 0,
                to_hour: 24,
            },
            ..BotValues::default()
        })
        .unwrap();
    let bin = Path::new(env!("CARGO_BIN_EXE_benterm"))
        .parent()
        .expect("the binary is in a directory");
    let mut path = OsString::from(&fake);
    path.push(":");
    path.push(bin);
    path.push(":/usr/bin:/bin");
    let mut shell = PtyConfig::command("/bin/sh", ["-i"]);
    shell.env = vec![
        ("PATH".into(), path),
        ("PS1".into(), "$ ".into()),
        ("ENV".into(), "".into()),
        ("XDG_CONFIG_HOME".into(), root.join("config").into()),
    ];
    let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
    let window = cx
        .update(|cx| {
            ipc::open_session_window(
                shell,
                start,
                Some(root.join("benterm.sock")),
                Some(session),
                ConfigFeed::defaults(),
                cx,
            )
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();

    let deadline = Instant::now() + TIMEOUT;
    while !out.exists() {
        assert!(Instant::now() < deadline, "the bot's commands did not end");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
        cx.executor().advance_clock(benterm_ui::BOT_WORK_INTERVAL);
    }
    let said = std::fs::read_to_string(&out).unwrap();
    assert!(said.contains("ask=0"), "{said}");
    cx.run_until_parked();
    let rows = window
        .update(&mut cx, |root, _, cx| root.needs_you(cx))
        .unwrap();
    assert!(
        matches!(&rows[..], [benterm_ui::NeedsYou::Question(ask)]
            if ask.bot == "keeper" && ask.questions[0].text == "README が古い"),
        "{rows:?}"
    );
    said
}
