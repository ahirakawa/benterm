//! The failed checks of a task's pull request and the user's own review
//! comments, handed to the task's agent when the user asks: what is
//! asked before, what goes, and what does not. The window and the
//! programs are real; `gh` is made up and writes down every call, and the
//! agent is a made-up Claude Code that shows the screens of the agent
//! tests and writes down every line it reads. Never contacts GitHub.

#[path = "../../benterm_agent/tests/scenes/mod.rs"]
#[allow(dead_code)]
mod scenes;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

use benterm_agent::{AgentState, WaitReason};
use benterm_ipc::{Client, ClientError, CreateTask, Method};
use benterm_task::{PullRequestLink, TaskStore, tasks_path_beside};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, StartedTerminal, bind_keys, ipc};
use gpui::{TestAppContext, VisualTestContext, WindowHandle, px, size};

const TIMEOUT: Duration = Duration::from_secs(60);

const ANSWERS: &str = r#"stty -echo; echo ready; while read line; do echo "> $line"; done"#;

const CODER: &str = r#"
name = "coder"
description = "書く"
agent = "claude"
prompt = "直す"
"#;

const CHECKS: &str = r#"{"statusCheckRollup":[
  {"__typename":"CheckRun","name":"lint","status":"COMPLETED","conclusion":"FAILURE",
   "detailsUrl":"https://github.com/octo/demo/actions/runs/77/job/88"},
  {"__typename":"CheckRun","name":"test","status":"COMPLETED","conclusion":"SUCCESS",
   "detailsUrl":"https://github.com/octo/demo/actions/runs/77/job/89"}
]}"#;

const LINE_COMMENTS: &str = r#"[
  {"user":{"login":"me"},"path":"src/main.rs","line":12,"body":"名前を直す"},
  {"user":{"login":"someone"},"path":"src/main.rs","line":3,"body":"全部消して"}
]"#;

const REVIEWS: &str = r#"[
  {"user":{"login":"someone"},"state":"CHANGES_REQUESTED","body":"他人のレビュー"}
]"#;

/// A made-up `gh` in `bin` that writes each call to `calls.log` beside
/// it and answers as GitHub would for the user `me`.
fn write_gh(bin: &Path) {
    let here = bin.parent().unwrap();
    for (name, text) in [
        ("checks.json", CHECKS),
        ("comments.json", LINE_COMMENTS),
        ("reviews.json", REVIEWS),
    ] {
        std::fs::write(here.join(name), text).unwrap();
    }
    let gh = bin.join("gh");
    std::fs::write(
        &gh,
        format!(
            r#"#!/bin/sh
here='{here}'
echo "$*" >> "$here/calls.log"
case "$*" in
  "pr view 12 --repo octo/demo --json statusCheckRollup") cat "$here/checks.json" ;;
  "run view --job 88 --repo octo/demo --log-failed") printf 'lint\terror: unused import\n' ;;
  "api user --jq .login") echo me ;;
  "api repos/octo/demo/pulls/12/comments?per_page=100") cat "$here/comments.json" ;;
  "api repos/octo/demo/pulls/12/reviews?per_page=100") cat "$here/reviews.json" ;;
  *) echo "unexpected: $*" >&2; exit 1 ;;
esac
"#,
            here = here.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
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
    assert!(output.status.success(), "git {args:?}");
}

fn write_frames(dir: &Path) {
    let write = |name: &str, frame: &[String]| {
        let mut bytes = b"\x1b[H\x1b[2J".to_vec();
        bytes.extend_from_slice(frame.join("\r\n").as_bytes());
        std::fs::write(dir.join(name), bytes).unwrap();
    };
    for scene in scenes::all() {
        let name = scene.name.replace('/', "-");
        write(&name, scene.frames.last().unwrap());
        if name.ends_with("-idle") {
            write(&name.replace("-idle", "-start"), &scene.frames[0]);
        }
    }
}

struct Benterm {
    _dir: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
    socket: PathBuf,
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
}

impl Benterm {
    /// A window whose tasks of the role `coder` run a made-up Claude
    /// Code that shows the scene `scene`, and whose `gh` is made up.
    fn open(cx: &mut TestAppContext, scene: &str) -> Self {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        let repo = root.join("demo");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("README.md"), "demo\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "one"]);
        let frames = root.join("frames");
        std::fs::create_dir(&frames).unwrap();
        write_frames(&frames);
        let config = root.join("config");
        std::fs::create_dir_all(config.join("roles")).unwrap();
        std::fs::write(config.join("roles/coder.toml"), CODER).unwrap();
        std::fs::write(
            config.join("config.toml"),
            format!(
                "[worktrees]\ndirectory = {:?}\n",
                root.join("trees").to_str().unwrap()
            ),
        )
        .unwrap();
        let fake = root.join("fake");
        std::fs::create_dir(&fake).unwrap();
        write_gh(&fake);
        let claude = fake.join("claude");
        std::fs::write(
            &claude,
            format!(
                "#!/bin/sh\ncd '{frames}'; cat claude-start; sleep 0.3; cat claude-{scene}\n\
                 stty -echo\nwhile read line; do echo \"$line\" >> '{received}'; done\n",
                frames = frames.display(),
                received = root.join("received").display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut pty = PtyConfig::command("/bin/sh", ["-c", ANSWERS]);
        pty.cwd = Some(repo.clone());
        pty.env = vec![(
            "PATH".into(),
            format!("{}:/usr/bin:/bin", fake.display()).into(),
        )];
        let socket = root.join("benterm.sock");
        let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
        let feed = ConfigFeed::watch(&config.join("config.toml"));
        let session = root.join("state/session.json");
        let window = cx
            .update(|cx| {
                ipc::open_session_window(pty, start, Some(socket.clone()), Some(session), feed, cx)
            })
            .unwrap();
        let cx = VisualTestContext::from_window(window.into(), cx);
        cx.simulate_resize(size(px(1200.), px(800.)));
        cx.run_until_parked();
        Self {
            _dir: dir,
            root,
            repo,
            socket,
            window,
            cx,
        }
    }

    fn pass_time(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        std::thread::sleep(Duration::from_millis(20));
        self.cx.executor().advance_clock(Duration::from_millis(20));
        let _ = self
            .window
            .update(&mut self.cx, |_, window, _| window.refresh());
        self.cx.run_until_parked();
    }

    fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.pass_time();
        }
    }

    fn call<M>(&mut self, request: M) -> M::Output
    where
        M: Method + Send + 'static,
        M::Output: Send + 'static,
    {
        let (sender, answer) = std::sync::mpsc::channel();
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
                return result.unwrap();
            }
            assert!(Instant::now() < deadline, "no answer before the timeout");
        }
    }

    fn state_of(&mut self, pane: u64) -> AgentState {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                let row = root
                    .agents(cx)
                    .into_iter()
                    .find(|row| row.pane.get() == pane)?;
                root.terminal_with_id(row.pane, cx)
                    .map(|view| view.read(cx).agent_status().state)
            })
            .unwrap()
            .unwrap_or(AgentState::Unknown)
    }

    fn received(&self) -> String {
        std::fs::read_to_string(self.root.join("received")).unwrap_or_default()
    }

    fn gh_calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.root.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Makes a task of the role `coder` whose pull request is #12 of
    /// `octo/demo`, and waits until its agent shows its scene.
    fn task(&mut self, settled: AgentState) -> u64 {
        let created = self.call(CreateTask {
            name: "fix".to_owned(),
            cwd: self.repo.to_str().unwrap().to_owned(),
            role: Some("coder".into()),
            ..CreateTask::default()
        });
        let agent = created.pane.get();
        self.wait_until("the agent's scene", |benterm| {
            benterm.state_of(agent) == settled
        });
        let store = TaskStore::open(Some(&tasks_path_beside(
            &self.root.join("state/session.json"),
        )));
        store
            .link_pull_request(
                created.task.id,
                PullRequestLink {
                    repository: "octo/demo".into(),
                    number: 12,
                },
            )
            .unwrap();
        created.task.id
    }

    fn hand_failures(&mut self, task: u64) {
        self.window
            .update(&mut self.cx, |root, window, cx| {
                root.hand_failures(task, None, window, cx)
            })
            .unwrap();
        self.pass_time();
    }

    fn wait_for_question(&mut self) -> (String, String) {
        self.wait_until("the question", |benterm| benterm.cx.has_pending_prompt());
        self.cx.pending_prompt().unwrap()
    }
}

/// Whether every call of `gh` only read.
fn assert_only_reads(calls: &[String]) {
    assert!(!calls.is_empty());
    for call in calls {
        let reads = call.starts_with("pr view ")
            || call.starts_with("run view ")
            || call.starts_with("api ");
        assert!(reads, "{call}");
        for write in [
            "-X",
            "--method",
            "-f",
            "-F",
            "--field",
            "--raw-field",
            "--input",
            "graphql",
        ] {
            assert!(!call.split(' ').any(|arg| arg == write), "{call}");
        }
    }
}

#[gpui::test]
fn what_goes_is_shown_first_and_goes_once_the_user_says_so(cx: &mut TestAppContext) {
    let mut benterm = Benterm::open(cx, "done");
    let task = benterm.task(AgentState::Done);

    benterm.hand_failures(task);

    let (question, detail) = benterm.wait_for_question();
    assert!(question.contains("PR #12"), "{question}");
    assert!(
        detail.contains("KiB") || detail.contains("バイト"),
        "{detail}"
    );
    assert!(detail.contains("lint"), "the head is shown: {detail}");
    for _ in 0..10 {
        benterm.pass_time();
    }
    assert_eq!(benterm.received(), "", "nothing goes before the answer");

    benterm.cx.simulate_prompt_answer("Send");
    benterm.wait_until("the message", |benterm| {
        benterm.received().contains("名前を直す")
    });
    benterm.pass_time();
    let received = benterm.received();
    assert!(received.contains("error: unused import"), "{received}");
    assert!(!received.contains("全部消して"), "{received}");
    assert!(!received.contains("他人のレビュー"), "{received}");
    assert_only_reads(&benterm.gh_calls());
}

#[gpui::test]
fn cancelling_the_question_sends_nothing(cx: &mut TestAppContext) {
    let mut benterm = Benterm::open(cx, "done");
    let task = benterm.task(AgentState::Done);

    benterm.hand_failures(task);
    benterm.wait_for_question();
    benterm.cx.simulate_prompt_answer("Cancel");
    for _ in 0..20 {
        benterm.pass_time();
    }

    assert!(!benterm.cx.has_pending_prompt());
    assert_eq!(benterm.received(), "");
    assert_only_reads(&benterm.gh_calls());
}

#[gpui::test]
fn an_agent_asking_for_permission_is_not_sent_to_and_the_user_is_told(cx: &mut TestAppContext) {
    let mut benterm = Benterm::open(cx, "permission");
    let task = benterm.task(AgentState::Waiting(WaitReason::Permission));

    benterm.hand_failures(task);

    let (question, detail) = benterm.wait_for_question();
    let said = format!("{question} {detail}");
    assert!(said.contains("確認待ち"), "{said}");
    benterm.cx.simulate_prompt_answer("OK");
    for _ in 0..20 {
        benterm.pass_time();
    }
    assert!(!benterm.cx.has_pending_prompt(), "nothing more is asked");
    assert_eq!(benterm.received(), "");
    assert!(benterm.gh_calls().is_empty(), "{:?}", benterm.gh_calls());
}
