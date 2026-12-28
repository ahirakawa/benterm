//! The session file restores workspaces, tabs, and panes. Unknown fields are
//! discarded on write. Bump the version when losing a new field would be
//! irreversible, as with conversation, scrollback, and task associations.
//! Older builds leave unsupported versions intact.
//!
//! Tasks live separately in `benterm_task` and outlive sessions. Pane leaves
//! reference files in the adjacent `scrollback` directory. Each file is
//! replaced atomically. Save order can vary because a stale key still names
//! the same pane's content. A missing file restores an empty scrollback.
//! The adjacent agent-state history is managed by [`history`].
//!
//! [`SessionStore`] atomically replaces the session file.

mod format;
mod hints;
pub mod history;
pub mod past;
mod store;
pub mod usage;
mod window;

pub use crate::format::{
    Agent, Axis, Browser, Conversation, MAX_FILE_BYTES, MAX_PANES, Node, PaneAgent, Refused,
    RestrictedPane, Session, SessionOrder, Split, Tab, Terminal, Unusable, VERSION, Workspace,
    is_agent_name, is_page_url, new_scrollback_key,
};
pub use crate::hints::{hints_path, hints_path_from, read_hidden_hints, write_hidden_hints};
pub use crate::store::{
    MAX_SCROLLBACK_BYTES, Opened, SessionStore, Ticket, open, session_path, session_path_from,
};
pub use crate::window::{WindowPlace, WindowRect, WindowState};
