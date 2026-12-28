//! Hands the failed checks of a task's pull request and the user's own
//! review comments to the task's agent, when the user presses the button
//! for it on the task's card or in the details of its issue.
//!
//! What goes is read with `gh`, which only reads, and made in
//! [`benterm_task::failures_message`]. The user sees its head and its
//! size first and says whether it goes. It goes as the comments on a
//! diff do, and not while the agent waits for an answer, as Enter would
//! answer it.

use benterm_agent::AgentState;
use benterm_github::{PullRequestFailures, Repository};
use benterm_layout::PaneId;
use benterm_terminal::WriteError;
use gpui::{AppContext, Context, Entity, PromptButton, PromptLevel, Window};

use crate::{BentermWindow, TerminalView};

const SEND: &str = "Send";
const CANCEL: &str = "Cancel";
const OK: &str = "OK";
/// The lines of what goes that the question shows.
const HEAD_LINES: usize = 12;
/// The characters of a line of the head that the question shows.
const HEAD_WIDTH: usize = 120;

/// What the user is told instead of the question: why nothing goes.
struct Told {
    what: String,
    detail: String,
}

impl Told {
    fn new(what: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            what: what.into(),
            detail: detail.into(),
        }
    }
}

impl BentermWindow {
    /// Reads the failed checks of the pull request of `task`, the one
    /// `pull_request` names or else the one the task is linked to, and
    /// the user's own review comments, then asks whether they go to the
    /// task's agent, and enters them in its pane if the user says so.
    pub fn hand_failures(
        &mut self,
        task: u64,
        pull_request: Option<(Repository, u64)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(told) = self.failures_target(task, cx) {
            tell(told, window, cx);
            return;
        }
        let github = self.github(self.shells.as_ref());
        let store = self.board_task_store();
        let read = cx.background_spawn(async move {
            let (repository, number) = match pull_request {
                Some(pull_request) => pull_request,
                None => linked_pull_request(&store, task)?,
            };
            let failures = github
                .pull_request_failures(&repository, number)
                .map_err(|error| {
                    Told::new(
                        format!("PR #{number} を読めませんでした。"),
                        format!("gh が次のように答えました: {error}"),
                    )
                })?;
            Ok::<_, Told>((number, failures))
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            let Ok(Some((answer, message))) = this.update_in(cx, |_, window, cx| {
                let (number, failures) = match read {
                    Ok(read) => read,
                    Err(told) => {
                        tell(told, window, cx);
                        return None;
                    }
                };
                if failures.checks.is_empty() {
                    let told = Told::new(
                        format!("PR #{number} に失敗した検査はありません。"),
                        "渡すものがないので、何も送っていません。",
                    );
                    tell(told, window, cx);
                    return None;
                }
                let message = message_of(number, &failures);
                let question = format!("PR #{number} の失敗した検査をエージェントに渡しますか？");
                let detail = format!(
                    "失敗した検査 {} 件と、自分が書いたレビューのコメント {} 件を送ります。\
                     大きさは {} で、先頭は次のとおりです。\n\n{}",
                    failures.checks.len(),
                    failures.own_comments.len(),
                    size(message.len()),
                    head(&message)
                );
                let buttons = [PromptButton::new(SEND), PromptButton::cancel(CANCEL)];
                let answer =
                    window.prompt(PromptLevel::Info, &question, Some(&detail), &buttons, cx);
                Some((answer, message))
            }) else {
                return;
            };
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.send_failures(task, &message, window, cx)
            });
        })
        .detach();
    }

    /// Enters `message` in the pane of the agent of `task`, if it may
    /// take it now; otherwise tells why not.
    fn send_failures(
        &mut self,
        task: u64,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (pane, view) = match self.failures_target(task, cx) {
            Ok(target) => target,
            Err(told) => return tell(told, window, cx),
        };
        // Pasted, with Enter after it in the same write, as the comments
        // on a diff are.
        if let Err(error) = view.read(cx).enter_message(message) {
            let detail = match error {
                WriteError::Full => "エージェントが入力を読んでいません。",
                WriteError::Closed => "エージェントのプログラムは終わっています。",
            };
            return tell(
                Told::new("エージェントに送れませんでした。", detail),
                window,
                cx,
            );
        }
        self.owe_turn(pane, &view, cx);
        cx.notify();
    }

    /// The pane of the agent of `task`, if the agent may be sent to now.
    fn failures_target(
        &self,
        task: u64,
        cx: &mut Context<Self>,
    ) -> Result<(PaneId, Entity<TerminalView>), Told> {
        let Some((pane, view)) = self.task_agent(task, cx) else {
            return Err(Told::new(
                "タスクのエージェントに渡せません。",
                "タスクのペインにエージェントがいません。",
            ));
        };
        // What the terminal holds of its program is shown to the
        // detector before its state is read.
        view.update(cx, |view, cx| view.observe_program(cx));
        let terminal = view.read(cx);
        if terminal.has_exited() {
            return Err(Told::new(
                "エージェントに渡せません。",
                "エージェントのプログラムは終わっています。",
            ));
        }
        if let AgentState::Waiting(_) = terminal.agent_status().state {
            return Err(Told::new(
                "エージェントが確認待ちなので、渡しません。",
                "いま送ると、最後の Enter が確認に答えてしまいます。\
                 エージェントのペインで先に答えてから、もう一度押してください。",
            ));
        }
        if terminal.user_is_typing() {
            return Err(Told::new(
                "エージェントのペインに送っていない入力があるので、渡しません。",
                "ペインの入力を送るか消してから、もう一度押してください。",
            ));
        }
        Ok((pane, view))
    }
}

/// The pull request the task `task` is linked to.
fn linked_pull_request(
    store: &benterm_task::TaskStore,
    task: u64,
) -> Result<(Repository, u64), Told> {
    let not_known = || {
        Told::new(
            "タスクの PR が分からないので、渡せません。",
            "Progress タブのかんばんが PR を読むのを待ってから、もう一度押してください。",
        )
    };
    let tasks = store.tasks().map_err(|_| not_known())?;
    let link = tasks
        .into_iter()
        .find(|known| known.id == task)
        .and_then(|known| known.pull_request)
        .ok_or_else(not_known)?;
    let repository = Repository::parse(&link.repository).map_err(|_| not_known())?;
    Ok((repository, link.number))
}

/// What goes to the agent for `failures` of the pull request `number`.
fn message_of(number: u64, failures: &PullRequestFailures) -> String {
    let checks: Vec<benterm_task::FailedCheckLog> = failures
        .checks
        .iter()
        .map(|check| benterm_task::FailedCheckLog {
            name: check.name.clone(),
            url: check.url.clone(),
            log: check.log.clone(),
        })
        .collect();
    let comments: Vec<benterm_task::OwnComment> = failures
        .own_comments
        .iter()
        .map(|comment| benterm_task::OwnComment {
            path: comment.path.clone(),
            line: comment.line,
            body: comment.body.clone(),
        })
        .collect();
    benterm_task::failures_message(number, &checks, &comments)
}

/// The first lines of `message`, each cut to a width the question has.
fn head(message: &str) -> String {
    let mut lines: Vec<String> = message
        .lines()
        .take(HEAD_LINES)
        .map(|line| {
            let mut chars = line.chars();
            let cut: String = chars.by_ref().take(HEAD_WIDTH).collect();
            if chars.next().is_some() {
                format!("{cut}…")
            } else {
                cut
            }
        })
        .collect();
    if message.lines().count() > HEAD_LINES {
        lines.push("…".to_owned());
    }
    lines.join("\n")
}

/// `bytes` as the question says it.
fn size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} バイト")
    } else {
        format!("{:.1} KiB", bytes as f64 / 1024.)
    }
}

/// Tells the user `told` in a dialog that only closes.
fn tell(told: Told, window: &mut Window, cx: &mut Context<BentermWindow>) {
    let _answer = window.prompt(
        PromptLevel::Info,
        &told.what,
        Some(&told.detail),
        &[PromptButton::ok(OK)],
        cx,
    );
}
