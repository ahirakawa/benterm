//! TOML theme and settings shared by the app and renderer, independent of GPUI
//! and the terminal core.

mod attention;
mod auto_issues;
mod bot_work;
mod builtin_themes;
mod color;
mod file;
mod font_zoom;
mod ipc;
mod keys;
mod layout;
mod look;
mod pty_log;
mod read;
mod reload;
mod report;
mod role;
mod schema;
mod session;
mod shown;
mod stall;
mod theme_import;
mod watch;
mod window;
mod worktrees;

pub use attention::{
    Alerts, AttentionSettings, AttentionState, CommandAlerts, CommandWhen, PermissionAlerts,
};
pub use auto_issues::{AutoIssueSettings, AutoRepository};
pub use bot_work::{
    BOT_WORK_MINUTES_RANGE, BOT_WORK_PER_DAY_RANGE, BOT_WORK_PULL_REQUESTS_RANGE,
    BOT_WORK_RUNNING_RANGE, BotWorkSettings,
};
pub use builtin_themes::{BuiltinTheme, builtin_theme, builtin_themes};
pub use color::{ColorError, Rgba};
pub use file::{config_path, config_path_from, load_file};
pub use font_zoom::FontZoom;
pub use ipc::IpcSettings;
pub use keys::KeySetting;
pub use layout::{Layout, LayoutPane, LayoutSplit, LayoutTree, usable_layouts};
pub use look::{CardColors, Shape};
pub use pty_log::PtyLogSettings;
pub use read::{Loaded, Problem, Warning, load, parse, parse_with_theme};
pub use reload::{ConfigEvent, Reloader};
pub use report::ReportSettings;
pub use role::{
    Agent, Role, Roles, RolesWatcher, codex_takes_no_daemon, fit_codex_launch, load_roles,
    roles_dir, roles_dir_from, worker_rules_file, worker_rules_line,
};
pub use schema::{
    Appearance, AppearanceSetting, BoardColors, ButtonColors, ClipboardWrite, Colors, Config,
    DiffColors, FONT_SIZE_RANGE, Font, InputColors, LINE_HEIGHT_RANGE, PADDING_RANGE, Palette,
    PaneColors, Scheme, SidebarColors, StatusColors, StatusbarColors, TabColors, TaskAgent,
    TaskSettings, TerminalColors, TerminalSettings, TitlebarColors, UiSettings, setting_keys,
};
pub use session::{SCROLLBACK_LINES_RANGE, SessionSettings};
pub use shown::{ShownSection, ShownSetting, shown_settings};
pub use stall::{STALL_SECONDS_RANGE, StallSettings};
pub use theme_import::{ImportedTheme, ThemeFormat, import_theme, import_theme_for};
pub use watch::ConfigWatcher;
pub use window::WindowSettings;
pub use worktrees::{CLEAN_UP_MINUTES_RANGE, WorktreeSettings};
