//! The config in use, as the theme the views draw with and the messages
//! the user should see about the config file.

use std::io;
use std::path::{Path, PathBuf};

use benterm_config::{
    Appearance, AttentionSettings, AutoIssueSettings, BotWorkSettings, ConfigEvent, ConfigWatcher,
    FontZoom, KeySetting, Layout, Loaded, PtyLogSettings, Role, Roles, RolesWatcher, StallSettings,
    TaskAgent, Warning, WorktreeSettings, config_path, load_file, load_roles,
};
use futures::channel::mpsc::{UnboundedReceiver, unbounded};

use crate::auto_issues::AutoRepositories;
use crate::theme::Theme;

/// Follows the events of the config file.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The theme of each appearance of macOS.
    light_theme: Theme,
    dark_theme: Theme,
    /// The size of the terminal's text, as the keys have changed it from
    /// the size of the file. Both themes draw with it.
    font_zoom: FontZoom,
    /// Which of the two themes is drawn with.
    appearance: benterm_config::AppearanceSetting,
    /// The appearance of macOS, as the window last told it.
    system: Appearance,
    /// Read when a terminal starts; a change applies to later terminals.
    pty_log: PtyLogSettings,
    /// Read at every save of the session.
    scrollback_lines: usize,
    /// Read when a task is made; a task keeps the place it was made at.
    worktrees: WorktreeSettings,
    default_task_agent: Option<TaskAgent>,
    /// The layouts of the file, before their roles are checked.
    layouts: Vec<Layout>,
    /// The layout New Task opens with.
    default_task_layout: Option<String>,
    /// The repositories listed for work on their issues, as written.
    auto_issues: AutoIssueSettings,
    /// What the last check of `auto_issues` found.
    auto_repositories: AutoRepositories,
    /// The limits on the workers of the bots. Read before each start.
    bot_work: BotWorkSettings,
    /// Read at every look for stalled agents.
    stall: StallSettings,
    /// Whether each row of the session list is one line. Read at every
    /// drawing of the list.
    compact_session_rows: bool,
    /// Whether the rows of the sessions and the bots have icons. Read at
    /// every drawing of the lists.
    session_icons: bool,
    /// Whether the shelf under the title bar has the cards of the
    /// sessions and bots. Read at every drawing of the window.
    crew_shelf: bool,
    /// Whether the rack of discs takes the place of the Workspaces part
    /// of the sidebar. Read at every drawing of the window.
    workspace_rack: bool,
    /// Whether things on the screen may move (`[ui] motion`).
    motion: bool,
    /// Whether the line around the window tells of what waits or failed
    /// (`[ui] window_edge`). Read at every drawing of the window.
    window_edge: bool,
    /// Whether the app checks the reports of agents. Read when a
    /// terminal starts.
    report_check: bool,
    /// Whether the socket API asks every request for a credential.
    /// Read when the app starts and at every save of the file.
    ipc_restricted: bool,
    /// What each state of an agent does. Read at every change of an
    /// agent's state.
    attention: AttentionSettings,
    /// Problems with the config in use.
    warnings: Vec<Warning>,
    /// Why the last saved file was not used, until a file is used again.
    rejected: Option<Warning>,
    /// Why the file is not watched, if it is not.
    not_watched: Option<String>,
    /// The roles of the roles directory, in order of name.
    roles: Vec<Role>,
    /// The files of the roles directory that are not roles.
    role_warnings: Vec<Warning>,
    /// The `[keys]` of the file. Read when the window opens and at every
    /// save of the file.
    keys: Vec<KeySetting>,
    /// What binding `keys` found wrong, or put in place of the app's own.
    key_messages: Vec<String>,
    /// The config file, when the settings come from one.
    file: Option<PathBuf>,
    /// The settings as the settings screen shows them.
    shown: Vec<benterm_config::ShownSection>,
}

impl Settings {
    pub fn new(loaded: Loaded) -> Self {
        Self {
            shown: benterm_config::shown_settings(&loaded.config),
            font_zoom: FontZoom::new(loaded.config.terminal.font.size),
            light_theme: Theme::from_config(&loaded.config.for_appearance(Appearance::Light)),
            dark_theme: Theme::from_config(&loaded.config.for_appearance(Appearance::Dark)),
            appearance: loaded.config.ui.appearance,
            // The colors of today until the window tells its appearance.
            system: Appearance::Dark,
            pty_log: loaded.config.pty_log,
            scrollback_lines: loaded.config.session.scrollback_lines,
            worktrees: loaded.config.worktrees,
            default_task_agent: loaded.config.tasks.default_agent,
            layouts: loaded.config.layouts,
            default_task_layout: loaded.config.tasks.layout,
            auto_issues: loaded.config.auto_issues,
            auto_repositories: AutoRepositories::default(),
            bot_work: loaded.config.bot_work,
            stall: loaded.config.stall,
            compact_session_rows: loaded.config.ui.compact_session_rows,
            session_icons: loaded.config.ui.session_icons,
            crew_shelf: loaded.config.ui.crew_shelf,
            workspace_rack: loaded.config.ui.workspace_rack,
            motion: loaded.config.ui.motion,
            window_edge: loaded.config.ui.window_edge,
            report_check: loaded.config.report.enabled,
            ipc_restricted: loaded.config.ipc.restricted,
            attention: loaded.config.attention,
            warnings: loaded.warnings,
            rejected: None,
            not_watched: None,
            roles: Vec::new(),
            role_warnings: Vec::new(),
            keys: loaded.config.keys,
            key_messages: Vec::new(),
            file: None,
        }
    }

    /// The settings in use, as the settings screen shows them.
    pub fn shown(&self) -> &[benterm_config::ShownSection] {
        &self.shown
    }

    /// The config file, when the settings come from one.
    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// The roles the window can start, in order of name.
    pub fn roles(&self) -> &[Role] {
        &self.roles
    }

    pub(crate) fn default_task_agent(&self) -> Option<&TaskAgent> {
        self.default_task_agent.as_ref()
    }

    /// The layouts the window can open: those of the file whose roles
    /// are all there.
    pub fn layouts(&self) -> Vec<Layout> {
        benterm_config::usable_layouts(&self.layouts, &self.roles).0
    }

    /// The layout New Task opens with, if it can be opened.
    pub(crate) fn default_task_layout(&self) -> Option<&str> {
        self.default_task_layout.as_deref()
    }

    pub(crate) fn auto_issues(&self) -> &AutoIssueSettings {
        &self.auto_issues
    }

    pub(crate) fn bot_work(&self) -> &BotWorkSettings {
        &self.bot_work
    }

    pub(crate) fn auto_repositories(&self) -> &AutoRepositories {
        &self.auto_repositories
    }

    pub(crate) fn set_auto_repositories(&mut self, checked: AutoRepositories) {
        self.auto_repositories = checked;
    }

    /// Leaves no repository to use until the next check is done. What the
    /// last one said stays, so the bar does not flicker.
    pub(crate) fn clear_auto_repositories(&mut self) {
        self.auto_repositories.repositories.clear();
        self.auto_repositories.listed.clear();
    }

    /// Takes the roles of the roles directory as it is now.
    pub fn set_roles(&mut self, roles: Roles) {
        self.roles = roles.roles;
        self.role_warnings = roles.warnings;
    }

    pub fn theme(&self) -> &Theme {
        let shown = match self.appearance {
            benterm_config::AppearanceSetting::System => self.system,
            benterm_config::AppearanceSetting::Light => Appearance::Light,
            benterm_config::AppearanceSetting::Dark => Appearance::Dark,
        };
        match shown {
            Appearance::Light => &self.light_theme,
            Appearance::Dark => &self.dark_theme,
        }
    }

    /// Changes the size of the terminal's text by `change`, for this
    /// window only and until the app quits. Returns whether the theme
    /// changed.
    pub fn change_font_size(&mut self, change: impl FnOnce(&mut FontZoom) -> bool) -> bool {
        let changed = change(&mut self.font_zoom);
        self.set_font_size();
        changed
    }

    fn set_font_size(&mut self) {
        let size = self.font_zoom.size();
        self.light_theme.terminal.font_size = size;
        self.dark_theme.terminal.font_size = size;
    }

    /// Draws both appearances with the built-in theme `name` and the
    /// colors of the file over it, until the file is saved. The file is
    /// read as it is now and not changed. Returns whether the theme
    /// changed.
    pub fn try_theme(&mut self, name: &str) -> bool {
        let text = self
            .file
            .as_deref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .unwrap_or_default();
        let config = benterm_config::parse_with_theme(&text, name).config;
        let before = self.theme().clone();
        self.light_theme = Theme::from_config(&config.for_appearance(Appearance::Light));
        self.dark_theme = Theme::from_config(&config.for_appearance(Appearance::Dark));
        self.set_font_size();
        self.theme() != &before
    }

    /// Takes the appearance of macOS. Returns whether the theme changed.
    pub fn set_system_appearance(&mut self, system: Appearance) -> bool {
        let before = self.theme().clone();
        self.system = system;
        self.theme() != &before
    }

    /// Whether and where to record the PTY log of a terminal.
    pub fn pty_log(&self) -> &PtyLogSettings {
        &self.pty_log
    }

    /// How many rows of each pane are saved with the session and shown
    /// again at the next start; 0 for none.
    pub fn scrollback_lines(&self) -> usize {
        self.scrollback_lines
    }

    /// The directory the worktrees of tasks go under, for the home
    /// directory `home`.
    pub fn worktree_root(&self, home: Option<&Path>) -> Option<std::path::PathBuf> {
        self.worktrees.root(home)
    }

    /// Whether the worktrees of tasks that are done are cleaned up by
    /// themselves, and after how long as candidates.
    pub fn worktree_cleanup(&self) -> (bool, std::time::Duration) {
        let minutes = self.worktrees.clean_up_after_minutes as u64;
        (
            self.worktrees.clean_up,
            std::time::Duration::from_secs(minutes * 60),
        )
    }

    /// How long an agent at work may go with neither its screen nor its
    /// files changing before it is marked as stalled.
    pub fn stall_threshold(&self) -> std::time::Duration {
        self.stall.threshold()
    }

    /// Whether each row of the session list is one line (`[ui]
    /// compact_session_rows`).
    pub fn compact_session_rows(&self) -> bool {
        self.compact_session_rows
    }

    /// Whether the rows of the sessions have the marks of their sessions,
    /// and the rows of the bots a disc behind their pictures (`[ui]
    /// session_icons`). The shelf asks for them too.
    pub fn session_icons(&self) -> bool {
        self.session_icons || self.crew_shelf
    }

    /// Whether the shelf under the title bar has the cards of the
    /// sessions and bots (`[ui] crew_shelf`).
    pub fn crew_shelf(&self) -> bool {
        self.crew_shelf
    }

    /// Whether the rack of discs takes the place of the Workspaces part
    /// of the sidebar (`[ui] workspace_rack`).
    pub fn workspace_rack(&self) -> bool {
        self.workspace_rack
    }

    /// Whether things on the screen may move: `[ui] motion` is on and
    /// macOS is not set to reduce motion.
    pub fn motion(&self) -> bool {
        self.motion && !crate::motion::system_reduces_motion()
    }

    /// Whether the line around the window tells of what waits for the
    /// user or failed (`[ui] window_edge`).
    pub fn window_edge(&self) -> bool {
        self.window_edge
    }

    /// Whether the app checks the reports of agents (`[report]
    /// enabled`).
    pub fn checks_reports(&self) -> bool {
        self.report_check
    }

    /// Whether the socket API asks every request for a credential
    /// (`[ipc] restricted`).
    pub fn restricts_ipc(&self) -> bool {
        self.ipc_restricted
    }

    /// What each state of an agent does (`[attention.*]`).
    pub fn attention(&self) -> &AttentionSettings {
        &self.attention
    }

    /// Takes an event of the config file. Returns whether the theme
    /// changed.
    pub fn apply(&mut self, event: ConfigEvent) -> bool {
        match event {
            ConfigEvent::Applied(loaded) => {
                self.rejected = None;
                self.shown = benterm_config::shown_settings(&loaded.config);
                self.warnings = loaded.warnings;
                let before = self.theme().clone();
                let config = &loaded.config;
                self.light_theme = Theme::from_config(&config.for_appearance(Appearance::Light));
                self.dark_theme = Theme::from_config(&config.for_appearance(Appearance::Dark));
                self.font_zoom.follow(config.terminal.font.size);
                self.set_font_size();
                self.appearance = config.ui.appearance;
                self.pty_log = loaded.config.pty_log;
                self.scrollback_lines = loaded.config.session.scrollback_lines;
                self.worktrees = loaded.config.worktrees;
                self.default_task_agent = loaded.config.tasks.default_agent;
                self.layouts = loaded.config.layouts;
                self.default_task_layout = loaded.config.tasks.layout;
                self.auto_issues = loaded.config.auto_issues;
                self.bot_work = loaded.config.bot_work;
                self.stall = loaded.config.stall;
                self.compact_session_rows = loaded.config.ui.compact_session_rows;
                self.session_icons = loaded.config.ui.session_icons;
                self.crew_shelf = loaded.config.ui.crew_shelf;
                self.workspace_rack = loaded.config.ui.workspace_rack;
                self.motion = loaded.config.ui.motion;
                self.window_edge = loaded.config.ui.window_edge;
                self.report_check = loaded.config.report.enabled;
                self.ipc_restricted = loaded.config.ipc.restricted;
                self.attention = loaded.config.attention;
                self.keys = loaded.config.keys;
                self.theme() != &before
            }
            ConfigEvent::Rejected(warning) => {
                self.rejected = Some(warning);
                false
            }
        }
    }

    /// The `[keys]` of the file in use.
    pub fn keys(&self) -> &[KeySetting] {
        &self.keys
    }

    /// Takes what binding the keys found to tell.
    pub(crate) fn set_key_messages(&mut self, messages: Vec<String>) {
        self.key_messages = messages;
    }

    /// Records that saving the file will not change anything.
    pub fn not_watched(&mut self, error: &io::Error) {
        self.not_watched = Some(format!(
            "changes to the config file are not applied until restart: {error}"
        ));
    }

    /// What to tell the user, most important first.
    pub fn messages(&self) -> Vec<String> {
        let rejected = self
            .rejected
            .iter()
            .map(|w| format!("{w}. The previous settings stay in use."));
        rejected
            .chain(self.not_watched.iter().cloned())
            .chain(self.warnings.iter().map(Warning::to_string))
            .chain(self.role_warnings.iter().map(Warning::to_string))
            .chain(
                benterm_config::usable_layouts(&self.layouts, &self.roles)
                    .1
                    .iter()
                    .map(Warning::to_string),
            )
            .chain(self.auto_repositories.left_out.iter().cloned())
            .chain(self.key_messages.iter().cloned())
            .collect()
    }
}

/// Where a window gets its settings: the config at startup and the events
/// of each later save.
pub struct ConfigFeed {
    pub(crate) settings: Settings,
    pub(crate) events: Option<UnboundedReceiver<ConfigEvent>>,
    /// Kept alive as long as the window that watches.
    pub(crate) watcher: Option<ConfigWatcher>,
    /// The roles after each change of the roles directory.
    pub(crate) role_events: Option<UnboundedReceiver<Roles>>,
    pub(crate) roles_watcher: Option<RolesWatcher>,
}

impl ConfigFeed {
    /// The default settings, never changing.
    pub fn defaults() -> Self {
        Self::new(Loaded::default())
    }

    /// Fixed settings, never changing.
    pub fn new(loaded: Loaded) -> Self {
        Self {
            settings: Settings::new(loaded),
            events: None,
            watcher: None,
            role_events: None,
            roles_watcher: None,
        }
    }

    /// The settings of the file at `path`, followed as the file is saved,
    /// and the roles of the `roles` directory beside it, followed as the
    /// directory changes. If the file cannot be watched, it is read once
    /// and the reason is one of the messages.
    pub fn watch(path: &Path) -> Self {
        let (sender, events) = unbounded();
        let on_event = move |event| {
            // The receiver is gone only after the window has closed.
            let _ = sender.unbounded_send(event);
        };
        let mut feed = match ConfigWatcher::start(path, on_event) {
            Ok((watcher, loaded)) => Self {
                events: Some(events),
                watcher: Some(watcher),
                ..Self::new(loaded)
            },
            Err(error) => {
                let mut feed = Self::new(load_file(path));
                feed.settings.not_watched(&error);
                feed
            }
        };
        feed.settings.file = Some(path.to_owned());
        let roles = path.parent().unwrap_or(Path::new(".")).join("roles");
        let (sender, role_events) = unbounded();
        let on_change = move |roles| {
            let _ = sender.unbounded_send(roles);
        };
        match RolesWatcher::start(&roles, on_change) {
            Ok((watcher, loaded)) => {
                feed.settings.set_roles(loaded);
                feed.role_events = Some(role_events);
                feed.roles_watcher = Some(watcher);
            }
            // The config file's watcher has made the same directory, so
            // what keeps this one from being watched is rare: the roles
            // there now are still listed.
            Err(_) => feed.settings.set_roles(load_roles(&roles)),
        }
        feed
    }

    /// The file of [`config_path`], or the defaults when there is no home
    /// directory to find it in.
    pub fn user_config() -> Self {
        config_path().map_or_else(Self::defaults, |path| Self::watch(&path))
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }
}
