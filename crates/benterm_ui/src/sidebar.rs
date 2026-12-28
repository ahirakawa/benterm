//! The sidebar on the left of a window, which lists its workspaces, and
//! the keys of the workspaces.
//!
//! The order, selection, names and colors live in a
//! [`WorkspaceList`](benterm_layout::WorkspaceList), which knows nothing
//! about the screen. The workspaces of tasks are drawn under the
//! workspace of their repository, as [`sidebar_rows`] puts them; the keys
//! that select the next and the previous workspace follow the rows as
//! they are drawn, past the rows of a folded group. The window connects
//! the list to the keys, the mouse and the tabs; this file draws it.
//!
//! [`FocusSidebar`] gives the keyboard to the sidebar. The arrows then
//! move a cursor over the rows of the workspaces and of the session
//! list, Enter goes to the workspace or the agent's pane of the row, and
//! Escape gives the keyboard back. A row of the session list under the
//! cursor shows its field for a reply, and Tab gives the field the
//! keyboard.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use benterm_layout::{FoldedSections, PaneId, SidebarSection, WorkspaceId};
use gpui::prelude::FluentBuilder;
use gpui::{
    App, Bounds, Context, FocusHandle, FontWeight, InteractiveElement, IntoElement, KeyBinding,
    MouseButton, MouseDownEvent, ParentElement, Pixels, StatefulInteractiveElement, Styled,
    Subscription, Window, actions, canvas, div, point, px, relative,
};

use crate::context_menu::MenuTarget;
use crate::session_list::STATE_MARK;
use crate::session_rows::{SessionPlace, SessionState, shown_state};
use crate::sidebar_rows::{
    Group, SidebarRow, SidebarWorkspace, TaskPlace, folder_numbers, sidebar_rows,
};
use crate::terminal_view::hsla;
use crate::work_state::WorkState;
use crate::{BentermWindow, MainView};

actions!(
    workspace,
    [
        /// Makes a workspace at the bottom of the list, with a shell in
        /// it, and selects it.
        NewWorkspace,
        /// Closes the selected workspace with all its tabs, or the window
        /// with its last workspace.
        CloseWorkspace,
        /// Selects the workspace below, or the first after the last.
        SelectNextWorkspace,
        /// Selects the workspace above, or the last before the first.
        SelectPreviousWorkspace,
        RenameWorkspace,
        /// Gives the keyboard to the sidebar, where the arrows go
        /// through the rows of the workspaces and the sessions and Enter
        /// goes to the one chosen.
        FocusSidebar,
        ToggleSidebarCollapse,
    ]
);

actions!(
    sidebar,
    [
        CursorDown,
        CursorUp,
        /// Goes to the workspace or the agent's pane of the row under the
        /// cursor, or folds or opens the group of a repository's name.
        Choose,
        Fold,
        Unfold,
        /// Gives the keyboard back to what the pane area shows.
        LeaveSidebar,
        /// Opens the menu of the row under the cursor, as a right click
        /// on it does.
        OpenRowMenu,
    ]
);

/// The key context of the window, which the workspace keys are limited to.
pub(crate) const KEY_CONTEXT: &str = "BentermWindow";
/// The key context of the sidebar while it has the keyboard.
pub(crate) const SIDEBAR_CONTEXT: &str = "Sidebar";
/// The key context of what takes the keyboard for the sidebar's cursor,
/// for the keys that would be text in a field of the sidebar.
pub(crate) const CURSOR_CONTEXT: &str = "SidebarCursor";

/// Binds the workspace keys. Ghostty has no workspaces; a workspace is
/// what a window is there, a set of tabs, so making and closing one take
/// Ghostty's keys for a window.
pub fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("cmd-n", NewWorkspace, context),
        KeyBinding::new("cmd-shift-w", CloseWorkspace, context),
        KeyBinding::new("ctrl-cmd-]", SelectNextWorkspace, context),
        KeyBinding::new("ctrl-cmd-[", SelectPreviousWorkspace, context),
        KeyBinding::new("cmd-shift-r", RenameWorkspace, context),
        KeyBinding::new("cmd-shift-s", FocusSidebar, context),
        KeyBinding::new("cmd-shift-\\", ToggleSidebarCollapse, context),
    ]);
    let sidebar = Some(SIDEBAR_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", CursorDown, sidebar),
        KeyBinding::new("up", CursorUp, sidebar),
        KeyBinding::new("enter", Choose, sidebar),
        KeyBinding::new("left", Fold, sidebar),
        KeyBinding::new("right", Unfold, sidebar),
        KeyBinding::new("escape", LeaveSidebar, sidebar),
        KeyBinding::new("shift-f10", OpenRowMenu, sidebar),
    ]);
}

/// A row of the sidebar the cursor can be on.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SidebarItem {
    Workspace(WorkspaceId),
    /// The name of a repository whose tasks have no workspace of it.
    Heading(PathBuf),
    /// The row of the session list of the agent in this terminal.
    Session(PaneId),
    /// The row of the bot with this name.
    Bot(String),
    /// The heading of a folded section, which the cursor stops at in
    /// place of the section's rows.
    Section(SidebarSection),
}

impl SidebarItem {
    /// The section the row is in.
    fn section(&self) -> SidebarSection {
        match self {
            Self::Workspace(_) | Self::Heading(_) => SidebarSection::Workspaces,
            Self::Bot(_) => SidebarSection::Bots,
            Self::Session(_) => SidebarSection::Sessions,
            Self::Section(section) => *section,
        }
    }
}

/// What the window keeps for its sidebar.
pub(crate) struct SidebarState {
    /// The repositories whose groups are folded.
    pub(crate) folded: BTreeSet<PathBuf>,
    /// Whether the sidebar is collapsed to an icon rail.
    pub(crate) collapsed: bool,
    /// The sections folded to their headings.
    pub(crate) sections: FoldedSections,
    /// Takes the keyboard for the arrows.
    focus: FocusHandle,
    /// The row the arrows are at, while the sidebar has the keyboard.
    cursor: Option<SidebarItem>,
    /// Where each row was drawn last, for the menu the keys open at it.
    drawn: Rc<RefCell<HashMap<SidebarItem, Bounds<Pixels>>>>,
    /// What the workspaces are shown by in the frame being drawn, so
    /// that the system is asked for a shell's directory once a frame and
    /// not once a row.
    labels: RefCell<HashMap<WorkspaceId, ShownWorkspace>>,
    _focus_out: Option<Subscription>,
}

impl SidebarState {
    pub(crate) fn new(cx: &mut App) -> Self {
        Self {
            folded: BTreeSet::new(),
            collapsed: false,
            sections: FoldedSections::default(),
            focus: cx.focus_handle(),
            cursor: None,
            drawn: Default::default(),
            labels: Default::default(),
            _focus_out: None,
        }
    }

    /// The agent whose row the cursor is at, if it is at one.
    pub(crate) fn session_at_cursor(&self) -> Option<PaneId> {
        match self.cursor {
            Some(SidebarItem::Session(pane)) => Some(pane),
            _ => None,
        }
    }

    /// What tells where the row of `item` is drawn, to be laid in the
    /// row, which is placed relative.
    pub(crate) fn drawn_at(&self, item: SidebarItem) -> impl IntoElement {
        let drawn = self.drawn.clone();
        canvas(
            move |bounds, _, _| {
                drawn.borrow_mut().insert(item, bounds);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// Forgets where the rows were drawn, before they are drawn anew.
    pub(crate) fn forget_drawn(&self) {
        self.drawn.borrow_mut().clear();
    }

    /// Whether the cursor is at `item`.
    pub(crate) fn at(&self, item: &SidebarItem) -> bool {
        self.cursor.as_ref() == Some(item)
    }

    /// Whether the cursor is at the row of the agent of `pane`.
    pub(crate) fn at_session(&self, pane: PaneId) -> bool {
        self.cursor == Some(SidebarItem::Session(pane))
    }
}

/// How far a task's row is moved in.
const INDENT: f32 = 12.;

pub(crate) const WIDTH: f32 = 240.;
/// The width of the sidebar when collapsed to an icon rail.
pub(crate) const COLLAPSED_WIDTH: f32 = 48.;
/// The space left and right of the sidebar's contents.
pub(crate) const PADDING: f32 = 12.;
/// The side of a workspace's icon.
const ICON: f32 = 18.;
/// The side of the mark that folds a group, which is what is pressed.
const CHEVRON: f32 = 16.;
/// The space left of that mark.
const CHEVRON_INSET: f32 = 4.;
/// The space between the icon and the name.
const GAP: f32 = 6.;
/// The thickness of the line left of the selected workspace.
const INDICATOR: f32 = 2.;
/// The side of the dot of a workspace or a session with a pane that needs
/// the user.
pub(crate) const ATTENTION_MARK: f32 = 6.;

/// What a workspace is shown by in the sidebar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShownWorkspace {
    pub name: String,
    /// The letters on its icon.
    pub icon: String,
}

/// The letter on a workspace's icon: the first of its name.
fn initial(name: &str) -> String {
    name.chars().next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>()
    })
}

/// What a directory is shown by in place of a name: its last part, `~`
/// for the home directory `home`, and the whole path if it has no parts.
pub fn directory_label(directory: &Path, home: Option<&Path>) -> String {
    if home == Some(directory) {
        return "~".to_owned();
    }
    directory.file_name().map_or_else(
        || directory.to_string_lossy().into_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Where a workspace's row is in the sidebar, beside its workspace.
struct RowPlace {
    depth: usize,
    branch: Option<String>,
    group: Option<Group>,
    /// Whether the list has a group, so that the rows leave room at
    /// their left for the mark that folds one.
    gutter: bool,
}

/// The mark of a group: pointing right while it is folded, down while
/// it is open.
fn fold_mark(folded: bool) -> &'static str {
    if folded { "\u{25b8}" } else { "\u{25be}" }
}

/// What a folded section's heading counts: its rows, and of them those
/// that need the user or stopped.
#[derive(Clone, Copy, Debug, Default)]
struct SectionCounts {
    total: usize,
    waiting: usize,
    errors: usize,
    stalled: usize,
    stopped: usize,
}

fn tab_count(count: usize) -> String {
    if count == 1 {
        "1 tab".into()
    } else {
        format!("{count} tabs")
    }
}

impl BentermWindow {
    /// The rows of the workspace list, from top to bottom.
    pub fn sidebar_rows(&self, cx: &App) -> Vec<SidebarRow> {
        let tasks: Vec<Option<TaskPlace>> = self
            .workspaces
            .iter()
            .map(|workspace| {
                let task = self.task_of_workspace(workspace.id())?;
                task.closed.is_none().then(|| TaskPlace {
                    repository: task.repository.clone(),
                    branch: task.branch.clone(),
                })
            })
            .collect();
        // Where a workspace is is asked of the system, and of use only
        // with tasks.
        let any_task = tasks.iter().any(Option::is_some);
        let workspaces: Vec<SidebarWorkspace> = self
            .workspaces
            .iter()
            .zip(tasks)
            .map(|(workspace, task)| {
                let directory = (any_task && task.is_none())
                    .then(|| {
                        let grid = workspace.content().tabs.read(cx).selected_grid().read(cx);
                        grid.terminal(grid.focused())?.read(cx).working_directory()
                    })
                    .flatten();
                SidebarWorkspace {
                    id: workspace.id(),
                    task,
                    directory,
                }
            })
            .collect();
        sidebar_rows(
            &workspaces,
            &self.sidebar.folded,
            self.workspaces.selected(),
        )
    }

    /// The repositories with a task in a workspace now that are folded,
    /// as the session keeps them.
    pub(crate) fn folded_repositories(&self) -> Vec<String> {
        let shown: BTreeSet<PathBuf> = self
            .workspaces
            .iter()
            .filter_map(|workspace| self.task_of_workspace(workspace.id()))
            .map(|task| task.repository.clone())
            .collect();
        self.sidebar
            .folded
            .intersection(&shown)
            .filter_map(|repository| repository.to_str().map(str::to_owned))
            .collect()
    }

    /// Whether `section` of the sidebar is folded to its heading.
    pub fn section_folded(&self, section: SidebarSection) -> bool {
        self.sidebar.sections.is_folded(section)
    }

    /// Folds `section` of the sidebar to its heading, or opens it.
    pub fn set_section_folded(
        &mut self,
        section: SidebarSection,
        folded: bool,
        cx: &mut Context<Self>,
    ) {
        self.sidebar.sections.set(section, folded);
        // The cursor on a row that is hidden now goes to the heading,
        // and from the heading of a section opened to its first row.
        let at = self.sidebar.cursor.as_ref();
        if at.is_some_and(|item| item.section() == section) {
            self.sidebar.cursor = if folded {
                Some(SidebarItem::Section(section))
            } else {
                self.cursor_items(cx)
                    .into_iter()
                    .find(|item| item.section() == section)
            };
        }
        if section == SidebarSection::Sessions && folded {
            // The list is gone from under the pointer, which it is not
            // told of.
            self.forget_session_hover();
        }
        cx.notify();
    }

    fn toggle_section(&mut self, section: SidebarSection, cx: &mut Context<Self>) {
        let folded = self.section_folded(section);
        self.set_section_folded(section, !folded, cx);
    }

    /// What the heading of `section` counts while it is folded.
    fn section_counts(&self, section: SidebarSection, cx: &App) -> SectionCounts {
        let mut counts = SectionCounts::default();
        if section == SidebarSection::Bots {
            counts.total = self.bots().len();
            counts.stopped = self.bots().iter().filter(|bot| bot.stopped).count();
            return counts;
        }
        let rows = self.session_rows(cx);
        let rows = rows.iter().filter(|row| {
            section == SidebarSection::Sessions || matches!(row.place, SessionPlace::Pane { .. })
        });
        for row in rows {
            match row.state {
                SessionState::Waiting(_) => counts.waiting += 1,
                SessionState::Error => counts.errors += 1,
                _ => {}
            }
            if row.stalled && section == SidebarSection::Sessions {
                counts.stalled += 1;
            }
            counts.total += 1;
        }
        if section == SidebarSection::Workspaces {
            counts.total = self.workspaces.iter().count();
        }
        counts
    }

    /// The name of `section` in its heading, with the mark that folds
    /// it, and while it is folded what it counts. A press folds or opens
    /// the section.
    pub(crate) fn section_title(
        &self,
        section: SidebarSection,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = &self.settings.theme().sidebar;
        let folded = self.section_folded(section);
        let at = self.sidebar.at(&SidebarItem::Section(section));
        let name = section.name();
        let counts = folded.then(|| self.section_counts(section, cx));
        let count = |kind: &'static str, value: usize, state: Option<WorkState>| {
            let color = state.map_or(theme.section_header_text, |state| {
                state.sidebar_color(theme)
            });
            div()
                .debug_selector(move || format!("section-{kind}-{name}:{value}"))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(3.))
                .text_color(hsla(color))
                .children(state.map(|state| crate::icons::state(state, hsla(color), STATE_MARK)))
                .child(value.to_string())
        };
        let marks = counts.map(|counts| {
            let mut marks = vec![count("count", counts.total, None).into_any_element()];
            if counts.waiting > 0 {
                marks.push(
                    count("waiting", counts.waiting, Some(WorkState::Waiting)).into_any_element(),
                );
            }
            if counts.errors > 0 {
                marks
                    .push(count("error", counts.errors, Some(WorkState::Error)).into_any_element());
            }
            if counts.stalled > 0 {
                marks.push(
                    crate::design::pill(
                        format!("Stalled {}", counts.stalled),
                        theme.session_waiting,
                        theme.font_size,
                        false,
                    )
                    .debug_selector(move || format!("section-stalled-{name}:{}", counts.stalled))
                    .into_any_element(),
                );
            }
            if counts.stopped > 0 {
                marks.push(
                    crate::design::pill(
                        format!("Stopped {}", counts.stopped),
                        theme.item_secondary_text,
                        theme.font_size,
                        false,
                    )
                    .debug_selector(move || format!("section-stopped-{name}:{}", counts.stopped))
                    .into_any_element(),
                );
            }
            marks
        });
        div()
            .id(("section-heading", section as usize))
            .debug_selector(move || {
                if at {
                    format!("section-heading-{name}-at")
                } else {
                    format!("section-heading-{name}")
                }
            })
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(4.))
            .pr(px(4.))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .cursor_pointer()
            .hover(|title| title.text_color(hsla(theme.item_text)))
            .when(at, |title| title.bg(hsla(theme.item_hover_background)))
            .child(self.fold_mark_box().size(px(12.)).child(fold_mark(folded)))
            .child(div().flex_none().child(label))
            .children(marks.into_iter().flatten())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.toggle_section(section, cx)),
            )
            .into_any_element()
    }

    /// Folds the group of `repository`, or opens it.
    pub fn set_folded(&mut self, repository: &Path, folded: bool, cx: &mut Context<Self>) {
        if folded {
            self.sidebar.folded.insert(repository.to_owned());
        } else {
            self.sidebar.folded.remove(repository);
        }
        cx.notify();
    }

    fn toggle_folded(&mut self, repository: &Path, cx: &mut Context<Self>) {
        let folded = self.sidebar.folded.contains(repository);
        self.set_folded(repository, !folded, cx);
    }

    /// Selects the workspace `step` rows further down the sidebar, round
    /// from the last to the first. The rows hidden in a folded group are
    /// gone past.
    pub(crate) fn select_shown(
        &mut self,
        step: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown: Vec<WorkspaceId> = self
            .sidebar_rows(cx)
            .iter()
            .filter_map(SidebarRow::workspace)
            .collect();
        let selected = self.workspaces.selected();
        let Some(current) = shown.iter().position(|id| *id == selected) else {
            return;
        };
        let next = (current as isize + step).rem_euclid(shown.len() as isize) as usize;
        if shown[next] != selected {
            self.select_workspace(shown[next], window, cx);
        }
    }

    /// The rows the cursor goes through, from top to bottom.
    /// The rows the cursor goes through, from top to bottom. A folded
    /// section has its heading in place of its rows.
    fn cursor_items(&self, cx: &App) -> Vec<SidebarItem> {
        let mut items = Vec::new();
        if self.rack_shown() {
            // The workspaces with a record on the rack, and the parts
            // beside it only while they are there.
            if self.rack.open {
                let (on_rack, _) = self.rack_workspaces(cx);
                items.extend(on_rack.into_iter().map(SidebarItem::Workspace));
            }
            if !self.rack_lists_shown() {
                return items;
            }
        }
        for section in SidebarSection::ALL {
            if section == SidebarSection::Workspaces && self.rack_shown() {
                continue;
            }
            if self.section_folded(section) {
                items.push(SidebarItem::Section(section));
                continue;
            }
            match section {
                SidebarSection::Workspaces => {
                    items.extend(self.sidebar_rows(cx).into_iter().map(|row| match row {
                        SidebarRow::Workspace { id, .. } => SidebarItem::Workspace(id),
                        SidebarRow::Heading(group) => SidebarItem::Heading(group.repository),
                    }))
                }
                SidebarSection::Bots => items.extend(self.bot_items()),
                SidebarSection::Sessions => items.extend(
                    self.session_rows(cx)
                        .into_iter()
                        .map(|row| SidebarItem::Session(row.pane)),
                ),
            }
        }
        items
    }

    /// Whether the sidebar has the keyboard for its arrows.
    pub(crate) fn sidebar_has_keyboard(&self, window: &Window) -> bool {
        self.sidebar.focus.is_focused(window)
    }

    /// Gives the sidebar the keyboard with its cursor at the row of the
    /// agent of `pane`.
    pub(crate) fn focus_sidebar_at_session(
        &mut self,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_sidebar_at(SidebarItem::Session(pane), window, cx);
    }

    /// Gives the sidebar the keyboard with its cursor at `item`.
    pub(crate) fn focus_sidebar_at(
        &mut self,
        item: SidebarItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_sidebar(window, cx);
        // A row is gone to in its section, which opens for it.
        if !matches!(item, SidebarItem::Section(_)) {
            self.sidebar.sections.set(item.section(), false);
        }
        self.sidebar.cursor = Some(item);
    }

    /// The row the cursor is at, while the sidebar has the keyboard.
    pub(crate) fn sidebar_cursor(&self, window: &Window) -> Option<SidebarItem> {
        self.sidebar_has_keyboard(window)
            .then(|| self.sidebar.cursor.clone())
            .flatten()
    }

    /// Opens the menu of the row under the cursor, under the row.
    fn open_row_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.sidebar.cursor.clone() else {
            return;
        };
        let target = match &item {
            SidebarItem::Workspace(id) => MenuTarget::Workspace(*id),
            SidebarItem::Session(pane) => MenuTarget::Session(*pane),
            SidebarItem::Heading(_) | SidebarItem::Bot(_) | SidebarItem::Section(_) => return,
        };
        let at = self
            .sidebar
            .drawn
            .borrow()
            .get(&item)
            .map_or(point(px(PADDING), px(PADDING)), |bounds| {
                bounds.bottom_left() + point(px(PADDING), px(0.))
            });
        self.open_context_menu(target, at, window, cx);
    }

    /// Gives the keyboard to the sidebar, with the cursor at the
    /// selected workspace.
    pub fn focus_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.renaming = None;
        let folded = self.section_folded(SidebarSection::Workspaces) && !self.rack_shown();
        self.sidebar.cursor = Some(if folded {
            SidebarItem::Section(SidebarSection::Workspaces)
        } else {
            SidebarItem::Workspace(self.workspaces.selected())
        });
        if self.sidebar._focus_out.is_none() {
            let focus = self.sidebar.focus.clone();
            self.sidebar._focus_out = Some(cx.on_focus_out(&focus, window, |this, _, _, cx| {
                this.sidebar.cursor = None;
                cx.notify();
            }));
        }
        window.focus(&self.sidebar.focus, cx);
        cx.notify();
    }

    fn move_cursor(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(cursor) = self.sidebar.cursor.clone() else {
            return;
        };
        let items = self.cursor_items(cx);
        if items.is_empty() {
            return;
        }
        // A row that went away leaves the cursor at the top.
        let next = match items.iter().position(|item| *item == cursor) {
            Some(current) => (current as isize + step).clamp(0, items.len() as isize - 1) as usize,
            None => 0,
        };
        self.sidebar.cursor = Some(items[next].clone());
        cx.notify();
    }

    /// The repository of the group the row under the cursor heads or
    /// is in.
    fn group_at_cursor(&self, cx: &App) -> Option<PathBuf> {
        let rows = self.sidebar_rows(cx);
        let mut group: Option<&Group> = None;
        for row in &rows {
            let (at, heads, depth) = match row {
                SidebarRow::Workspace {
                    id,
                    depth,
                    group: heads,
                    ..
                } => (
                    self.sidebar.cursor == Some(SidebarItem::Workspace(*id)),
                    heads.as_ref(),
                    *depth,
                ),
                SidebarRow::Heading(heads) => (
                    self.sidebar.cursor == Some(SidebarItem::Heading(heads.repository.clone())),
                    Some(heads),
                    0,
                ),
            };
            if depth == 0 {
                group = heads;
            }
            if at {
                return group.map(|group| group.repository.clone());
            }
        }
        None
    }

    fn fold_at_cursor(&mut self, folded: bool, cx: &mut Context<Self>) {
        let Some(at) = self.sidebar.cursor.clone() else {
            return;
        };
        // A folded section opens from its heading.
        if let SidebarItem::Section(section) = at {
            if !folded {
                self.set_section_folded(section, false, cx);
            }
            return;
        }
        let group = self.group_at_cursor(cx);
        // Left folds the section of a row that has no group to fold:
        // none, or one folded already.
        let group_folded = group
            .as_ref()
            .is_some_and(|repository| self.sidebar.folded.contains(repository));
        if folded && (group.is_none() || group_folded) {
            self.set_section_folded(at.section(), true, cx);
            return;
        }
        if let Some(repository) = group {
            self.set_folded(&repository, folded, cx);
            // The cursor goes to the row that heads the group, if it was
            // on a row that is hidden now.
            if self
                .cursor_items(cx)
                .iter()
                .all(|item| Some(item) != self.sidebar.cursor.as_ref())
            {
                let head = self.sidebar_rows(cx).into_iter().find_map(|row| match row {
                    SidebarRow::Workspace {
                        id,
                        group: Some(group),
                        ..
                    } if group.repository == repository => Some(SidebarItem::Workspace(id)),
                    SidebarRow::Heading(group) if group.repository == repository => {
                        Some(SidebarItem::Heading(repository.clone()))
                    }
                    _ => None,
                });
                self.sidebar.cursor = head;
            }
        }
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.sidebar.cursor.clone() {
            Some(SidebarItem::Workspace(id)) => {
                self.sidebar.cursor = None;
                if id == self.workspaces.selected() {
                    self.leave_sidebar(window, cx);
                } else {
                    self.select_workspace(id, window, cx);
                }
            }
            Some(SidebarItem::Heading(repository)) => self.toggle_folded(&repository, cx),
            Some(SidebarItem::Section(section)) => self.toggle_section(section, cx),
            Some(SidebarItem::Bot(name)) => {
                self.sidebar.cursor = None;
                self.open_bot(&name, window, cx);
            }
            // An agent behind the window has no pane to go to, and the
            // keyboard stays.
            Some(SidebarItem::Session(pane)) if self.place_of(pane, cx).is_some() => {
                self.sidebar.cursor = None;
                self.select_session(pane, window, cx);
            }
            Some(SidebarItem::Session(_)) | None => {}
        }
    }

    /// Gives the keyboard back to what the pane area shows.
    fn leave_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.cursor = None;
        match self.main_view() {
            MainView::Terminals => self.focus_selected(window, cx),
            view => self.show_view(view, window, cx),
        }
    }

    /// Toggles the sidebar between full width and the collapsed icon rail.
    pub(crate) fn toggle_sidebar_collapse(&mut self, cx: &mut Context<Self>) {
        if self.rack_shown() {
            self.toggle_rack_lists(cx);
            return;
        }
        self.sidebar.collapsed = !self.sidebar.collapsed;
        if self.sidebar.collapsed {
            // The list is gone from under the pointer, which it is not
            // told of.
            self.forget_session_hover();
        }
        cx.notify();
    }

    /// The current sidebar width in pixels.
    pub(crate) fn sidebar_width(&self) -> f32 {
        if self.rack_shown() {
            if !self.rack.open {
                return benterm_layout::workspace_rack::CLOSED_WIDTH;
            }
            let lists = if self.rack_lists_shown() { WIDTH } else { 0. };
            return benterm_layout::workspace_rack::RACK_WIDTH + lists;
        }
        if self.sidebar.collapsed {
            COLLAPSED_WIDTH
        } else {
            WIDTH
        }
    }

    fn collapsed_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = &self.settings.theme().sidebar;
        let tooltip_theme = self.settings.theme().menu.clone();
        let expand = div()
            .id("sidebar-expand")
            .debug_selector(|| "sidebar-expand".into())
            .flex()
            .items_center()
            .justify_center()
            .size(px(26.))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .text_color(hsla(theme.section_header_text))
            .cursor_pointer()
            .hover(|btn| {
                btn.bg(hsla(theme.item_hover_background))
                    .text_color(hsla(theme.item_text))
            })
            .tooltip(crate::tooltip::Tooltip::with_shortcut(
                "Expand sidebar",
                "⇧⌘\\",
                tooltip_theme.clone(),
            ))
            .child("»")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.toggle_sidebar_collapse(cx)),
            );
        let workspaces = self.workspaces.iter().map(|workspace| {
            let id = workspace.id();
            let active = id == self.workspaces.selected();
            let ShownWorkspace { name: label, icon } = self.drawn_workspace(id, cx);
            let attention = workspace.content().tabs.read(cx).needs_attention(cx);
            div()
                .id(("collapsed-workspace", id.get()))
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .size(px(32.))
                .rounded(px(crate::theme::RADIUS_CARD))
                .cursor_pointer()
                .when(active, |el| el.bg(hsla(theme.item_active_background)))
                .when(!active, |el| {
                    el.hover(|el| el.bg(hsla(theme.item_hover_background)))
                })
                .tooltip(crate::tooltip::Tooltip::text(
                    label.clone(),
                    tooltip_theme.clone(),
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(20.))
                        .rounded(px(crate::theme::RADIUS_CONTROL))
                        .bg(hsla(theme.workspace_color(workspace.color())))
                        .text_color(hsla(theme.workspace_icon_text))
                        .text_size(px(crate::theme::small_text(theme.font_size)))
                        .font_weight(FontWeight::BOLD)
                        .child(icon),
                )
                .when(attention, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(3.))
                            .right(px(3.))
                            .size(px(ATTENTION_MARK))
                            .rounded_full()
                            .bg(hsla(theme.attention)),
                    )
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| this.select_workspace(id, window, cx)),
                )
        });
        let session_marks = self.session_rows(cx).into_iter().map(|row| {
            let pane = row.pane;
            let work = row.state.work();
            let color = work.sidebar_color(theme);
            let title = format!("{} — {}", row.title(), row.state.label());
            div()
                .id(("collapsed-session", pane.get()))
                .flex()
                .items_center()
                .justify_center()
                .size(px(26.))
                .rounded(px(crate::theme::RADIUS_CONTROL))
                .cursor_pointer()
                .hover(|el| el.bg(hsla(theme.item_hover_background)))
                .tooltip(crate::tooltip::Tooltip::text(title, tooltip_theme.clone()))
                .child(crate::icons::state(work, hsla(color), STATE_MARK))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| this.select_session(pane, window, cx)),
                )
        });
        div()
            .id("sidebar")
            .debug_selector(|| "sidebar".into())
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .w(px(COLLAPSED_WIDTH))
            .flex_1()
            .min_h_0()
            .py(px(8.))
            // A blurred window draws this color under the sidebar already;
            // drawn again, its alpha would tint the sidebar twice.
            .when(!self.settings.theme().window.blurred, |sidebar| {
                sidebar.bg(hsla(theme.background))
            })
            .font_family(theme.font_family.clone())
            .text_size(px(theme.font_size))
            .child(expand)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(4.))
                    .children(workspaces),
            )
            .child(
                div()
                    .w(px(24.))
                    .h(px(1.))
                    .bg(crate::design::subtle_border_over(
                        theme.border,
                        theme.background,
                        theme.background_alpha,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(4.))
                    .children(session_marks),
            )
    }

    /// The sidebar below the window's top row, where the traffic lights
    /// are. A full-screen window, which has no traffic lights, starts it
    /// at the top.
    pub(crate) fn sidebar_under_titlebar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let top = benterm_layout::titlebar::top_space(window.is_fullscreen());
        div()
            .flex()
            .flex_col()
            .flex_none()
            .h_full()
            .pt(px(top))
            .child(self.sidebar(window, cx))
            .into_any_element()
    }

    /// The sidebar, as the mock's. Its upper part is the list of
    /// workspaces: a heading with a button for a new one, and a row for
    /// each, the selected one with the active background and a line on
    /// its left. Under it is the session list, which takes the rest of
    /// the height while it has rows; the workspaces then take at most
    /// half.
    pub(crate) fn sidebar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        self.sidebar.labels.borrow_mut().clear();
        self.sidebar.forget_drawn();
        if self.rack_shown() {
            return self.rack_sidebar(window, cx);
        }
        self.keep_turning(false, cx);
        if self.sidebar.collapsed {
            return self.collapsed_sidebar(cx).into_any_element();
        }
        let (sessions, any_session) = self.session_list(window, cx);
        let theme = &self.settings.theme().sidebar;
        let tooltip_theme = self.settings.theme().menu.clone();
        let collapse = div()
            .id("sidebar-collapse")
            .debug_selector(|| "sidebar-collapse".into())
            .px(px(4.))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .cursor_pointer()
            .hover(|button| {
                button
                    .bg(hsla(theme.item_hover_background))
                    .text_color(hsla(theme.item_text))
            })
            .tooltip(crate::tooltip::Tooltip::with_shortcut(
                "Collapse sidebar",
                "⇧⌘\\",
                tooltip_theme,
            ))
            .child("«")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.toggle_sidebar_collapse(cx)),
            );
        let new = div()
            .id("workspace-new")
            .debug_selector(|| "workspace-new".into())
            .px(px(4.))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .text_size(px(theme.font_size + 2.))
            .cursor_pointer()
            .hover(|button| {
                button
                    .bg(hsla(theme.item_hover_background))
                    .text_color(hsla(theme.item_text))
            })
            .child("+")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.new_workspace(window, cx)),
            );
        let title = self.section_title(SidebarSection::Workspaces, "WORKSPACES", cx);
        let theme = &self.settings.theme().sidebar;
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .pt(px(10.))
            .pb(px(6.))
            .px(px(PADDING))
            .text_size(px(crate::theme::small_text(theme.font_size)))
            .text_color(hsla(theme.section_header_text))
            .child(title)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(new)
                    .child(collapse),
            );
        let mut position = 0;
        let mut headings = 0;
        let workspaces_folded = self.section_folded(SidebarSection::Workspaces);
        // The rows of a folded section are not drawn.
        let listed = if workspaces_folded {
            Vec::new()
        } else {
            self.sidebar_rows(cx)
        };
        let gutter = listed.iter().any(|row| {
            matches!(
                row,
                SidebarRow::Heading(_) | SidebarRow::Workspace { group: Some(_), .. }
            )
        });
        let states = self.workspace_states(cx);
        let rows = listed
            .into_iter()
            .map(|row| match row {
                SidebarRow::Workspace {
                    id,
                    depth,
                    branch,
                    group,
                } => {
                    position += 1;
                    let place = RowPlace {
                        depth,
                        branch,
                        group,
                        gutter,
                    };
                    let state = states.get(&id).copied();
                    self.workspace_row(position - 1, id, place, state, cx)
                        .into_any_element()
                }
                SidebarRow::Heading(group) => {
                    headings += 1;
                    self.repository_heading(headings - 1, group, cx)
                        .into_any_element()
                }
            })
            .collect::<Vec<_>>();
        div()
            .id("sidebar")
            .debug_selector(|| "sidebar".into())
            .map(|sidebar| self.sidebar_keys(sidebar, cx))
            .flex()
            .flex_col()
            .flex_none()
            .w(px(WIDTH))
            .flex_1()
            .min_h_0()
            // A blurred window draws this color under the sidebar already;
            // drawn again, its alpha would tint the sidebar twice.
            .when(!self.settings.theme().window.blurred, |sidebar| {
                sidebar.bg(hsla(theme.background))
            })
            .font_family(theme.font_family.clone())
            .text_size(px(theme.font_size))
            // What takes the keyboard is an element that nothing is drawn
            // in, so that a press on a row, which may give the keyboard
            // to a pane, does not take it to the sidebar.
            .child(
                div()
                    .key_context(CURSOR_CONTEXT)
                    .track_focus(&self.sidebar.focus),
            )
            .child(header)
            .when(!workspaces_folded, |sidebar| {
                sidebar.child(
                    div()
                        .id("workspace-list")
                        .debug_selector(|| "workspace-list".into())
                        .px(px(6.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .map(|list| {
                            if any_session {
                                list.flex_none().max_h(relative(0.5))
                            } else {
                                list.flex_1().min_h_0()
                            }
                        })
                        .overflow_y_scroll()
                        .children(rows),
                )
            })
            .child(self.bots_section(cx))
            .child(sessions)
            .into_any_element()
    }

    /// What the keys do in the sidebar: the fields and buttons in it
    /// take the keyboard too; the arrows are the sidebar's only while it
    /// has it.
    fn sidebar_keys(
        &self,
        sidebar: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        sidebar
            .key_context(SIDEBAR_CONTEXT)
            .on_action(cx.listener(|this, _: &CursorDown, _, cx| this.move_cursor(1, cx)))
            .on_action(cx.listener(|this, _: &CursorUp, _, cx| this.move_cursor(-1, cx)))
            .on_action(cx.listener(|this, _: &Choose, window, cx| this.choose(window, cx)))
            .on_action(cx.listener(|this, _: &Fold, _, cx| this.fold_at_cursor(true, cx)))
            .on_action(cx.listener(|this, _: &Unfold, _, cx| this.fold_at_cursor(false, cx)))
            .on_action(
                cx.listener(|this, _: &OpenRowMenu, window, cx| this.open_row_menu(window, cx)),
            )
            .on_action(cx.listener(|this, _: &LeaveSidebar, window, cx| {
                if this.sidebar.cursor.is_some() {
                    this.leave_sidebar(window, cx);
                }
            }))
    }

    /// The sidebar with the rack in place of the Workspaces part: the
    /// rack, and beside it, while the sidebar is opened, the Bots and
    /// Sessions parts. With the shelf of the sessions and bots, they
    /// are never beside it.
    fn rack_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let lists = self.rack_lists_shown().then(|| {
            let (sessions, _) = self.session_list(window, cx);
            let border = {
                let theme = &self.settings.theme().sidebar;
                crate::design::subtle_border_over(
                    theme.border,
                    theme.background,
                    theme.background_alpha,
                )
            };
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w(px(WIDTH))
                .h_full()
                .min_h_0()
                .border_l_1()
                .border_color(border)
                .child(self.bots_section(cx))
                .child(sessions)
        });
        let rack = self.workspace_rack(window, cx);
        let theme = &self.settings.theme().sidebar;
        div()
            .id("sidebar")
            .debug_selector(|| "sidebar".into())
            .map(|sidebar| self.sidebar_keys(sidebar, cx))
            .flex()
            .flex_none()
            .w(px(self.sidebar_width()))
            .flex_1()
            .min_h_0()
            // A blurred window draws this color under the sidebar already;
            // drawn again, its alpha would tint the sidebar twice.
            .when(!self.settings.theme().window.blurred, |sidebar| {
                sidebar.bg(hsla(theme.background))
            })
            .font_family(theme.font_family.clone())
            .text_size(px(theme.font_size))
            .child(
                div()
                    .key_context(CURSOR_CONTEXT)
                    .track_focus(&self.sidebar.focus),
            )
            .child(rack)
            .children(lists)
            .into_any_element()
    }

    /// The name of a repository whose tasks have no workspace of it to
    /// go under, with how many there are. A press folds or opens them.
    fn repository_heading(
        &self,
        position: usize,
        group: Group,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = &self.settings.theme().sidebar;
        let at = self.sidebar.cursor == Some(SidebarItem::Heading(group.repository.clone()));
        let repository = group.repository.clone();
        div()
            .id(("repository-heading", position))
            .debug_selector(move || format!("repository-heading-{position}"))
            .flex()
            .items_center()
            .gap(px(GAP))
            .py(px(4.))
            .pl(px(CHEVRON_INSET))
            .pr(px(PADDING))
            .text_size(px(crate::theme::small_text(theme.font_size)))
            .text_color(hsla(theme.section_header_text))
            .cursor_pointer()
            .hover(|row| row.bg(hsla(theme.item_hover_background)))
            .when(at, |row| row.bg(hsla(theme.item_hover_background)))
            .child(self.fold_mark_box().child(fold_mark(group.folded)))
            .child(div().flex_1().min_w_0().truncate().child(group.name()))
            .child(self.count_pill(group.tasks, false))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.toggle_folded(&repository, cx)),
            )
    }

    /// The name a workspace is shown by in the frame being drawn. See
    /// [`shown_workspace`](Self::shown_workspace).
    pub(crate) fn drawn_label(&self, id: WorkspaceId, cx: &App) -> String {
        self.drawn_workspace(id, cx).name
    }

    /// What a workspace is shown by in the frame being drawn.
    pub(crate) fn drawn_workspace(&self, id: WorkspaceId, cx: &App) -> ShownWorkspace {
        if self.sidebar.labels.borrow().is_empty() {
            *self.sidebar.labels.borrow_mut() = self.shown_workspaces(cx);
        }
        self.sidebar
            .labels
            .borrow()
            .get(&id)
            .cloned()
            .unwrap_or_default()
    }

    /// What a workspace is shown by in the sidebar: its
    /// [`workspace_label`](Self::workspace_label), and the first letter
    /// of it on its icon. The workspaces shown by one folder have a
    /// number after both, from 1 in the order of the list.
    pub fn shown_workspace(&self, id: WorkspaceId, cx: &App) -> Option<ShownWorkspace> {
        self.shown_workspaces(cx).remove(&id)
    }

    fn shown_workspaces(&self, cx: &App) -> HashMap<WorkspaceId, ShownWorkspace> {
        let ids: Vec<WorkspaceId> = self.workspaces.iter().map(|w| w.id()).collect();
        let folders: Vec<(WorkspaceId, Option<PathBuf>)> = ids
            .iter()
            .map(|id| (*id, self.workspace_folder(*id, cx)))
            .collect();
        let numbers = folder_numbers(&folders);
        ids.into_iter()
            .map(|id| {
                let label = self.workspace_label(id, cx).unwrap_or_default();
                let shown = match numbers.get(&id) {
                    Some(number) => ShownWorkspace {
                        icon: format!("{}{number}", initial(&label)),
                        name: format!("{label} {number}"),
                    },
                    None => ShownWorkspace {
                        icon: initial(&label),
                        name: label,
                    },
                };
                (id, shown)
            })
            .collect()
    }

    /// The box of the mark that folds a group: what is pressed.
    fn fold_mark_box(&self) -> gpui::Div {
        let theme = &self.settings.theme().sidebar;
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(CHEVRON))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            // The triangles are small in their font.
            .text_size(px(theme.font_size + 3.))
            .text_color(hsla(theme.section_header_text))
    }

    /// How many tasks a group has, apart from the mark that folds it.
    fn count_pill(&self, tasks: usize, active: bool) -> gpui::Div {
        let theme = &self.settings.theme().sidebar;
        let background = if active {
            theme.background
        } else {
            theme.item_hover_background
        };
        div()
            .flex_none()
            .px(px(6.))
            .rounded_full()
            .bg(hsla(background))
            .text_size(px(crate::theme::small_text(theme.font_size)))
            .text_color(hsla(theme.section_header_text))
            .child(tasks.to_string())
    }

    /// The state of each workspace with an agent that is at work or asks
    /// something of the user: that of the one that most needs the user.
    pub(crate) fn workspace_states(&self, cx: &App) -> HashMap<WorkspaceId, WorkState> {
        let mut states: HashMap<WorkspaceId, WorkState> = HashMap::new();
        for entry in self.session_entries(false, cx) {
            let SessionPlace::Pane { workspace, .. } = entry.place else {
                continue;
            };
            let state = shown_state(&entry).map(SessionState::work);
            let Some(state) = state.filter(|state| *state != WorkState::Idle) else {
                continue;
            };
            let kept = states.entry(workspace).or_insert(state);
            if state.urgency() > kept.urgency() {
                *kept = state;
            }
        }
        states
    }

    fn workspace_row(
        &self,
        position: usize,
        id: WorkspaceId,
        place: RowPlace,
        state: Option<WorkState>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = &self.settings.theme().sidebar;
        let workspace = self
            .workspaces
            .get(id)
            .expect("the row is of a workspace in the list");
        let ShownWorkspace { name: label, icon } = self.drawn_workspace(id, cx);
        let active = id == self.workspaces.selected();
        let at = self.sidebar.cursor == Some(SidebarItem::Workspace(id));
        let tabs = workspace.content().tabs.read(cx).tabs().len();
        let group = format!("workspace-row-{id}");
        let icon = div()
            .debug_selector(move || format!("workspace-icon-{position}"))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(ICON))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .bg(hsla(theme.workspace_color(workspace.color())))
            .text_color(hsla(theme.workspace_icon_text))
            .text_size(px(crate::theme::small_text(theme.font_size)))
            .font_weight(FontWeight::BOLD)
            .child(icon);
        // The name gives way to the field while it is being typed.
        let editor = self
            .renaming
            .as_ref()
            .filter(|renaming| renaming.id == id)
            .map(|renaming| renaming.editor.clone());
        let name = div()
            .min_w_0()
            .truncate()
            .text_color(hsla(theme.item_text))
            .when(active, |name| name.font_weight(FontWeight::SEMIBOLD))
            .child(label.clone());
        // The cross shows on the selected row and on the one under the
        // mouse.
        let close = div()
            .id(("workspace-close", id.get()))
            .debug_selector(move || format!("workspace-close-{position}"))
            .flex_none()
            .px(px(4.))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .text_color(hsla(theme.item_secondary_text))
            .hover(|close| close.text_color(hsla(theme.item_text)))
            .when(!active, |close| {
                close
                    .invisible()
                    .group_hover(group.clone(), |close| close.visible())
            })
            .child("×")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    // The press is not also one on the row.
                    cx.stop_propagation();
                    this.ask_to_close_workspace(id, window, cx);
                }),
            );
        // What the agents of the workspace do, by the one that most needs
        // the user.
        let state_mark = state.map(|state| {
            let color = hsla(state.sidebar_color(theme));
            div()
                .debug_selector(move || format!("workspace-state-{position}:{}", state.label()))
                .flex_none()
                .child(crate::icons::state(state, color, STATE_MARK))
        });
        // A dot after the name says that a pane of the workspace needs
        // the user, unless the state says it.
        let attention = workspace.content().tabs.read(cx).needs_attention(cx)
            && !state.is_some_and(WorkState::needs_user);
        let mark = attention.then(|| {
            div()
                .debug_selector(move || format!("workspace-attention-{position}"))
                .flex_none()
                .size(px(ATTENTION_MARK))
                .rounded_full()
                .bg(hsla(theme.attention))
        });
        // The repository's workspace folds and opens its tasks with a
        // mark that says how many there are.
        let count = place.group.as_ref().map(|group| {
            self.count_pill(group.tasks, active)
                .debug_selector(move || format!("workspace-count-{position}"))
        });
        let fold = match place.group {
            Some(group) => {
                let repository = group.repository.clone();
                let fold = self
                    .fold_mark_box()
                    .id(("workspace-fold", id.get()))
                    .debug_selector(move || format!("workspace-fold-{position}"))
                    .hover(|fold| {
                        fold.bg(hsla(theme.item_active_background))
                            .text_color(hsla(theme.item_text))
                    })
                    .child(fold_mark(group.folded))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            // The press is not also one on the row.
                            cx.stop_propagation();
                            this.toggle_folded(&repository, cx);
                        }),
                    );
                Some(fold.into_any_element())
            }
            // The rows without a group leave the room of the mark, so
            // that the icons stand in one column.
            None if place.gutter && place.depth == 0 => {
                Some(div().flex_none().size(px(CHEVRON)).into_any_element())
            }
            None => None,
        };
        // A task's workspace says its branch, as the mock's tasks do, and
        // the others how many tabs they have: in small letters after the
        // name, on the same line. The tasks made at once from one request
        // say so, and which of them each is.
        let batch = self
            .task_of_workspace(id)
            .and_then(|task| self.task_batch_place(task.id))
            .map(|(at, of)| {
                div()
                    .debug_selector(move || format!("workspace-batch-{position}"))
                    .flex_none()
                    .child(format!("同じ依頼 {at}/{of}"))
            });
        let secondary = match place.branch {
            Some(branch) => div()
                .debug_selector(move || format!("workspace-branch-{position}"))
                .min_w_0()
                .truncate()
                .child(branch),
            None => div()
                .debug_selector(move || format!("workspace-tabs-{position}"))
                .flex_none()
                .child(tab_count(tabs)),
        };
        let secondary = div()
            .flex()
            .flex_initial()
            .min_w_0()
            .items_center()
            .gap(px(GAP))
            .text_size(px(crate::theme::small_text(theme.font_size)))
            .text_color(hsla(theme.item_secondary_text))
            .child(secondary)
            .children(batch);
        let name = name.flex_initial();
        let top = div()
            .flex()
            .items_center()
            .gap(px(GAP))
            .min_h(px(ICON))
            .children(fold)
            .child(icon)
            .map(|top| match editor {
                Some(editor) => top.child(editor),
                None => top
                    .child(name)
                    .child(secondary)
                    .child(div().flex_1())
                    .children(mark)
                    .children(state_mark)
                    .children(count)
                    .child(close),
            });
        // Where the row's first thing starts: the mark of a group at the
        // edge, a task under the icon of its group.
        let left = if place.depth > 0 {
            CHEVRON_INSET + CHEVRON + GAP + INDENT
        } else if place.gutter {
            CHEVRON_INSET
        } else {
            PADDING
        };
        div()
            .id(("workspace", id.get()))
            .debug_selector(move || format!("workspace-{position}"))
            .group(group)
            .child(self.sidebar.drawn_at(SidebarItem::Workspace(id)))
            .flex()
            .flex_col()
            .relative()
            .overflow_hidden()
            .rounded(px(crate::theme::RADIUS_CARD))
            .py(px(6.))
            .pl(px((left - INDICATOR - 6.).max(6.)))
            .pr(px(PADDING - 4.))
            // A line down the left of the tasks of a group, under the
            // mark that folds it.
            .when(place.depth > 0, |row| {
                row.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px((CHEVRON_INSET + CHEVRON / 2. - INDICATOR - 6.).max(2.)))
                        .w(px(1.))
                        .bg(crate::design::subtle_border_over(
                            theme.border,
                            theme.background,
                            theme.background_alpha,
                        )),
                )
            })
            .border_l(px(INDICATOR))
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .map(|row| {
                if active {
                    row.bg(hsla(theme.item_active_background))
                        .border_color(hsla(theme.item_active_indicator))
                        .child(crate::design::top_highlight_bar(
                            theme.item_active_background,
                        ))
                } else if at {
                    row.bg(hsla(theme.item_hover_background))
                } else {
                    row.hover(|row| row.bg(hsla(theme.item_hover_background)))
                }
            })
            // The cursor on the selected row is a line of the text's
            // color in place of the accent.
            .when(active && at, |row| row.border_color(hsla(theme.item_text)))
            .child(top)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    // A press in the field belongs to the field.
                    if this.renaming() == Some(id) {
                        return;
                    }
                    if event.click_count >= 2 {
                        this.start_renaming(id, window, cx);
                    } else {
                        this.select_workspace(id, window, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if this.renaming() == Some(id) {
                        return;
                    }
                    let target = crate::context_menu::MenuTarget::Workspace(id);
                    this.open_context_menu(target, event.position, window, cx);
                }),
            )
    }
}
