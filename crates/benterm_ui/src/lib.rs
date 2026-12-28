//! GPUI views for Benterm.

mod agent_feed;
mod agent_graph;
mod agent_history;
mod agent_watch;
mod agents;
pub mod answer_copy;
pub mod attention;
pub mod auto_issues;
pub mod bot_commands;
mod bot_consult;
mod bot_schedule;
mod bot_work;
mod bots;
pub mod browser;
mod character;
pub mod checked_reports;
pub mod command_match;
mod command_palette;
mod context_menu;
pub mod crew_shelf;
pub mod design;
pub mod diff_view;
mod file_browser;
pub mod file_preview;
pub mod file_tree;
mod font_size;
pub mod github_links;
pub mod graph;
mod hand_failures;
mod hints;
mod icons;
pub mod ime;
pub mod input;
pub mod ipc;
mod issue_api;
pub mod issue_capture;
pub mod issue_graph;
pub mod issue_graph_view;
pub mod kanban;
mod key_help;
pub mod keymap;
pub mod layout;
mod layouts;
pub mod links;
pub mod local_issue_form;
pub mod local_issue_marks;
pub mod local_issues;
pub mod login_env;
mod look_around;
pub mod mailbox;
mod main_view;
pub mod markdown;
mod marked_issues;
mod memory_history;
pub mod menu;
mod motion;
pub mod name_editor;
mod needs_you;
mod notification_list;
mod pane_area;
mod pane_grid;
mod pane_history;
pub mod pane_search;
pub mod past_conversations;
mod peek;
pub mod pickup_list;
pub mod program_icon;
mod progress_board;
mod quit;
pub mod recording;
pub mod redraw_stats;
mod reopen;
mod report_panel;
pub mod review;
mod roles;
pub mod selection;
pub mod session;
mod session_list;
pub mod session_rows;
pub mod settings;
mod settings_view;
mod sidebar;
pub mod sidebar_rows;
mod stall;
mod tab_group;
mod tab_panes;
mod task_form;
mod tasks;
mod terminal_pictures;
pub mod terminal_search;
mod terminal_view;
pub mod theme;
mod themes;
pub mod timeline;
pub mod titlebar;
pub mod toast;
pub mod tooltip;
mod usage;
pub mod viewport;
mod window_edge;
pub mod work_state;
mod workspace_rack;
mod worktree_cleanup;

use std::path::{Path, PathBuf};
use std::rc::Rc;

use benterm_config::{Appearance, ConfigEvent};
use benterm_layout::{
    PaneId, SplitDirection, WorkspaceColor, WorkspaceError, WorkspaceId, WorkspaceList,
};
use benterm_terminal::PtyConfig;
use futures::StreamExt;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext, Bounds, Context, Entity, EntityId, FontWeight, InteractiveElement,
    IntoElement, MouseButton, ParentElement, Render, Styled, Subscription, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowOptions, div, px, size,
};

use crate::browser::BrowserError;
use crate::name_editor::{NameEditor, NameEditorEvent};

pub use crate::agent_feed::{AgentFeed, FeedListener};
pub use crate::agent_watch::{AgentListener, AgentNews, AgentStatus};
pub use crate::agents::AgentRow;
pub use crate::command_palette::{
    CommandPalette, SelectNextCommand, SelectPreviousCommand, ShownCommand, ToggleCommandPalette,
};

pub use crate::bot_work::{BOT_WORK_INTERVAL, ResumeWork, StopAllWork};
pub use crate::bots::{BOT_ROLE_NOTE, BOTS_EMPTY_TOOLTIP, BotForm, NewBot};
pub use crate::context_menu::{ContextMenu, MenuItemShown};
pub use crate::crew_shelf::{SHELF_BOTS_HINT, SHELF_NEEDS_YOU_NOTE, ToggleCrewShelf};
pub use crate::file_browser::{FileBrowser, FileReader, FsReader, ToggleFileBrowser};
pub use crate::hints::start_hints;
pub use crate::issue_capture::{CaptureIssue, IssueCapture};
pub use crate::issue_graph_view::{
    EpicReader, EpicTarget, IssueGraphView, NewLocalChildIssue, NewLocalEpic, OpenAllLocalIssues,
    OpenEpic, OpenLocalEpic, OpenLocalIssues, OpenRepositoryIssues,
};
pub use crate::key_help::{CloseKeys, KeyHelpView, ShowKeys, ShownKeyGroup};
pub use crate::layouts::OpenLayout;
pub use crate::main_view::{
    MainView, ShowTerminals, ToggleDiff, ToggleIssues, ToggleProgressBoard,
};
pub use crate::memory_history::{
    CloseMemoryHistory, NextMemoryVersion, PreviousMemoryVersion, RestoreMemoryVersion,
};
pub use crate::needs_you::{CloseNeedsYou, NeedsYou, OpenNeedsYou};
pub use crate::notification_list::{
    CloseNotifications, NotificationList, OpenNotification, SelectNextNotification,
    SelectPreviousNotification, ShowNotifications, ShownNotification,
};
pub use crate::pane_grid::{
    EqualizePanes, FirstPane, FocusDown, FocusLeft, FocusRight, FocusUp, PaneGrid, PaneGridEvent,
    PaneHeader, ResizeDown, ResizeLeft, ResizeRight, ResizeUp, RestoredPanes, SavedPane,
    SpawnTerminal, SplitDown, SplitRight, ToggleZoom,
};
pub use crate::pane_search::{PaneSearch, PaneSearchResult, SearchAllPanes};
pub use crate::past_conversations::{
    ForkConversation, PastConversations, ShowPastConversations, ShownConversation,
    ToggleRepositoryFilter,
};
pub use crate::peek::{ClosePeek, OpenPeekAsTab, PeekNextAgent};
pub use crate::progress_board::{BoardMode, ProgressBoard};
pub use crate::reopen::ReopenClosed;
pub use crate::report_panel::{CloseReport, OpenReport};
pub use crate::roles::LaunchRole;
pub use crate::session_list::{CloseSession, FocusReply, Unsent};
use crate::settings::{ConfigFeed, Settings};
pub use crate::settings_view::{CloseSettings, SettingsView, ShowSettings};
pub use crate::sidebar::directory_label;
pub use crate::sidebar::{
    CloseWorkspace, FocusSidebar, NewWorkspace, RenameWorkspace, SelectNextWorkspace,
    SelectPreviousWorkspace, ShownWorkspace, ToggleSidebarCollapse,
};
pub use crate::stall::StallMark;
pub use crate::tab_group::{
    Close, CloseOtherTabs, GotoTab, MoveToTab, MoveToTabOfItsOwn, NewTab, RenameTab, SelectLastTab,
    SelectNextTab, SelectPreviousTab, TabGroup, TabGroupEvent,
};
pub use crate::tab_panes::TabPaneRow;
pub use crate::task_form::{TaskForm, TaskFormValues};
pub use crate::tasks::{IssueAgentState, NewTask, TaskRow};
pub use crate::terminal_search::{FindNext, FindPrevious, OpenSearch};
use crate::terminal_view::hsla;
pub use crate::terminal_view::{
    Copy, EnterCopyMode, Paste, SYNC_UPDATE_TIMEOUT, StartedTerminal, TerminalEvent, TerminalView,
    ToggleOutputFold,
};
pub use crate::themes::TryTheme;
pub use crate::usage::{CloseUsage, ShowUsage, ShownLimit, ShownUsage, UsageView};
pub use crate::worktree_cleanup::CLEANUP_INTERVAL;

/// The application name shown to the user.
pub const APP_NAME: &str = "Benterm";

/// Binds the app's keys. Every one of them has command held, which is
/// what keeps them apart from the keys that go to the program.
pub fn bind_keys(cx: &mut App) {
    bots::bind_keys(cx);
    browser::bind_keys(cx);
    command_palette::bind_keys(cx);
    context_menu::bind_keys(cx);
    crew_shelf::bind_keys(cx);
    file_browser::bind_keys(cx);
    font_size::bind_keys(cx);
    issue_capture::bind_keys(cx);
    key_help::bind_keys(cx);
    settings_view::bind_keys(cx);
    main_view::bind_keys(cx);
    menu::bind_keys(cx);
    name_editor::bind_keys(cx);
    needs_you::bind_keys(cx);
    memory_history::bind_keys(cx);
    local_issue_form::bind_keys(cx);
    local_issue_marks::bind_keys(cx);
    pane_grid::bind_keys(cx);
    pane_history::bind_keys(cx);
    pane_search::bind_keys(cx);
    notification_list::bind_keys(cx);
    past_conversations::bind_keys(cx);
    usage::bind_keys(cx);
    peek::bind_keys(cx);
    report_panel::bind_keys(cx);
    progress_board::bind_keys(cx);
    reopen::bind_keys(cx);
    diff_view::bind_keys(cx);
    issue_graph_view::bind_keys(cx);
    session_list::bind_keys(cx);
    sidebar::bind_keys(cx);
    tab_group::bind_keys(cx);
    task_form::bind_keys(cx);
    terminal_search::bind_keys(cx);
    terminal_view::bind_keys(cx);
    workspace_rack::bind_keys(cx);
    // What the settings put over.
    keymap::remember_defaults(cx);
}

/// What a workspace holds in a window: its tabs.
struct WorkspaceTabs {
    tabs: Entity<TabGroup>,
    /// The number of the task the workspace shows, if it shows one. A
    /// workspace that stays when its task is closed shows none.
    task: std::cell::Cell<Option<u64>>,
    /// The pane whose program made the workspace with `task.create`,
    /// which the workspace is a child of while that pane is open.
    parent: std::cell::Cell<Option<PaneId>>,
    /// The window follows the events of the tabs and redraws the sidebar
    /// when they change.
    _subscriptions: [Subscription; 2],
}

/// A workspace whose name is being typed.
struct Renaming {
    id: WorkspaceId,
    editor: Entity<NameEditor>,
    _subscriptions: [Subscription; 2],
}

/// The root view of a Benterm window: the sidebar with its workspaces, the
/// tabs of the selected workspace, and a bar above them for problems with
/// the config file.
pub struct BentermWindow {
    workspaces: WorkspaceList<WorkspaceTabs>,
    /// Starts the first terminal of a workspace made from the window, and
    /// the terminals opened in it later.
    spawn: SpawnTerminal,
    renaming: Option<Renaming>,
    sidebar: sidebar::SidebarState,
    palette: Option<command_palette::OpenPalette>,
    /// The search of all panes, while it is open.
    pane_search: Option<pane_search::OpenPaneSearch>,
    /// The line that writes a local issue down, while it is open.
    capture: Option<issue_capture::OpenCapture>,
    /// The list of the notifications shown, while it is open.
    notification_list: Option<notification_list::OpenNotificationList>,
    /// The list of past conversations, while it is open.
    past_conversations: Option<past_conversations::OpenPastConversations>,
    /// The usage of the agents, while it is shown.
    usage: Option<usage::OpenUsage>,
    /// The key help, while it is shown.
    key_help: Option<key_help::OpenKeyHelp>,
    /// The settings screen, while it is shown.
    settings_view: Option<settings_view::OpenSettingsView>,
    /// Where the agents keep the transcripts the list reads.
    transcript_roots: answer_copy::TranscriptRoots,
    /// The right-click menu, while it is open.
    context_menu: Option<context_menu::OpenContextMenu>,
    files: Option<file_browser::OpenFileBrowser>,
    /// What the pane area shows, chosen with the tabs above it.
    main_view: MainView,
    /// The progress board, once it has been shown.
    board: Option<main_view::OpenBoard>,
    /// The diff of a task, once it has been shown.
    diff: Option<main_view::OpenDiff>,
    /// The Epic and child-issue graph, once it has been shown.
    issues: Option<main_view::OpenIssues>,
    /// The floating Open Epic prompt, while it is open.
    epic_prompt: Option<issue_graph_view::OpenEpicPrompt>,
    /// Whether the question before quitting is open.
    asking_to_quit: bool,
    /// The GitHub reader a test has set for the Issues tab. Without one,
    /// the tab reads with `gh` on the panes' `PATH`.
    epic_reader: Option<std::sync::Arc<dyn issue_graph_view::EpicReader>>,
    /// The reader of the linked issues of GitHub a test has set.
    linked_reader: Option<std::sync::Arc<dyn github_links::LinkedIssueReader>>,
    /// A press on the empty part of the window's top row, which moves the
    /// window when the mouse moves.
    window_drag: benterm_layout::titlebar::WindowDrag,
    /// The peek at an agent, while it is open.
    peek: Option<peek::OpenPeek>,
    /// The panel of a checked report, while it is open.
    report_panel: Option<report_panel::OpenPanel>,
    /// The answers chosen and the reply written in the panel of each
    /// report, kept while the panel is closed.
    report_answers: std::collections::HashMap<PaneId, report_panel::KeptAnswers>,
    settings: Settings,
    /// What the window's background was last set to. The window opens
    /// opaque, and a draw sets it again when the settings change it.
    background_appearance: WindowBackgroundAppearance,
    /// The user closed the bar; it opens again on the next change.
    dismissed: bool,
    /// Saves the session, if this window's session is saved.
    session: Option<session::SessionSaver>,
    /// Why a saved session was not made again, or why this one is not
    /// saved, until the bar is closed.
    session_notice: Option<String>,
    /// Why the app has no socket API, until the bar is closed.
    socket_notice: Option<String>,
    /// What the bar says of the last fork of a conversation.
    fork_notice: Option<String>,
    /// The agents started over the socket API; see [`agents`].
    agents: agents::Agents,
    /// The messages and the closed agents of the board's graph.
    graph: agent_graph::AgentGraph,
    /// The panes that need the user, and how the user is told.
    attention: attention::WindowAttention,
    agent_history: agent_history::AgentRecorder,
    /// The panes the user was in, for Back and Forward.
    pane_history: benterm_layout::PaneHistory,
    sessions: session_list::Sessions,
    /// The shelf of the sessions and bots under the title bar.
    shelf: crew_shelf::Shelf,
    /// The rack of the workspaces at the left.
    rack: workspace_rack::RackState,
    /// What starts the terminals of the agents, if the window has its
    /// panes started by [`ipc::open_window`].
    shells: Option<Rc<ipc::Shells>>,
    /// The last report of each pane that its Stop hook checked; see
    /// [`checked_reports`].
    checked_reports: std::collections::HashMap<PaneId, checked_reports::CheckedReport>,
    /// Why a role did not start, until the bar is closed.
    role_notice: Option<String>,
    /// The built-in theme tried from the palette and the line that keeps
    /// it, until the bar is closed or the file is saved.
    theme_notice: Option<String>,
    /// Why the programs start with the app's own environment and not the
    /// one of the user's shell, until the bar is closed.
    login_env_notice: Option<String>,
    /// The tasks, and the form for a new one while it is open.
    tasks: tasks::Tasks,
    /// The marks the user gave local issues.
    issue_marks: std::sync::Arc<benterm_task::MarkStore>,
    /// The marked issues handed to the bots; see
    /// [`BentermWindow::hand_marked_issues`].
    handed_issues: marked_issues::Handing,
    /// The bots, and the form of one while it is open.
    bots: bots::Bots,
    /// The workers the app started and their reports; see
    /// [`BentermWindow::record_worker`].
    worker_reports: benterm_task::WorkerReports,
    /// The questions of the bots, and the list of what waits for the
    /// user while it is open.
    needs_you: needs_you::NeedsYouState,
    /// The history of the bots' memory, and its list while it is open.
    memory_history: memory_history::MemoryHistoryState,
    /// The work the bots asked for; see [`BentermWindow::work_for_bot`].
    bot_work: bot_work::WorkQueue,
    /// The worktrees of tasks that are done, to clean up.
    worktree_cleanup: worktree_cleanup::WorktreeCleanup,
    /// The panes and tabs the user closed, to open again.
    closed: reopen::Closed,
    /// Drops the closed pane or tab kept longest when its time is up.
    closed_expiry: Option<gpui::Task<()>>,
    /// The agents at work, watched for whether they have stalled.
    stalls: stall::WindowStalls,
    /// The check of the repositories of `[auto_issues]` that runs, or the
    /// last one.
    auto_check: Option<gpui::Task<()>>,
    /// The marked issues of those repositories.
    pickups: pickup_list::Pickups,
    /// Watches the config file for as long as the window is open.
    _watcher: Option<benterm_config::ConfigWatcher>,
    /// Watches the roles directory for as long as the window is open.
    _roles_watcher: Option<benterm_config::RolesWatcher>,
}

impl BentermWindow {
    /// The credentials of the socket API, while the window serves it.
    pub fn ipc_permissions(&self) -> Option<benterm_ipc::PermissionTable> {
        self.shells.as_ref()?.permissions().cloned()
    }

    /// A window whose first pane is `first`, drawn with the settings of
    /// `feed` and following its later events. `spawn` starts the
    /// terminals of the panes, tabs and workspaces opened later.
    pub fn new(
        first: FirstPane,
        spawn: SpawnTerminal,
        feed: ConfigFeed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut feed = feed;
        feed.settings
            .set_system_appearance(system_appearance(window.appearance()));
        let theme = feed.settings().theme().clone();
        let first = Self::workspace_tabs_with(first, spawn.clone(), theme, window, cx);
        Self::with_workspaces(WorkspaceList::new(None, first), spawn, feed, window, cx)
    }

    /// A window showing `workspaces`, drawn with the settings of `feed`
    /// and following its later events.
    fn with_workspaces(
        workspaces: WorkspaceList<WorkspaceTabs>,
        spawn: SpawnTerminal,
        feed: ConfigFeed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let ConfigFeed {
            mut settings,
            events,
            watcher,
            role_events,
            roles_watcher,
        } = feed;
        if let Some(mut role_events) = role_events {
            cx.spawn(async move |this, cx| {
                while let Some(roles) = role_events.next().await {
                    if this
                        .update(cx, |this, cx| this.apply_roles(roles, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        // The keys of the settings over the app's own, before the menu
        // bar shows them.
        settings.set_key_messages(keymap::apply(settings.keys(), cx));
        // The menu bar lists the roles of the window that came last.
        cx.set_menus(menu::menus_with(settings.roles(), &settings.layouts()));
        if let Some(mut events) = events {
            cx.spawn(async move |this, cx| {
                while let Some(event) = events.next().await {
                    if this
                        .update(cx, |this, cx| this.apply_config(event, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        // The pane in view changes when the window comes to the front or
        // goes to the back.
        cx.observe_window_activation(window, Self::look).detach();
        // The colors follow the light and dark appearance of macOS.
        cx.observe_window_appearance(window, |this, window, cx| {
            this.follow_appearance(system_appearance(window.appearance()), cx);
        })
        .detach();
        let theme_before = settings.theme().clone();
        settings.set_system_appearance(system_appearance(window.appearance()));
        let appearance_changed = settings.theme() != &theme_before;
        let mut this = Self {
            workspaces,
            spawn,
            renaming: None,
            sidebar: sidebar::SidebarState::new(cx),
            palette: None,
            pane_search: None,
            capture: None,
            notification_list: None,
            past_conversations: None,
            usage: None,
            key_help: None,
            settings_view: None,
            transcript_roots: answer_copy::TranscriptRoots::from_env(),
            context_menu: None,
            files: None,
            main_view: MainView::Terminals,
            board: None,
            diff: None,
            issues: None,
            asking_to_quit: false,
            epic_prompt: None,
            epic_reader: None,
            linked_reader: None,
            window_drag: Default::default(),
            peek: None,
            report_panel: None,
            report_answers: Default::default(),
            settings,
            background_appearance: WindowBackgroundAppearance::Opaque,
            dismissed: false,
            session: None,
            session_notice: None,
            socket_notice: None,
            fork_notice: None,
            checked_reports: std::collections::HashMap::new(),
            agents: agents::Agents::default(),
            graph: agent_graph::AgentGraph::default(),
            attention: attention::WindowAttention::default(),
            agent_history: agent_history::AgentRecorder::default(),
            pane_history: benterm_layout::PaneHistory::default(),
            sessions: session_list::Sessions::default(),
            shelf: crew_shelf::Shelf::default(),
            rack: workspace_rack::RackState::default(),
            shells: None,
            role_notice: None,
            theme_notice: None,
            login_env_notice: None,
            tasks: tasks::Tasks::default(),
            issue_marks: std::sync::Arc::default(),
            handed_issues: marked_issues::Handing::default(),
            bots: bots::Bots::default(),
            worker_reports: benterm_task::WorkerReports::default(),
            needs_you: needs_you::NeedsYouState::default(),
            memory_history: memory_history::MemoryHistoryState::default(),
            bot_work: bot_work::WorkQueue::default(),
            worktree_cleanup: worktree_cleanup::WorktreeCleanup::default(),
            closed: reopen::Closed::default(),
            closed_expiry: None,
            stalls: Self::watch_stalls(cx),
            auto_check: None,
            pickups: pickup_list::Pickups::default(),
            _watcher: watcher,
            _roles_watcher: roles_watcher,
        };
        this.init_mailbox(cx);
        this.check_auto_repositories(cx);
        // The workspaces were made before the appearance was known.
        if appearance_changed {
            this.spread_theme(cx);
        }
        this
    }

    fn workspace_tabs_with(
        first: FirstPane,
        spawn: SpawnTerminal,
        theme: theme::Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> WorkspaceTabs {
        let tabs = cx.new(|cx| TabGroup::new(first, spawn, theme, window, cx));
        Self::workspace_tabs_of(tabs, window, cx)
    }

    /// What a workspace holds for `tabs`, whose events the window follows.
    fn workspace_tabs_of(
        tabs: Entity<TabGroup>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> WorkspaceTabs {
        let events = cx.subscribe_in(&tabs, window, |this, tabs, event, window, cx| {
            this.on_tabs_event(tabs.entity_id(), event.clone(), window, cx);
        });
        // A row of the sidebar says how many tabs its workspace has.
        let changes = cx.observe(&tabs, |_, _, cx| cx.notify());
        WorkspaceTabs {
            tabs,
            task: std::cell::Cell::new(None),
            parent: std::cell::Cell::new(None),
            _subscriptions: [events, changes],
        }
    }

    /// The workspaces from top to bottom.
    pub fn workspaces(&self) -> Vec<WorkspaceId> {
        self.workspaces.ids()
    }

    /// The selected workspace, the one whose tabs are shown.
    pub fn selected_workspace(&self) -> WorkspaceId {
        self.workspaces.selected()
    }

    pub fn workspace_name(&self, id: WorkspaceId) -> Option<String> {
        self.workspaces.get(id).map(|w| w.name().to_owned())
    }

    /// What a workspace is shown by: the name it was given, or, for one
    /// nobody named, the directory of the first shell of its first tab,
    /// wherever that shell is now.
    pub fn workspace_label(&self, id: WorkspaceId, cx: &App) -> Option<String> {
        let workspace = self.workspaces.get(id)?;
        if workspace.is_named() {
            return Some(workspace.name().to_owned());
        }
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        Some(self.workspace_folder(id, cx).map_or_else(
            || workspace.name().to_owned(),
            |directory| sidebar::directory_label(&directory, home.as_deref()),
        ))
    }

    /// The folder a workspace is shown by: the directory of the first
    /// shell of its first tab. `None` for a workspace with a name the
    /// user gave, and when the directory is not known.
    pub(crate) fn workspace_folder(&self, id: WorkspaceId, cx: &App) -> Option<PathBuf> {
        let workspace = self.workspaces.get(id)?;
        if workspace.is_named() {
            return None;
        }
        let tabs = workspace.content().tabs.read(cx);
        tabs.tabs()
            .first()
            .and_then(|tab| tabs.grid(*tab))
            .and_then(|grid| {
                // The first pane that is a terminal: a browser has no
                // directory.
                let grid = grid.read(cx);
                let first = grid
                    .panes()
                    .into_iter()
                    .find_map(|pane| grid.terminal(pane))?;
                first.read(cx).working_directory()
            })
    }

    /// Which of the theme's workspace colors the icon of a workspace has.
    pub fn workspace_color(&self, id: WorkspaceId) -> Option<WorkspaceColor> {
        self.workspaces.get(id).map(|w| w.color())
    }

    pub fn workspace_tabs(&self, id: WorkspaceId) -> Option<Entity<TabGroup>> {
        self.workspaces.get(id).map(|w| w.content().tabs.clone())
    }

    /// The tabs of the selected workspace.
    pub fn tabs(&self) -> &Entity<TabGroup> {
        &self.workspaces.selected_workspace().content().tabs
    }

    /// The panes of the selected tab.
    pub fn grid(&self, cx: &App) -> Entity<PaneGrid> {
        self.tabs().read(cx).selected_grid().clone()
    }

    /// The terminal of the focused pane of the selected tab. Only for a
    /// pane that is known to have one; see
    /// [`focused_terminal`](Self::focused_terminal).
    pub fn terminal(&self, cx: &App) -> Entity<TerminalView> {
        self.focused_terminal(cx)
            .expect("the focused pane has a terminal")
    }

    /// The terminal of the focused pane of the selected tab, if the pane
    /// has one: a browser pane does not.
    pub fn focused_terminal(&self, cx: &App) -> Option<Entity<TerminalView>> {
        let grid = self.grid(cx);
        let grid = grid.read(cx);
        grid.terminal(grid.focused()).cloned()
    }

    /// Opens a browser pane that shows the page at `url`, or no page
    /// without one, and returns the pane.
    ///
    /// The pane is split off pane `beside`, in whichever workspace and
    /// tab that is, towards `direction`; without `beside`, off the
    /// focused pane of the selected tab. With `focus`, the tab of the new
    /// pane is shown and the pane gets the keyboard, as when the user
    /// opens it; without, the selection and the keyboard stay where they
    /// are, as when a program does.
    pub fn open_browser(
        &mut self,
        url: Option<&str>,
        beside: Option<PaneId>,
        direction: SplitDirection,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<PaneId, BrowserError> {
        if url.is_some_and(|url| !browser::is_page_url(url)) {
            return Err(BrowserError::NotAPage);
        }
        let place = match beside {
            Some(pane) => Some(
                self.locate(pane.get(), cx)
                    .ok_or(BrowserError::UnknownPane)?,
            ),
            None => None,
        };
        let grid = match &place {
            Some(place) => place.grid.clone(),
            None => self.grid(cx),
        };
        let shown = pane_area::pane_area(window, cx).unwrap_or_default();
        let new = grid.update(cx, |grid, cx| {
            let beside = beside.unwrap_or_else(|| grid.focused());
            grid.open_browser(beside, direction, url, shown, window, cx)
        })?;
        if focus {
            if let Some(place) = place {
                self.select_workspace(place.workspace, window, cx);
                let tab = place.tab;
                place
                    .tabs
                    .update(cx, |tabs, cx| tabs.select(tab, window, cx));
            }
            self.show_terminals(cx);
            grid.update(cx, |grid, cx| grid.focus(new, window, cx));
        }
        Ok(new)
    }

    /// Adds a workspace at the bottom whose first pane is `first`.
    /// `spawn` starts the terminals opened in it later, so a workspace can
    /// have a working directory of its own. Without a `name` the workspace
    /// is numbered. The selection and the keyboard stay where they are.
    pub fn add_workspace(
        &mut self,
        name: Option<&str>,
        first: FirstPane,
        spawn: SpawnTerminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> WorkspaceId {
        let theme = self.settings.theme().clone();
        let tabs = Self::workspace_tabs_with(first, spawn, theme, window, cx);
        cx.notify();
        self.workspaces.add(name, tabs)
    }

    /// Makes a workspace with a new shell at the bottom, and selects it.
    pub fn new_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_workspace_in(None, window, cx);
    }

    /// Makes a workspace with a new shell at the bottom, started in
    /// `directory` if there is one, and selects it.
    fn new_workspace_in(
        &mut self,
        directory: Option<&Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let size = pane_area::terminal_size(window, self.settings.theme(), cx);
        let theme = &self.settings.theme().terminal;
        let first = match FirstPane::start(&self.spawn, theme, directory, size) {
            Ok(first) => first,
            Err(error) => {
                eprintln!("benterm: could not start a terminal for the new workspace: {error}");
                return;
            }
        };
        let id = self.add_workspace(None, first, self.spawn.clone(), window, cx);
        self.select_workspace(id, window, cx);
    }

    /// Opens the folder a `benterm://` URL names in a new workspace, as
    /// a new workspace of the user's: nothing of the URL but the folder
    /// reaches the shell. A URL that asks for anything else opens nothing
    /// and says why in a notification.
    pub fn open_url(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        match benterm_ipc::open_url::folder_to_open(url) {
            Ok(folder) => {
                self.new_workspace_in(Some(&folder), window, cx);
                window.activate_window();
            }
            Err(error) => {
                eprintln!("benterm: refused a benterm:// URL: {error:?}");
                self.show_refused_url(&error, cx);
            }
        }
    }

    /// Selects a workspace and gives the keyboard to the focused pane of
    /// its selected tab.
    pub fn select_workspace(
        &mut self,
        id: WorkspaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspaces.select(id).is_ok() {
            if self.main_view() == MainView::ProgressBoard {
                self.show_view(MainView::ProgressBoard, window, cx);
                self.show_title(window, cx);
                cx.notify();
            } else {
                self.focus_selected(window, cx);
            }
        }
    }

    /// Gives the keyboard to the selected workspace and redraws. The tabs
    /// answer with their title, which the window takes. A name being typed
    /// is given up, as the keyboard leaves its field. The pane area shows
    /// the panes again, if it showed another view.
    fn focus_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.renaming = None;
        self.show_terminals(cx);
        self.tabs()
            .clone()
            .update(cx, |tabs, cx| tabs.focus_selected(window, cx));
        cx.notify();
    }

    /// Closes a workspace with all its tabs. With the last workspace the
    /// window closes.
    pub fn close_workspace(
        &mut self,
        id: WorkspaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.workspaces.get(id) else {
            return;
        };
        // The keyboard moves on only if it was in what closes: in one of
        // the workspace's panes, or in the field for its name.
        let renamed = self.renaming() == Some(id);
        let had_focus = renamed || workspace.content().tabs.read(cx).has_focus(window, cx);
        let task = workspace.content().task.get();
        self.forget_closed_in(id, cx);
        self.remember_task_panes(id, cx);
        match self.workspaces.close(id) {
            Ok(_) => {
                self.workspace_of_task_closed(task);
                self.sync_board(cx);
                if had_focus {
                    self.focus_selected(window, cx);
                } else {
                    self.show_title(window, cx);
                    cx.notify();
                }
            }
            Err(WorkspaceError::LastWorkspace) => {
                // A child started to outlive its parent outlives the last
                // pane too: the window stays, with the child in the
                // workspace's only tab. Its session is kept and saved as
                // that of any window.
                if let Some(lone) = self.agents.take_outliving() {
                    // The workspace stays for the child, and is no
                    // task's any more.
                    self.workspaces
                        .selected_workspace()
                        .content()
                        .task
                        .set(None);
                    self.workspace_of_task_closed(task);
                    let tabs = self.tabs().clone();
                    tabs.update(cx, |tabs, cx| tabs.replace_with_adopted(lone, window, cx));
                    self.renaming = None;
                    cx.notify();
                    return;
                }
                self.workspace_of_task_closed(task);
                // What the user closed does not come back at the next start.
                self.clear_session();
                window.remove_window()
            }
            Err(_) => {}
        }
    }

    /// Gives a workspace another name.
    pub fn rename_workspace(
        &mut self,
        id: WorkspaceId,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), WorkspaceError> {
        self.workspaces.rename(id, name)?;
        // A pane's node has the name of its workspace.
        self.sync_graph(cx);
        cx.notify();
        Ok(())
    }

    /// The workspace whose name is being typed, if one is.
    pub fn renaming(&self) -> Option<WorkspaceId> {
        self.renaming.as_ref().map(|renaming| renaming.id)
    }

    /// What is in the field for the name now.
    pub fn renaming_text(&self, cx: &App) -> Option<String> {
        self.renaming
            .as_ref()
            .map(|renaming| renaming.editor.read(cx).text().to_owned())
    }

    /// Puts a field in the place of a workspace's name and gives it the
    /// keyboard. Enter takes the name, Escape or leaving the field keeps
    /// the old one. A workspace whose name is already being typed keeps
    /// its field and what is in it.
    pub fn start_renaming(&mut self, id: WorkspaceId, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming() == Some(id) {
            return;
        }
        let Some(workspace) = self.workspaces.get(id) else {
            return;
        };
        let theme = self.settings.theme().sidebar.clone();
        let editor = cx.new(|cx| NameEditor::new(workspace.name(), theme, cx));
        let events = cx.subscribe_in(&editor, window, |this, _, event, window, cx| {
            let name = match event {
                NameEditorEvent::Confirmed(name) => Some(name.as_str()),
                NameEditorEvent::Cancelled => None,
            };
            this.finish_renaming(name, window, cx);
        });
        let focus = editor.read(cx).focus_handle().clone();
        let field = editor.entity_id();
        // The keyboard went somewhere else, which whoever moved it has
        // taken care of. An older field going away is not this one.
        let blur = cx.on_blur(&focus, window, move |this, _, cx| {
            if this
                .renaming
                .as_ref()
                .is_some_and(|renaming| renaming.editor.entity_id() == field)
            {
                this.renaming = None;
                cx.notify();
            }
        });
        self.renaming = Some(Renaming {
            id,
            editor,
            _subscriptions: [events, blur],
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Ends the typing of a name, with the name to take if there is one,
    /// and gives the keyboard back to the terminal. A name that cannot be
    /// one, such as an empty one, leaves the old name.
    fn finish_renaming(&mut self, name: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(renaming) = self.renaming.take() else {
            return;
        };
        if let Some(name) = name {
            let _ = self.workspaces.rename(renaming.id, name);
        }
        self.focus_selected(window, cx);
    }

    fn workspace_of(&self, tabs: EntityId) -> Option<WorkspaceId> {
        self.workspaces
            .iter()
            .find(|w| w.content().tabs.entity_id() == tabs)
            .map(|w| w.id())
    }

    /// The window's title is that of the selected workspace.
    fn show_title(&self, window: &mut Window, cx: &App) {
        window.set_window_title(&self.tabs().read(cx).window_title(cx));
    }

    fn on_tabs_event(
        &mut self,
        tabs: EntityId,
        event: TabGroupEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.workspace_of(tabs) else {
            return;
        };
        match event {
            TabGroupEvent::TitleChanged => {
                if id == self.workspaces.selected() {
                    self.show_title(window, cx);
                }
            }
            TabGroupEvent::Notified(pane, notification) => {
                self.take_notification(pane, notification, window, cx);
            }
            TabGroupEvent::CommandFinished(pane, command) => {
                self.take_command_end(pane, command, window, cx);
            }
            TabGroupEvent::Emptied => self.close_workspace(id, window, cx),
            TabGroupEvent::MenuRequested(pane, position) => {
                let target = context_menu::MenuTarget::Pane(pane);
                self.open_context_menu(target, position, window, cx);
            }
            TabGroupEvent::TabMenuRequested(tab, position) => {
                let target = context_menu::MenuTarget::Tab(id, tab);
                self.open_context_menu(target, position, window, cx);
            }
            TabGroupEvent::OpenUrl(pane, url) => self.open_link(pane, &url, window, cx),
            TabGroupEvent::OpenPath(pane, path) => {
                self.open_path_in_file_browser(pane, path, window, cx);
            }
            TabGroupEvent::StartupFailed(pane, failure) => {
                self.show_startup_failure(pane, &failure, cx);
            }
            TabGroupEvent::PaneClosed { tab, pane, place } => {
                self.keep_closed_pane(id, tab, pane, place, cx);
            }
            TabGroupEvent::TabClosed {
                tab,
                position,
                name,
            } => self.keep_closed_tab(id, tab, position, name.as_deref(), cx),
        }
        // The selected tab or its focused pane may have changed.
        self.look(window, cx);
    }

    pub fn apply_config(&mut self, event: ConfigEvent, cx: &mut Context<Self>) {
        let theme_changed = self.settings.apply(event);
        // The file's colors are drawn again.
        self.theme_notice = None;
        self.check_auto_repositories(cx);
        // A saved change of the keys applies at once, and the menu bar
        // shows the keys in effect.
        let key_messages = keymap::apply(self.settings.keys(), cx);
        self.settings.set_key_messages(key_messages);
        cx.set_menus(menu::menus_with(
            self.settings.roles(),
            &self.settings.layouts(),
        ));
        if let Some(shells) = &self.shells {
            // For the panes opened from now on.
            shells.report_check.set(self.settings.checks_reports());
            // Every pane has its credential already, so the check can
            // come on or go off for the requests from now on.
            if let Some(permissions) = shells.permissions() {
                permissions.set_restricted(self.settings.restricts_ipc());
            }
        }
        if theme_changed {
            self.spread_theme(cx);
        }
        // The badge may count other states now.
        self.show_badge(cx);
        self.dismissed = false;
        cx.notify();
    }

    /// Takes the appearance of macOS, and draws everything with its
    /// colors when they are other colors.
    pub fn follow_appearance(&mut self, system: Appearance, cx: &mut Context<Self>) {
        if self.settings.set_system_appearance(system) {
            self.spread_theme(cx);
            cx.notify();
        }
    }

    /// Changes the size of the terminal's text in every pane of the
    /// window. Each pane fits its rows and columns to the new size when
    /// it is drawn, and tells its program.
    fn change_font_size(
        &mut self,
        change: impl FnOnce(&mut benterm_config::FontZoom) -> bool,
        cx: &mut Context<Self>,
    ) {
        if self.settings.change_font_size(change) {
            self.spread_theme(cx);
            cx.notify();
        }
    }

    /// Gives the theme in use to the views that keep a copy of it.
    fn spread_theme(&mut self, cx: &mut Context<Self>) {
        {
            let theme = self.settings.theme().clone();
            for workspace in self.workspaces.iter() {
                let theme = theme.clone();
                let tabs = &workspace.content().tabs;
                tabs.update(cx, |tabs, cx| tabs.set_theme(theme, cx));
            }
            if let Some(renaming) = &self.renaming {
                let theme = theme.sidebar.clone();
                renaming
                    .editor
                    .update(cx, |editor, cx| editor.set_theme(theme, cx));
            }
            self.set_session_theme(&theme.sidebar, cx);
            self.set_report_panel_theme(&theme.sidebar, cx);
        }
    }

    /// What the window's background was last set to.
    pub fn background_appearance(&self) -> WindowBackgroundAppearance {
        self.background_appearance
    }

    /// Sets the window's background to what the settings ask for, when
    /// it is not that already.
    fn sync_background_appearance(&mut self, window: &Window) {
        let wanted = if self.settings.theme().window.blurred {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Opaque
        };
        if wanted != self.background_appearance {
            window.set_background_appearance(wanted);
            BACKGROUND_APPEARANCES_SET.with_borrow_mut(|set| set.push(wanted));
            self.background_appearance = wanted;
        }
    }

    /// The messages about the config file the window shows now.
    pub fn shown_messages(&self) -> Vec<String> {
        if self.dismissed {
            Vec::new()
        } else {
            self.settings.messages()
        }
    }

    /// Closes the bar until the file is saved again.
    pub fn dismiss_messages(&mut self, cx: &mut Context<Self>) {
        // What the bar said about the session is not said again.
        self.session_notice = None;
        self.socket_notice = None;
        self.fork_notice = None;
        self.role_notice = None;
        self.theme_notice = None;
        self.bots.launch_notice = None;
        self.login_env_notice = None;
        self.tasks.notice = None;
        self.dismissed = true;
        cx.notify();
    }

    /// A temporary bar listing `messages`, with a button beside the heading
    /// of the config file that opens the file. It gives way to in-app
    /// notifications once they exist.
    fn notice_bar(
        &self,
        groups: Vec<(&'static str, Vec<String>)>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let notice = &self.settings.theme().notice;
        let close = div()
            .id("dismiss-config-messages")
            .flex_none()
            .self_start()
            .px_1()
            .cursor_pointer()
            .child("×")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.dismiss_messages(cx)),
            );
        let accent = hsla(notice.accent);
        let config_file = self.settings.file().map(Path::to_owned);
        let mut open_config = config_file.map(|path| {
            div()
                .id("open-config-file")
                .debug_selector(|| "open-config-file".into())
                .flex_none()
                .px_2()
                .rounded(px(theme::RADIUS_CONTROL))
                .border_1()
                .border_color(hsla(notice.border))
                .text_color(hsla(notice.text))
                .cursor_pointer()
                .hover(|button| button.bg(hsla(notice.border)))
                .child("Open")
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    // The system opens a file URL in the app it opens the
                    // file with.
                    if let Ok(url) = url::Url::from_file_path(&path) {
                        cx.open_url(url.as_str());
                    }
                })
        });
        // Each group of messages under its heading.
        let lines = groups.into_iter().flat_map(move |(heading, messages)| {
            let button = if heading == CONFIG_FILE_HEADING {
                open_config.take()
            } else {
                None
            };
            let heading = div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().text_color(accent).child(heading))
                .children(button);
            let lines = messages.into_iter().map(move |message| {
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .text_color(accent)
                            .font_weight(FontWeight::BOLD)
                            .child("!"),
                    )
                    .child(div().min_w_0().flex_1().overflow_hidden().child(message))
            });
            std::iter::once(heading).chain(lines)
        });
        div()
            .flex()
            .debug_selector(|| "notice-bar".into())
            .flex_none()
            .px_3()
            .py_2()
            .gap_2()
            .bg(hsla(notice.background))
            .border_b_1()
            .border_color(hsla(notice.border))
            .text_color(hsla(notice.text))
            .font_family(notice.font_family.clone())
            .text_size(px(notice.font_size))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .children(lines),
            )
            .child(close)
    }
}

/// The heading of the messages about the config file in the bar.
const CONFIG_FILE_HEADING: &str = "Config file";

impl Render for BentermWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Drawn first in every frame: the views it holds are drawn after.
        redraw_stats::frame_drawn(cx);
        terminal_pictures::frame_drawn(cx);
        let groups: Vec<_> = [
            ("Session", self.shown_session_notice().into_iter().collect()),
            (
                "Socket API",
                self.shown_socket_notice().into_iter().collect(),
            ),
            (
                "Fork Conversation",
                self.shown_fork_notice().into_iter().collect(),
            ),
            (CONFIG_FILE_HEADING, self.shown_messages()),
            ("Roles", self.role_notice.iter().cloned().collect()),
            ("Theme", self.theme_notice.iter().cloned().collect()),
            ("Bots", self.bots.launch_notice.iter().cloned().collect()),
            ("Tasks", self.shown_task_notice().into_iter().collect()),
            (
                "Shell environment",
                self.shown_login_env_notice().into_iter().collect(),
            ),
        ]
        .into_iter()
        .filter(|(_, messages): &(_, Vec<String>)| !messages.is_empty())
        .collect();
        let bar = (!groups.is_empty()).then(|| self.notice_bar(groups, cx).into_any_element());
        self.sync_background_appearance(window);
        self.check_peek(window, cx);
        browser::begin_frame(window, cx);
        let main = self.main_area(bar, window, cx);
        let top_row = self.top_row(window, cx);
        let can_fork = self.focused_fork(cx).is_some();
        let sidebar = self.sidebar_under_titlebar(window, cx);
        let root = div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .key_context(sidebar::KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &ToggleCommandPalette, window, cx| {
                this.toggle_command_palette(window, cx)
            }))
            .on_action(cx.listener(|this, _: &SearchAllPanes, window, cx| {
                this.toggle_pane_search(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &CaptureIssue, window, cx| {
                    this.open_issue_capture(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ShowNotifications, window, cx| {
                this.toggle_notification_list(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowPastConversations, window, cx| {
                this.toggle_past_conversations(window, cx)
            }))
            // Only while the focused pane has a conversation to fork, so
            // that the palette lists it only then.
            .when(can_fork, |root| {
                root.on_action(cx.listener(|this, _: &ForkConversation, window, cx| {
                    this.fork_focused(window, cx)
                }))
            })
            .on_action(cx.listener(|this, _: &ShowUsage, window, cx| this.toggle_usage(window, cx)))
            .on_action(
                cx.listener(|this, _: &ShowKeys, window, cx| this.toggle_key_help(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ShowSettings, window, cx| {
                this.toggle_settings_view(window, cx)
            }))
            .on_action(cx.listener(|this, action: &LaunchRole, window, cx| {
                this.launch_role(&action.0, window, cx)
            }))
            .on_action(cx.listener(|this, action: &TryTheme, _, cx| this.try_theme(&action.0, cx)))
            .on_action(cx.listener(|this, action: &OpenLayout, window, cx| {
                this.ask_to_open_layout(&action.0, window, cx)
            }))
            .on_action(cx.listener(|this, _: &font_size::Increase, _, cx| {
                this.change_font_size(benterm_config::FontZoom::larger, cx)
            }))
            .on_action(cx.listener(|this, _: &font_size::Decrease, _, cx| {
                this.change_font_size(benterm_config::FontZoom::smaller, cx)
            }))
            .on_action(cx.listener(|this, _: &font_size::Reset, _, cx| {
                this.change_font_size(benterm_config::FontZoom::reset, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleFileBrowser, window, cx| {
                this.toggle_file_browser(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &NewWorkspace, window, cx| this.new_workspace(window, cx)),
            )
            .on_action(cx.listener(|this, _: &NewTask, window, cx| this.open_task_form(window, cx)))
            .on_action(
                cx.listener(|this, _: &NewBot, window, cx| this.open_new_bot_form(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenNeedsYou, window, cx| this.open_needs_you(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &StopAllWork, window, cx| this.stop_bot_work(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ResumeWork, window, cx| this.resume_bot_work(window, cx)),
            )
            .on_action(cx.listener(|this, _: &CloseWorkspace, window, cx| {
                this.ask_to_close_workspace(this.selected_workspace(), window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectNextWorkspace, window, cx| {
                this.select_shown(1, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &SelectPreviousWorkspace, window, cx| {
                    this.select_shown(-1, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &FocusSidebar, window, cx| this.focus_sidebar(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleSidebarCollapse, _, cx| {
                this.toggle_sidebar_collapse(cx)
            }))
            .on_action(
                cx.listener(|this, _: &ReopenClosed, window, cx| this.reopen_closed(window, cx)),
            )
            .on_action(cx.listener(|this, _: &RenameWorkspace, window, cx| {
                this.start_renaming(this.selected_workspace(), window, cx)
            }));
        let root = self.session_list_actions(root, cx);
        let root = self.crew_shelf_actions(root, cx);
        let root = self.bot_command_actions(root, cx);
        let root = self.peek_actions(root, cx);
        let root = self.pane_history_actions(root, cx);
        let root = self.report_panel_actions(root, cx);
        let sidebar_theme = &self.settings.theme().sidebar;
        let sidebar_bg = hsla(sidebar_theme.background).opacity(sidebar_theme.background_alpha);
        self.main_view_actions(root, cx)
            .bg(sidebar_bg)
            // First, so that all else is over it.
            .children(top_row)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(sidebar)
                    .child(main)
                    .children(self.file_browser_panel(window, cx)),
            )
            .children(self.report_panel_overlay(window, cx))
            .children(self.command_palette_overlay())
            .children(self.pane_search_overlay())
            .children(self.issue_capture_overlay())
            .children(self.notification_list_overlay())
            .children(self.past_conversations_overlay())
            .children(self.usage_overlay())
            .children(self.key_help_overlay())
            .children(self.settings_view_overlay())
            .children(self.epic_prompt_overlay())
            .children(self.task_form_overlay())
            .children(self.bot_form_overlay())
            .children(self.needs_you_overlay(window, cx))
            .children(self.memory_history_overlay(window, cx))
            .children(self.toast_overlay(cx))
            .children(self.rack_list_overlay(cx))
            .children(self.rack_rename_overlay())
            .children(self.context_menu_overlay(cx))
            .children(self.window_edge(window, cx))
    }
}

thread_local! {
    /// What windows on this thread set their backgrounds to, in order.
    static BACKGROUND_APPEARANCES_SET: std::cell::RefCell<Vec<WindowBackgroundAppearance>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// What windows on this thread have set their backgrounds to, in order.
/// The test platform keeps no background, so the tests read this to
/// check that the window is told.
pub fn background_appearances_set() -> Vec<WindowBackgroundAppearance> {
    BACKGROUND_APPEARANCES_SET.with_borrow(Vec::clone)
}

pub fn window_options(cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(960.), px(640.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        // The tabs are in the title bar, level with the traffic lights.
        titlebar: Some(TitlebarOptions {
            title: Some(APP_NAME.into()),
            appears_transparent: true,
            traffic_light_position: Some(gpui::point(
                px(benterm_layout::titlebar::TRAFFIC_LIGHT_X),
                px(benterm_layout::titlebar::TRAFFIC_LIGHT_Y),
            )),
        }),
        // The window moves itself from the empty parts of its top row.
        // AppKit then holds back no click there to tell a drag from a
        // double click, which it was seen to do on macOS 27.
        app_owns_titlebar_drag: true,
        ..Default::default()
    }
}

/// Opens the main window with the user's config file and the login shell
/// in every pane, and serves the socket API for it. The window has the
/// workspaces, tabs and panes of the saved session, if there is one, and
/// saves its own. The terminals started after `login_env` has come get
/// the environment it brings; see [`login_env::start`].
pub fn open_main_window(
    login_env: Option<futures::channel::oneshot::Receiver<login_env::Taken>>,
    cx: &mut App,
) -> anyhow::Result<WindowHandle<BentermWindow>> {
    redraw_stats::start(
        redraw_stats::path_from(std::env::var_os(redraw_stats::ENV)),
        cx,
    );
    let feed = ConfigFeed::user_config();
    hints::start_hints(benterm_session::hints_path(), cx);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    // The folders an earlier version made for worktrees are made the
    // user's alone, as the ones made now are.
    if let Some(root) = feed.settings().worktree_root(home.as_deref()) {
        benterm_task::make_worktree_root_private(&root);
    }
    // The PTY log follows the settings the app started with.
    let pty_log = feed.settings().pty_log().clone();
    let start: ipc::StartTerminal = Rc::new(move |pty, theme| {
        StartedTerminal::spawn_recorded(pty, theme, &pty_log, home.as_deref())
    });
    let socket = benterm_ipc::default_socket_path();
    let session = benterm_session::session_path();
    let window =
        ipc::open_session_window(PtyConfig::login_shell(), start, socket, session, feed, cx)?;
    if let Some(taken) = login_env {
        window.update(cx, |root, window, cx| {
            root.take_login_env(taken, window, cx)
        })?;
    }
    Ok(window)
}

/// `pty`, started in `directory` if there is one, else where `pty` says.
fn in_directory(pty: &PtyConfig, directory: Option<&Path>) -> PtyConfig {
    PtyConfig {
        cwd: directory.map(Path::to_owned).or_else(|| pty.cwd.clone()),
        ..pty.clone()
    }
}

/// Opens a window whose panes each run `pty`, with the settings of `feed`.
/// A new tab and a split pane start in the directory of the focused pane.
/// The appearance of macOS that GPUI tells the window has.
fn system_appearance(appearance: gpui::WindowAppearance) -> Appearance {
    match appearance {
        gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight => Appearance::Light,
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark => Appearance::Dark,
    }
}

/// A pane closes when its program exits, a tab closes with its last pane,
/// a workspace with its last tab, and the window with its last workspace.
pub fn open_terminal_window(
    pty: PtyConfig,
    feed: ConfigFeed,
    cx: &mut App,
) -> anyhow::Result<WindowHandle<BentermWindow>> {
    let spawn: SpawnTerminal = Rc::new(move |_, theme, directory, size| {
        let pty = PtyConfig {
            size,
            ..in_directory(&pty, directory)
        };
        StartedTerminal::spawn(pty, theme)
    });
    let first = FirstPane::start(&spawn, &feed.settings().theme().terminal, None, None)?;
    open_started_window(first, spawn, feed, cx)
}

/// Opens a window whose first pane has already started, with the settings
/// of `feed`. `spawn` starts the terminals of the panes and tabs opened
/// later.
pub fn open_started_window(
    first: FirstPane,
    spawn: SpawnTerminal,
    feed: ConfigFeed,
    cx: &mut App,
) -> anyhow::Result<WindowHandle<BentermWindow>> {
    let options = window_options(cx);
    cx.open_window(options, |window, cx| {
        let root = cx.new(|cx| BentermWindow::new(first, spawn, feed, window, cx));
        let grid = root.read(cx).grid(cx);
        grid.update(cx, |grid, cx| grid.focus_terminal(window, cx));
        root
    })
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use benterm_config::{ConfigEvent, parse};
    use benterm_terminal::PtyConfig;
    use gpui::{TestAppContext, VisualTestContext, WindowBackgroundAppearance};

    use super::*;
    use crate::settings::ConfigFeed;

    /// Opens a window that runs `script`. The terminal's worker thread
    /// wakes the app from outside the test scheduler, which the scheduler
    /// has to be told to accept.
    fn open(script: &str, cx: &mut TestAppContext) -> WindowHandle<BentermWindow> {
        cx.executor().allow_parking();
        open_with(script, ConfigFeed::defaults(), cx)
    }

    fn open_with(
        script: &str,
        feed: ConfigFeed,
        cx: &mut TestAppContext,
    ) -> WindowHandle<BentermWindow> {
        cx.executor().allow_parking();
        cx.update(|cx| open_terminal_window(sh(script), feed, cx))
            .unwrap()
    }

    /// Lets the app run until `done` holds for the window.
    fn wait_for_window(
        window: WindowHandle<BentermWindow>,
        cx: &mut TestAppContext,
        done: impl Fn(&BentermWindow, &App) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            let _ = window.update(cx, |_, window, _| window.refresh());
            if window.read_with(cx, |root, cx| done(root, cx)).unwrap() {
                return;
            }
            assert!(Instant::now() < deadline, "not before the timeout");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn apply(window: WindowHandle<BentermWindow>, cx: &mut TestAppContext, text: &str) {
        let event = ConfigEvent::Applied(parse(text).unwrap());
        window
            .update(cx, |root, _, cx| root.apply_config(event, cx))
            .unwrap();
    }

    fn sh(script: &str) -> PtyConfig {
        PtyConfig::command("/bin/sh", ["-c", script])
    }

    /// Lets the app run until `done` holds for the terminal view. The
    /// program runs in real time on other threads, hence the polling.
    fn wait_until(
        window: WindowHandle<BentermWindow>,
        cx: &mut TestAppContext,
        done: impl Fn(&TerminalView) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            let terminal = window.update(cx, |root, _, cx| root.terminal(cx));
            let Ok(terminal) = terminal else {
                panic!("the window closed while waiting");
            };
            if terminal.read_with(cx, |view, _| done(view)) {
                return;
            }
            assert!(Instant::now() < deadline, "not before the timeout");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[gpui::test]
    fn window_title_is_app_name(cx: &mut TestAppContext) {
        let options = cx.update(|cx| window_options(cx));
        let title = options.titlebar.and_then(|titlebar| titlebar.title);
        assert_eq!(title.as_deref(), Some(APP_NAME));
    }

    #[gpui::test]
    fn the_window_draws_its_own_title_bar_and_moves_itself(cx: &mut TestAppContext) {
        use benterm_layout::titlebar::{TRAFFIC_LIGHT_X, TRAFFIC_LIGHT_Y};
        let options = cx.update(|cx| window_options(cx));
        let titlebar = options.titlebar.expect("the window has a title bar");
        assert!(titlebar.appears_transparent);
        assert_eq!(
            titlebar.traffic_light_position,
            Some(gpui::point(px(TRAFFIC_LIGHT_X), px(TRAFFIC_LIGHT_Y)))
        );
        // AppKit neither drags the window from the title bar nor holds
        // back clicks there.
        assert!(options.app_owns_titlebar_drag);
        assert!(options.is_movable);
    }

    #[gpui::test]
    fn open_terminal_window_opens_one_window(cx: &mut TestAppContext) {
        let handle = open("sleep 100", cx);
        assert_eq!(cx.windows().len(), 1);
        assert!(handle.update(cx, |_, _, _| ()).is_ok());
    }

    #[gpui::test]
    fn output_of_the_program_reaches_the_view(cx: &mut TestAppContext) {
        let window = open("printf hello; sleep 100", cx);
        wait_until(window, cx, |view| {
            view.screen().rows[0].text().starts_with("hello")
        });
    }

    #[gpui::test]
    fn typed_text_reaches_the_program(cx: &mut TestAppContext) {
        // The program turns the echo off late, so letters typed at once
        // would be echoed by the terminal before the program reads them.
        // It says ready once the echo is off, and only then is it typed to.
        let window = open("sleep 0.2; stty -echo; printf ready; cat", cx);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        wait_until(window, &mut cx, |view| {
            view.screen().rows[0].text().starts_with("ready")
        });
        cx.simulate_input("hi");
        cx.simulate_keystrokes("enter");
        // With the echo off, only the program can put the letters there.
        wait_until(window, &mut cx, |view| {
            view.screen().rows[0].text().trim_end() == "readyhi"
        });
    }

    #[gpui::test]
    fn the_terminal_starts_with_the_theme_of_the_config(cx: &mut TestAppContext) {
        let feed = ConfigFeed::new(benterm_config::load("[terminal]\npadding = 7"));
        let window = open_with("sleep 100", feed, cx);
        wait_for_window(window, cx, |root, cx| {
            root.terminal(cx).read(cx).theme().terminal.padding == 7.0
        });
    }

    #[gpui::test]
    fn an_applied_config_reaches_the_terminal_view(cx: &mut TestAppContext) {
        let window = open("sleep 100", cx);
        apply(window, cx, "[colors.terminal]\nbackground = \"#010203\"");
        wait_for_window(window, cx, |root, cx| {
            root.terminal(cx).read(cx).theme().terminal.background == benterm_core::Rgb(1, 2, 3)
        });
    }

    const TWO_SETS: &str = "[light.colors.terminal]\nbackground = \"#fafafa\"\n\
                            [dark.colors.terminal]\nbackground = \"#010203\"\n";

    fn terminal_background(root: &BentermWindow, cx: &App) -> benterm_core::Rgb {
        root.terminal(cx).read(cx).theme().terminal.background
    }

    fn follow(window: WindowHandle<BentermWindow>, cx: &mut TestAppContext, system: Appearance) {
        window
            .update(cx, |root, _, cx| root.follow_appearance(system, cx))
            .unwrap();
    }

    #[gpui::test]
    fn the_terminal_starts_in_the_colors_of_the_appearance_of_the_window(cx: &mut TestAppContext) {
        // The test window is light.
        let feed = ConfigFeed::new(benterm_config::load(TWO_SETS));
        let window = open_with("sleep 100", feed, cx);
        wait_for_window(window, cx, |root, cx| {
            terminal_background(root, cx) == benterm_core::Rgb(0xfa, 0xfa, 0xfa)
                && root.settings.theme().terminal.background == benterm_core::Rgb(0xfa, 0xfa, 0xfa)
        });
    }

    #[gpui::test]
    fn a_change_of_the_appearance_changes_the_colors_of_the_open_terminal(cx: &mut TestAppContext) {
        let window = open("sleep 100", cx);
        apply(window, cx, TWO_SETS);
        follow(window, cx, Appearance::Dark);
        wait_for_window(window, cx, |root, cx| {
            terminal_background(root, cx) == benterm_core::Rgb(1, 2, 3)
        });
        follow(window, cx, Appearance::Light);
        wait_for_window(window, cx, |root, cx| {
            terminal_background(root, cx) == benterm_core::Rgb(0xfa, 0xfa, 0xfa)
        });
        // A save of the file keeps the appearance in use.
        apply(
            window,
            cx,
            "[light.colors.terminal]\nbackground = \"#f0f0f0\"\n",
        );
        wait_for_window(window, cx, |root, cx| {
            terminal_background(root, cx) == benterm_core::Rgb(0xf0, 0xf0, 0xf0)
        });
    }

    #[gpui::test]
    fn a_fixed_appearance_keeps_its_colors_when_the_system_changes(cx: &mut TestAppContext) {
        let window = open("sleep 100", cx);
        apply(
            window,
            cx,
            &format!("[ui]\nappearance = \"dark\"\n{TWO_SETS}"),
        );
        follow(window, cx, Appearance::Light);
        wait_for_window(window, cx, |root, cx| {
            terminal_background(root, cx) == benterm_core::Rgb(1, 2, 3)
        });
        // The appearance of the system is kept for when the file stops
        // fixing it.
        apply(window, cx, TWO_SETS);
        wait_for_window(window, cx, |root, cx| {
            terminal_background(root, cx) == benterm_core::Rgb(0xfa, 0xfa, 0xfa)
        });
    }

    #[gpui::test]
    fn a_larger_font_and_padding_give_a_smaller_grid(cx: &mut TestAppContext) {
        let window = open("sleep 100", cx);
        let rows = |root: &BentermWindow, cx: &App| root.terminal(cx).read(cx).screen().size.rows;
        wait_for_window(window, cx, |root, cx| rows(root, cx) > 2);
        let before = window.read_with(cx, |root, cx| rows(root, cx)).unwrap();
        apply(window, cx, "[terminal]\nfont_size = 30\npadding = 60");
        wait_for_window(window, cx, |root, cx| rows(root, cx) < before);
    }

    #[gpui::test]
    fn warnings_of_the_config_are_shown(cx: &mut TestAppContext) {
        let feed = ConfigFeed::new(benterm_config::load("[terminal]\nfoo = 1"));
        let window = open_with("sleep 100", feed, cx);
        let shown = window
            .read_with(cx, |root, _| root.shown_messages())
            .unwrap();
        assert_eq!(shown, vec!["terminal.foo: unknown setting"]);
    }

    /// The bar about the config file has a button that opens the file in
    /// the app the system opens it with, to fix what the bar says.
    #[gpui::test]
    fn the_bar_opens_the_config_file(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[terminal]\nfoo = 1\n").unwrap();
        let window = open_with("sleep 100", ConfigFeed::watch(&path), cx);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();

        let button = cx
            .debug_bounds("open-config-file")
            .expect("the button is drawn")
            .center();
        cx.simulate_click(button, gpui::Modifiers::none());

        let url = url::Url::from_file_path(&path).unwrap();
        assert_eq!(cx.opened_url(), Some(url.to_string()));
    }

    /// Without a file, as with the defaults, there is nothing to open.
    #[gpui::test]
    fn the_bar_has_no_button_without_a_config_file(cx: &mut TestAppContext) {
        let feed = ConfigFeed::new(benterm_config::load("[terminal]\nfoo = 1"));
        let window = open_with("sleep 100", feed, cx);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();

        assert!(cx.debug_bounds("notice-bar").is_some());
        assert!(cx.debug_bounds("open-config-file").is_none());
    }

    #[gpui::test]
    fn dismissed_warnings_come_back_with_the_next_save(cx: &mut TestAppContext) {
        let feed = ConfigFeed::new(benterm_config::load("[terminal]\nfoo = 1"));
        let window = open_with("sleep 100", feed, cx);
        window
            .update(cx, |root, _, cx| root.dismiss_messages(cx))
            .unwrap();
        let shown = window
            .read_with(cx, |root, _| root.shown_messages())
            .unwrap();
        assert!(shown.is_empty());
        apply(window, cx, "[ui]\nbar = 1");
        let shown = window
            .read_with(cx, |root, _| root.shown_messages())
            .unwrap();
        assert_eq!(shown, vec!["ui.bar: unknown setting"]);
    }

    #[gpui::test]
    fn saving_the_file_changes_the_theme_without_a_restart(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[terminal]\npadding = 3\n").unwrap();
        let window = open_with("sleep 100", ConfigFeed::watch(&path), cx);
        let padding =
            |root: &BentermWindow, cx: &App| root.terminal(cx).read(cx).theme().terminal.padding;
        assert_eq!(
            window.read_with(cx, |root, cx| padding(root, cx)).unwrap(),
            3.0
        );
        std::fs::write(&path, "[terminal]\npadding = 9\nfoo = 1\n").unwrap();
        wait_for_window(window, cx, |root, cx| padding(root, cx) == 9.0);
        let shown = window
            .read_with(cx, |root, _| root.shown_messages())
            .unwrap();
        assert_eq!(shown, vec!["terminal.foo: unknown setting"]);
    }

    /// Pane, sidebar and tab bar backgrounds at half alpha.
    const SEE_THROUGH: &str = "[colors.terminal]\nbackground = \"#1a1b1e80\"\n\
         [colors.sidebar]\nbackground = \"#25262a80\"\n\
         [colors.tab]\nbar_background = \"#25262a80\"\n";

    #[gpui::test]
    fn saving_the_file_blurs_the_window_and_makes_it_opaque_again(cx: &mut TestAppContext) {
        cx.update(crate::bind_keys);
        let window = open("sleep 100", cx);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.simulate_keystrokes("cmd-d");
        // The alpha each open pane draws its background with.
        let alphas = |root: &BentermWindow, cx: &App| {
            let grid = root.grid(cx);
            let grid = grid.read(cx);
            grid.panes()
                .iter()
                .map(|id| {
                    let view = grid.terminal(*id).unwrap().read(cx);
                    view.theme().terminal.background_alpha
                })
                .collect::<Vec<_>>()
        };
        wait_for_window(window, &mut cx, |root, cx| alphas(root, cx) == [1.0, 1.0]);
        // An opaque window is never told to change its background.
        assert_eq!(background_appearances_set(), []);

        apply(
            window,
            &mut cx,
            &format!("{SEE_THROUGH}[window]\nblur = true\n"),
        );
        let half = 128. / 255.;
        wait_for_window(window, &mut cx, |root, cx| {
            root.background_appearance() == WindowBackgroundAppearance::Blurred
                && alphas(root, cx) == [half, half]
        });
        assert_eq!(
            background_appearances_set(),
            [WindowBackgroundAppearance::Blurred]
        );

        // The same colors on an opaque window lose their alpha again.
        apply(window, &mut cx, SEE_THROUGH);
        wait_for_window(window, &mut cx, |root, cx| {
            root.background_appearance() == WindowBackgroundAppearance::Opaque
                && alphas(root, cx) == [1.0, 1.0]
        });
        assert_eq!(
            background_appearances_set(),
            [
                WindowBackgroundAppearance::Blurred,
                WindowBackgroundAppearance::Opaque
            ]
        );
    }

    #[gpui::test]
    fn a_window_opened_with_blur_is_blurred(cx: &mut TestAppContext) {
        let feed = ConfigFeed::new(benterm_config::load("[window]\nblur = true"));
        let window = open_with("sleep 100", feed, cx);
        wait_for_window(window, cx, |root, _| {
            root.background_appearance() == WindowBackgroundAppearance::Blurred
        });
    }

    #[gpui::test]
    fn the_window_closes_when_the_program_exits(cx: &mut TestAppContext) {
        open("exit 0", cx);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !cx.windows().is_empty() {
            assert!(Instant::now() < deadline, "the window is still open");
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
