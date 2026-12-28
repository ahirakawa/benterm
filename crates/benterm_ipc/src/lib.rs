//! Benterm's socket protocol, server, client, and CLI. The UI implements [`App`]
//! to handle requests. The IPC crate has no GPUI dependency.

mod auth;
mod process;
mod protocol;
mod refusals;

pub use auth::{Grant, PermissionScope, PermissionTable};
pub use protocol::{
    AddIssue, AgentActivity, AgentHistory, AgentInfo, AgentList, AgentRecord, AgentShown,
    AgentSpawned, AgentStateChanged, AgentTarget, AgentsWaited, AnswerBot, AnswerTaken, ApiError,
    AskTaken, AskUser, AskedQuestion, CloseTask, ConsultBot, ConsultTaken, CreateTask,
    CreateWorkspace, DEFAULT_MAX_PEER_ROUNDS, ErrorCode, Event, InvalidServerMessage, IssueAdded,
    IssueGithub, IssueInfo, IssueList, KeyInfo, KeyList, KillAgent, ListAgents, ListIssues,
    ListKeys, ListPanes, ListTasks, Method, OpenBrowser, PaneAgentState, PaneClosed, PaneCreated,
    PaneId, PaneInfo, PaneList, PaneOutput, PermissionAsk, ReadAgent, ReadAgentHistory,
    ReadAgentState, ReadOutput, ReportAccepted, ReportChecked, ReportHook, ReportStatus,
    ReportToParent, Request, RequestError, RequestFrame, SendKeys, SendText, SendToAgent,
    ServerMessage, ShowAgent, SpawnAgent, SplitDirection, SplitPane, SubscribeAgentState,
    TaskClosed, TaskClosure, TaskCreated, TaskInfo, TaskList, UnknownReportStatus, WaitForAgents,
    WaitedAgent, WaitingFor, WorkForBot, WorkTaken, WorkspaceCreated, WorkspaceId, WorktreeLeft,
};
pub use refusals::{MAX_RECORDS as MAX_REFUSAL_RECORDS, RefusalReason, RefusalSink};
mod server;
mod socket;

pub use server::{App, ConnectionId, EVENT_BACKLOG, EventSink, Reply, Server, ServerLimits};
pub use socket::{
    AGENT_NAME_ENV, CONTROL_TOKEN_ENV, MAILBOX_DIR_ENV, PANE_ID_ENV, PANE_TOKEN_ENV,
    PARENT_PANE_ID_ENV, SOCKET_ENV, default_socket_path, remove_dead_sockets, socket_path,
    state_dir,
};
mod report_check;

pub use report_check::REPORT_CHECK_ENV;
mod client;

pub use client::{Client, ClientError};
pub mod cli;
pub mod open_url;
pub mod setup;
