//! The kanban of the progress board: which column each task is in.
//!
//! A task moves by itself, from what the window recorded: the changes
//! of the states of the agents in the task's panes, and the comments of
//! the review that went to them. Nothing comes from GitHub.

use std::collections::HashMap;

use benterm_github::{Checks, ChecksSummary, PullRequest, PullRequestState};
use benterm_session::history::{Record, State};
use benterm_task::Worktree;

use crate::work_state::WorkState;

/// The columns, left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Column {
    /// No agent has done anything in the task's panes yet.
    NotStarted,
    /// An agent of the task works, waits for an answer, or stopped on
    /// an error.
    AgentWorking,
    /// Every agent of the task finished its turn or went away: the
    /// changes wait for the user.
    AwaitingReview,
    Done,
}

impl Column {
    pub const ALL: [Column; 4] = [
        Self::NotStarted,
        Self::AgentWorking,
        Self::AwaitingReview,
        Self::Done,
    ];

    /// The name at the top of the column.
    pub fn label(self) -> &'static str {
        match self {
            Self::NotStarted => "Not started",
            Self::AgentWorking => "Agent working",
            Self::AwaitingReview => "Awaiting review",
            Self::Done => "Done",
        }
    }
}

/// What happened in a pane of a task.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Happening {
    Working,
    Waiting,
    Error,
    TurnEnded,
    AgentLeft,
    ReviewSent,
}

impl Happening {
    /// What a record of the agents' history tells, if anything.
    pub fn of_record(record: &Record) -> Option<Self> {
        if record.agent.is_none() {
            return Some(Self::AgentLeft);
        }
        match record.state {
            State::Working => Some(Self::Working),
            State::Waiting(_) => Some(Self::Waiting),
            State::Error => Some(Self::Error),
            State::Done => Some(Self::TurnEnded),
            // Nothing showed what the agent does yet.
            State::Unknown => None,
        }
    }

    /// Whether the agent is at the task after this, rather than done
    /// with it for now.
    fn at_work(self) -> bool {
        match self {
            Self::Working | Self::Waiting | Self::Error | Self::ReviewSent => true,
            Self::TurnEnded | Self::AgentLeft => false,
        }
    }
}

/// A happening in a pane, by the pane's key in the history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub at_ms: u64,
    pub pane: String,
    pub happening: Happening,
}

/// The happenings in the panes `panes` of a task: those of `records`,
/// and the comments that went at the times in `sends`, by the pane's
/// key. Oldest first.
pub fn events(records: &[Record], panes: &[String], sends: &[(String, u64)]) -> Vec<Event> {
    let ours = |pane: &String| panes.contains(pane);
    let recorded = records
        .iter()
        .filter(|record| ours(&record.key))
        .filter_map(|record| {
            Some(Event {
                at_ms: record.at_ms,
                pane: record.key.clone(),
                happening: Happening::of_record(record)?,
            })
        });
    let sent = sends
        .iter()
        .filter(|(pane, _)| ours(pane))
        .map(|(pane, at_ms)| Event {
            at_ms: *at_ms,
            pane: pane.clone(),
            happening: Happening::ReviewSent,
        });
    let mut events: Vec<Event> = recorded.chain(sent).collect();
    // Stable, so that of two at the same time the record comes first.
    events.sort_by_key(|event| event.at_ms);
    events
}

/// The column of a task, from whether it is closed and from what
/// happened in its panes.
pub fn column(closed: bool, events: &[Event]) -> Column {
    if closed {
        return Column::Done;
    }
    if events.is_empty() {
        return Column::NotStarted;
    }
    // The last happening of each pane.
    let mut last: HashMap<&str, Happening> = HashMap::new();
    for event in events {
        last.insert(&event.pane, event.happening);
    }
    if last.values().any(|happening| happening.at_work()) {
        Column::AgentWorking
    } else {
        Column::AwaitingReview
    }
}

/// Comments of the review that went to the agent of a task's pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sent {
    /// The pane's key in the history.
    pub pane: String,
    pub at_ms: u64,
    pub comments: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardTask {
    pub id: u64,
    pub name: String,
    /// The name of the repository's folder.
    pub repository: String,
    /// What became of the worktree, once the task is closed.
    pub closed: Option<Worktree>,
    /// Whether a workspace of the window shows the task now.
    pub in_workspace: bool,
    /// The keys in the history of the panes of the task's workspace.
    pub panes: Vec<String>,
    /// Oldest first.
    pub sends: Vec<Sent>,
}

/// A task as the kanban shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub task: u64,
    pub name: String,
    pub column: Column,
    pub state: WorkState,
    /// What the line under the name says after the state; empty when
    /// there is nothing more to say.
    pub meta: String,
    /// Whether there is a workspace to go to from the card.
    pub in_workspace: bool,
    /// Whether the task is closed with its worktree and branch kept, so
    /// that they can be removed from the card.
    pub worktree_kept: bool,
    /// Whether the task's worktree can be cleaned up: its pull request is
    /// merged, and nothing in it would be lost.
    pub cleanable: bool,
    /// The key of the pane the card tells about, whose terminal it goes
    /// to; none while no agent has done anything.
    pub pane: Option<String>,
    /// How the checks of the task's pull request came out, which `meta`
    /// says in words; none while it is not read or has none.
    pub checks: ChecksSummary,
}

impl Card {
    /// The word of the state, first in the line under the name.
    pub fn state_label(&self) -> &'static str {
        match self.state {
            WorkState::Idle => Column::NotStarted.label(),
            state => state.label(),
        }
    }
}

/// How many comments of the review went to the agents.
fn comments_sent(comments: usize) -> String {
    format!("コメント {comments}件を送信済み")
}

/// The agents of `panes`, each once, by what `records` had last of them.
fn agents<'a>(panes: impl IntoIterator<Item = &'a str>, records: &[Record]) -> String {
    let mut agents: Vec<&'static str> = Vec::new();
    for pane in panes {
        let agent = records
            .iter()
            .rev()
            .filter(|record| record.key == pane)
            .find_map(|record| record.agent)
            .map_or("agent", |agent| agent.id());
        if !agents.contains(&agent) {
            agents.push(agent);
        }
    }
    agents.join(" + ")
}

/// The card of `task`, from the records of the agents' history, oldest
/// first, at `now_ms`.
pub fn card(task: &BoardTask, records: &[Record], now_ms: u64) -> Card {
    let sends: Vec<(String, u64)> = task
        .sends
        .iter()
        .map(|sent| (sent.pane.clone(), sent.at_ms))
        .collect();
    let events = events(records, &task.panes, &sends);
    let column = column(task.closed.is_some(), &events);
    // The pane where something happened last, or the one at work that
    // most needs the user.
    let last = events.last().map(|event| event.pane.clone());
    let (state, meta, pane) = match column {
        Column::NotStarted => (WorkState::Idle, task.repository.clone(), last),
        Column::AgentWorking => at_work(task, records, &events, now_ms),
        Column::AwaitingReview => {
            let mut meta = agents(events.iter().map(|event| event.pane.as_str()), records);
            let comments: usize = task.sends.iter().map(|sent| sent.comments).sum();
            if comments > 0 {
                meta = format!("{meta} · {}", comments_sent(comments));
            }
            (WorkState::AwaitingReview, meta, last)
        }
        Column::Done => {
            let worktree = match task.closed {
                Some(Worktree::Removed) => "removed",
                _ => "kept",
            };
            (WorkState::Done, format!("worktree {worktree}"), last)
        }
    };
    Card {
        task: task.id,
        name: task.name.clone(),
        column,
        state,
        meta,
        in_workspace: task.in_workspace,
        worktree_kept: task.closed == Some(Worktree::Kept),
        cleanable: false,
        pane,
        checks: ChecksSummary::None,
    }
}

/// Puts the pull request of the task on `card`: its number, its state,
/// and its checks first in the line, and a merged one in Done.
pub fn with_pull_request(card: &mut Card, pr: &PullRequest) {
    let status = match pr.state {
        PullRequestState::Draft => "draft",
        PullRequestState::Open => "open",
        PullRequestState::Closed => "closed",
        PullRequestState::Merged => {
            card.column = Column::Done;
            card.state = WorkState::Done;
            "merged"
        }
    };
    let checks = checks_label(&pr.checks)
        .map(|label| format!(" · {label}"))
        .unwrap_or_default();
    card.meta = format!("PR #{} {status}{checks} · {}", pr.number, card.meta);
    card.checks = pr.checks.summary();
}

/// What the line under the name of a card says of a worktree that can
/// be cleaned up.
pub const CLEANABLE: &str = "ready to clean up";

/// The button of the kanban that cleans up every worktree that can be.
pub const CLEAN_UP_WORKTREES: &str = "Clean Up Worktrees";

/// Marks `card` as that of a task whose worktree can be cleaned up.
pub fn as_cleanable(card: &mut Card) {
    card.cleanable = true;
    card.meta = match card.meta.as_str() {
        "" => CLEANABLE.to_owned(),
        meta => format!("{meta} · {CLEANABLE}"),
    };
}

/// The button that hands the failed checks of a task's pull request to
/// its agent, on its card and in the details of its issue.
pub const HAND_FAILURES: &str = "失敗した検査をエージェントに渡す";

/// Whether `card` offers to hand the failed checks of its task's pull
/// request to the agent: some failed, and an agent is at work in the
/// task's workspace.
pub fn hands_failures(card: &Card) -> bool {
    matches!(card.checks, ChecksSummary::Failing(_)) && card.in_workspace && card.pane.is_some()
}

/// The checks of a pull request in a few words; none when it has none.
pub fn checks_label(checks: &Checks) -> Option<String> {
    match checks.summary() {
        ChecksSummary::None => None,
        ChecksSummary::Passing => Some("検査 成功".to_owned()),
        ChecksSummary::Pending => Some("検査 実行中".to_owned()),
        ChecksSummary::Failing(failed) => Some(format!("検査 {failed}件失敗")),
    }
}

/// The names of the failed checks of a pull request; none when no name
/// of one was read.
pub fn failed_checks_line(checks: &Checks) -> Option<String> {
    (!checks.failed_names.is_empty())
        .then(|| format!("失敗した検査: {}", checks.failed_names.join(", ")))
}

/// The state and the line of a task whose agents are at work: the agents,
/// what the one that most needs the user does, and the pane it is in.
fn at_work(
    task: &BoardTask,
    records: &[Record],
    events: &[Event],
    now_ms: u64,
) -> (WorkState, String, Option<String>) {
    // The last event of each pane at work, in the order the panes
    // first come up.
    let mut last: Vec<&Event> = Vec::new();
    for event in events {
        match last.iter_mut().find(|kept| kept.pane == event.pane) {
            Some(kept) => *kept = event,
            None => last.push(event),
        }
    }
    last.retain(|event| event.happening.at_work());
    let urgency = |happening: Happening| match happening {
        Happening::Waiting => 0,
        Happening::Error => 1,
        Happening::Working => 2,
        _ => 3,
    };
    let Some(first) = last.iter().min_by_key(|event| urgency(event.happening)) else {
        return (WorkState::Working, String::new(), None);
    };
    let minutes = now_ms.saturating_sub(first.at_ms) / 60_000;
    let since = format!("{minutes} min");
    let (state, what) = match first.happening {
        Happening::Waiting => (WorkState::Waiting, since),
        Happening::Error => (WorkState::Error, since),
        Happening::Working => (WorkState::Working, since),
        _ => {
            let comments = task
                .sends
                .iter()
                .rev()
                .find(|sent| sent.pane == first.pane && sent.at_ms == first.at_ms)
                .map_or(0, |sent| sent.comments);
            (WorkState::Working, comments_sent(comments))
        }
    };
    let agents = agents(last.iter().map(|event| event.pane.as_str()), records);
    let meta = format!("{agents} · {what}");
    (state, meta, Some(first.pane.clone()))
}
