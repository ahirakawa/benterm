//! TOML theme and settings shared by the app and renderer, independent of GPUI
//! and the terminal core.

mod attention;
mod auto_issues;
mod color;
mod file;
mod ipc;
mod keys;
mod pty_log;
mod read;
mod reload;
mod report;
mod role;
mod schema;
mod session;
mod stall;
mod theme_import;
mod watch;
mod window;
mod worktrees;

pub use attention::{Alerts, AttentionSettings, AttentionState};
pub use auto_issues::{AutoIssueSettings, AutoRepository};
pub use color::{ColorError, Rgba};
pub use file::{config_path, config_path_from, load_file};
pub use ipc::IpcSettings;
pub use keys::KeySetting;
pub use pty_log::PtyLogSettings;
pub use read::{Loaded, Problem, Warning, load, parse};
pub use reload::{ConfigEvent, Reloader};
pub use report::ReportSettings;
pub use role::{
    Agent, Role, Roles, RolesWatcher, codex_takes_no_daemon, fit_codex_launch, load_roles,
    roles_dir, roles_dir_from, worker_rules_file, worker_rules_line,
};
pub use schema::{
    BoardColors, ButtonColors, Colors, Config, DiffColors, FONT_SIZE_RANGE, Font, InputColors,
    LINE_HEIGHT_RANGE, PADDING_RANGE, Palette, PaneColors, SidebarColors, StatusColors,
    StatusbarColors, TabColors, TaskAgent, TaskSettings, TerminalColors, TerminalSettings,
    TitlebarColors, UiSettings, setting_keys,
};
pub use session::{SCROLLBACK_LINES_RANGE, SessionSettings};
pub use stall::{STALL_SECONDS_RANGE, StallSettings};
pub use theme_import::{ImportedTheme, ThemeFormat, import_theme};
pub use watch::ConfigWatcher;
pub use window::WindowSettings;
pub use worktrees::WorktreeSettings;
