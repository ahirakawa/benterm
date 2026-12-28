//! The tabs of a window, each with a grid of panes, and the bar that shows
//! them.
//!
//! The order, the selection and the names the user gives tabs live in a
//! [`TabList`], which knows nothing about the screen. This view connects
//! the list to the keys, the mouse and the grids.

use std::cell::Cell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use benterm_core::ProgressKind;
use benterm_layout::titlebar::nearest_tab;
use benterm_layout::{PaneId, PanePlace, TabError, TabId, TabList};
use benterm_terminal::{FinishedCommand, Notification};
use gpui::prelude::FluentBuilder;
use gpui::{
    Action, App, AppContext, Context, Entity, EntityId, EventEmitter, InteractiveElement,
    IntoElement, KeyBinding, MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render,
    ScrollHandle, StatefulInteractiveElement, Styled, Subscription, Window, actions, div, px,
};

use crate::APP_NAME;
use crate::name_editor::{NameEditor, NameEditorEvent};
use crate::pane_grid::{
    FirstPane, PaneGrid, PaneGridEvent, RestoredPanes, SpawnTerminal, spawn_in,
};
use crate::tab_panes::PaneListHover;
use crate::terminal_view::hsla;
use crate::theme::{ProgramColors, TabTheme, Theme};

actions!(
    tab,
    [
        /// Opens a tab right of the selected one, with a shell in it.
        NewTab,
        /// Closes the focused pane, or the tab with its last pane, or the
        /// window with its last tab.
        Close,
        CloseOtherTabs,
        /// Selects the tab on the right, or the first after the last.
        SelectNextTab,
        /// Selects the tab on the left, or the last before the first.
        SelectPreviousTab,
        SelectLastTab,
        /// Starts typing a name for the selected tab, which it shows in
        /// place of the title of its program. An empty name takes the name
        /// away.
        RenameTab,
    ]
);

/// Selects the tab with this number, counted from 1 on the left, or the
/// last tab if there are fewer.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = tab, no_json)]
pub struct GotoTab(pub usize);

actions!(
    pane,
    [
        /// Moves the focused pane to a new tab of its own, right of the
        /// selected one.
        MoveToTabOfItsOwn,
    ]
);

/// Moves the focused pane to the tab with this id, of the same workspace,
/// beside the focused pane there.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = pane, no_json)]
pub struct MoveToTab(pub TabId);

/// The key context of the group, which its bindings are limited to.
const KEY_CONTEXT: &str = "TabGroup";

/// Binds the tab keys, which follow Ghostty's macOS defaults.
pub fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    let mut bindings = vec![
        KeyBinding::new("cmd-t", NewTab, context),
        KeyBinding::new("cmd-w", Close, context),
        // Safari's key for the same; Ghostty has no such command.
        KeyBinding::new("cmd-alt-w", CloseOtherTabs, context),
        // Ghostty binds no key to the same; Option is for a tab as with
        // Close Other Tabs, and Shift for a workspace, as Cmd-Shift-R
        // renames one.
        KeyBinding::new("cmd-alt-r", RenameTab, context),
        KeyBinding::new("cmd-9", SelectLastTab, context),
        // The same keys as macOS reports them with the shifted character.
        // The command palette shows the binding added last, so the one
        // written as on the keyboard comes second.
        KeyBinding::new("cmd-{", SelectPreviousTab, context),
        KeyBinding::new("cmd-shift-[", SelectPreviousTab, context),
        KeyBinding::new("cmd-}", SelectNextTab, context),
        KeyBinding::new("cmd-shift-]", SelectNextTab, context),
    ];
    let numbers = [
        "cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8",
    ];
    for (index, key) in numbers.into_iter().enumerate() {
        bindings.push(KeyBinding::new(key, GotoTab(index + 1), context));
    }
    cx.bind_keys(bindings);
}

const BAR_HEIGHT: f32 = 32.;
/// The height of a tab, which is round at both ends.
const TAB_HEIGHT: f32 = 24.;
/// The space between two tabs, and before the first.
const TAB_GAP: f32 = 4.;
/// The space on each side of a tab's text.
const TAB_PADDING: f32 = 14.;
const NEW_TAB_BUTTON: f32 = 24.;

/// The side of the dot before the label of a tab with a pane that needs
/// the user.
const ATTENTION_MARK: f32 = 6.;

/// The width of the field for a tab's name, which takes the place of the
/// label while the name is typed.
const NAME_FIELD_WIDTH: f32 = 140.;
/// The opacity of the icon of a tab that is not the selected one.
const UNSELECTED_ICON: f32 = 0.5;

/// The label a tab shows while the program in its focused pane has set no
/// title.
pub(crate) const UNTITLED: &str = "Terminal";

/// What a tab group tells the window it is in.
#[derive(Clone, Debug, PartialEq)]
pub enum TabGroupEvent {
    /// The selected tab, or the title of its focused pane, changed.
    TitleChanged,
    /// The program of a pane asked for a notification.
    Notified(PaneId, Notification),
    CommandFinished(PaneId, FinishedCommand),
    Emptied,
    /// A right click on a pane asked for its menu at this point in the
    /// window.
    MenuRequested(PaneId, Point<Pixels>),
    /// A right click on a tab asked for its menu at this point in the
    /// window.
    TabMenuRequested(TabId, Point<Pixels>),
    /// A command-click on a web address in the terminal of a pane.
    OpenUrl(PaneId, String),
    /// A command-click on an existing file or folder path in the terminal
    /// of a pane.
    OpenPath(PaneId, PathBuf),
    /// A pane's program failed on startup, right before the pane closes.
    StartupFailed(PaneId, crate::toast::StartupFailure),
    /// The user closed a pane of a tab that has others, which was at the
    /// place. The tab's grid holds what it showed; see
    /// [`PaneGrid::take_closed`].
    PaneClosed {
        tab: TabId,
        pane: PaneId,
        place: PanePlace,
    },
    /// The user closed a tab that was at `position`, counted from 0 on
    /// the left, with the name it had. The group holds its panes for
    /// [`TabGroup::take_closed_tab`] to take, in the same update.
    TabClosed {
        tab: TabId,
        position: usize,
        name: Option<String>,
    },
}

struct Tab {
    grid: Entity<PaneGrid>,
    _events: Subscription,
}

/// A tab whose name is being typed.
struct Renaming {
    id: TabId,
    editor: Entity<NameEditor>,
    _subscriptions: [Subscription; 2],
}

/// The tabs of a workspace.
pub struct TabGroup {
    tabs: TabList<Tab>,
    renaming: Option<Renaming>,
    spawn: SpawnTerminal,
    pub(crate) theme: Theme,
    /// The scroll of the tabs in the bar when there are more than fit.
    scroll: ScrollHandle,
    /// The space at the left of the bar for the traffic lights over it.
    leading_inset: f32,
    /// The height left between the bar and the panes for the shelf of
    /// the window, which draws it there.
    shelf_space: f32,
    /// The panes of the tabs the user closed, until the window takes them.
    closed: Vec<(TabId, Entity<PaneGrid>)>,
    /// Where the mouse is over the tabs, and which tab shows the list of
    /// its panes.
    pub(crate) pane_hover: PaneListHover,
    /// The tabs out of full view in the bar as it was drawn last.
    hidden: Rc<Cell<HiddenTabs>>,
    /// Those the bar shows the counts of now.
    shown_hidden: HiddenTabs,
    /// Whether the bar scrolls the selected tab into view, as it does
    /// until the user scrolls the tabs.
    follow_selected: bool,
}

/// How many tabs the bar hides at its left and at its right, and whether
/// the selected tab is in full view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct HiddenTabs {
    before: usize,
    after: usize,
    selected_in_view: bool,
}

impl HiddenTabs {
    /// Counts the tabs of the list `scroll` scrolls that are out of its
    /// view, partly or wholly; `selected` is the place of the selected
    /// tab.
    fn of(scroll: &ScrollHandle, selected: usize) -> Self {
        // A tab is out of view by more than rounding.
        const SLACK: f32 = 0.5;
        let view = scroll.bounds();
        let offset = f32::from(scroll.offset().x);
        let (left, right) = (f32::from(view.left()), f32::from(view.right()));
        let mut hidden = Self {
            selected_in_view: true,
            ..Self::default()
        };
        for place in 0..scroll.children_count() {
            let Some(tab) = scroll.bounds_for_item(place) else {
                continue;
            };
            let start = f32::from(tab.left()) + offset;
            let end = f32::from(tab.right()) + offset;
            if start < left - SLACK {
                hidden.before += 1;
            } else if end > right + SLACK {
                hidden.after += 1;
            } else {
                continue;
            }
            // A tab wider than the list is never in full view: it counts
            // as in view, so that the bar does not scroll to it forever.
            if place == selected && end - start <= right - left {
                hidden.selected_in_view = false;
            }
        }
        hidden
    }
}

impl TabGroup {
    /// A group with one tab whose single pane is `first`. `spawn` starts
    /// the terminals of every later pane and tab.
    pub fn new(
        first: FirstPane,
        spawn: SpawnTerminal,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let tab = Self::new_tab_with(first, spawn.clone(), theme.clone(), window, cx);
        Self {
            tabs: TabList::new(tab),
            renaming: None,
            spawn,
            theme,
            scroll: ScrollHandle::new(),
            leading_inset: 0.,
            shelf_space: 0.,
            closed: Vec::new(),
            pane_hover: PaneListHover::default(),
            hidden: Rc::default(),
            shown_hidden: HiddenTabs::default(),
            follow_selected: true,
        }
    }

    fn new_tab_with(
        first: FirstPane,
        spawn: SpawnTerminal,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Tab {
        let grid = cx.new(|cx| PaneGrid::new(first, spawn, theme, window, cx));
        Self::tab_with(grid, window, cx)
    }

    /// A tab showing `grid`, whose events the group follows.
    fn tab_with(grid: Entity<PaneGrid>, window: &mut Window, cx: &mut Context<Self>) -> Tab {
        let events = cx.subscribe_in(&grid, window, |this, grid, event, window, cx| {
            this.on_grid_event(grid.entity_id(), event.clone(), window, cx);
        });
        Tab {
            grid,
            _events: events,
        }
    }

    /// A group with a tab for each of `tabs`, the panes of a saved
    /// session whose terminals have started. `selected` counts the tabs
    /// from 0. There has to be a tab.
    pub fn restored(
        tabs: Vec<RestoredPanes>,
        selected: usize,
        spawn: SpawnTerminal,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let tabs = tabs
            .into_iter()
            .map(|panes| {
                let (spawn, theme) = (spawn.clone(), theme.clone());
                let grid = cx.new(|cx| PaneGrid::restored(panes, spawn, theme, window, cx));
                Self::tab_with(grid, window, cx)
            })
            .collect();
        Self {
            tabs: TabList::from_tabs(tabs, selected).expect("a saved workspace has a tab"),
            renaming: None,
            spawn,
            theme,
            scroll: ScrollHandle::new(),
            leading_inset: 0.,
            shelf_space: 0.,
            closed: Vec::new(),
            pane_hover: PaneListHover::default(),
            hidden: Rc::default(),
            shown_hidden: HiddenTabs::default(),
            follow_selected: true,
        }
    }

    /// The tabs from left to right.
    pub fn tabs(&self) -> Vec<TabId> {
        self.tabs.ids()
    }

    pub fn selected(&self) -> TabId {
        self.tabs.selected()
    }

    /// The panes of a tab.
    pub fn grid(&self, id: TabId) -> Option<&Entity<PaneGrid>> {
        self.tabs.get(id).map(|tab| &tab.grid)
    }

    pub fn selected_grid(&self) -> &Entity<PaneGrid> {
        &self.tabs.selected_tab().grid
    }

    /// Takes the panes of the tab `id`, which the user closed. Dropped in
    /// the update that takes them, they end their programs.
    pub(crate) fn take_closed_tab(&mut self, id: TabId) -> Option<Entity<PaneGrid>> {
        let at = self.closed.iter().position(|(tab, _)| *tab == id)?;
        Some(self.closed.remove(at).1)
    }

    /// What starts the terminals of the group's new tabs.
    pub(crate) fn spawn(&self) -> &SpawnTerminal {
        &self.spawn
    }

    /// Opens a closed tab again at `position`, counted from 0 on the
    /// left, with `panes` and `name`, and gives it the keyboard.
    pub(crate) fn reopen_tab(
        &mut self,
        panes: RestoredPanes,
        position: usize,
        name: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabId {
        let (spawn, theme) = (self.spawn.clone(), self.theme.clone());
        let grid = cx.new(|cx| PaneGrid::restored(panes, spawn, theme, window, cx));
        let id = self.tabs.open(Self::tab_with(grid, window, cx));
        let _ = self.tabs.move_to(id, position);
        if let Some(name) = name {
            self.rename_tab(id, name, cx);
        }
        self.show_selected(true, window, cx);
        id
    }

    /// The text a tab shows: the name the user gave it, or else the title
    /// of its focused pane, or else the program in front of that pane, or
    /// the folder of a shell.
    pub fn label(&self, id: TabId, cx: &App) -> String {
        self.name_or_title(id, cx)
            .or_else(|| {
                let grid = self.grid(id)?.read(cx);
                grid.short_name(grid.focused(), cx)
            })
            .unwrap_or_else(|| UNTITLED.into())
    }

    fn name_or_title(&self, id: TabId, cx: &App) -> Option<String> {
        if let Some(name) = self.tabs.name(id) {
            return Some(name.to_owned());
        }
        self.grid(id).and_then(|grid| grid.read(cx).title(cx))
    }

    /// How many tabs do not fit in the bar at its left and at its right,
    /// as the bar was drawn last.
    pub fn hidden_tabs(&self) -> (usize, usize) {
        let hidden = self.hidden.get();
        (hidden.before, hidden.after)
    }

    /// Shows the counts of the hidden tabs measured in the last frame,
    /// and scrolls the selected tab back into view if they pushed it out.
    /// GPUI scrolls to a tab with the place the list had in the frame
    /// before, so a count that comes or goes can leave the tab short of
    /// it: the next frame scrolls again.
    fn update_hidden(&mut self) {
        let measured = self.hidden.get();
        if self.follow_selected
            && !measured.selected_in_view
            && let Some(place) = self.tabs().iter().position(|id| *id == self.selected())
        {
            self.scroll.scroll_to_item(place);
        }
        self.shown_hidden = measured;
    }

    /// The name the user gave a tab, if they gave it one.
    pub fn name(&self, id: TabId) -> Option<&str> {
        self.tabs.name(id)
    }

    /// Gives a tab a name, or takes its name away with an empty one. A
    /// name of more than one line is refused.
    pub fn rename_tab(&mut self, id: TabId, name: &str, cx: &mut Context<Self>) {
        if self.tabs.rename(id, name).is_ok() {
            if id == self.tabs.selected() {
                cx.emit(TabGroupEvent::TitleChanged);
            }
            cx.notify();
        }
    }

    /// The tab whose name is being typed, if one is.
    pub fn renaming(&self) -> Option<TabId> {
        self.renaming.as_ref().map(|renaming| renaming.id)
    }

    /// Puts a field in the place of a tab's label and gives it the
    /// keyboard, as for a workspace's name. Enter takes the name, and an
    /// empty one takes the name away; Escape or leaving the field keeps
    /// the label as it was. A tab whose name is already being typed keeps
    /// its field and what is in it.
    pub fn start_renaming(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming() == Some(id) || self.tabs.get(id).is_none() {
            return;
        }
        let text = self.tabs.name(id).unwrap_or_default();
        let theme = self.theme.tabs.clone();
        let editor = cx.new(|cx| NameEditor::new(text, theme, cx));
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
    /// and gives the keyboard back to the selected tab.
    fn finish_renaming(&mut self, name: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(renaming) = self.renaming.take() else {
            return;
        };
        if let Some(name) = name {
            self.rename_tab(renaming.id, name, cx);
        }
        self.show_selected(true, window, cx);
    }

    /// Ends the typing of a name whose tab has closed. Returns whether it
    /// did, and so whether the keyboard was in the field.
    fn end_renaming_of_closed_tab(&mut self) -> bool {
        let closed = self
            .renaming
            .as_ref()
            .is_some_and(|renaming| self.tabs.get(renaming.id).is_none());
        if closed {
            self.renaming = None;
        }
        closed
    }

    /// Opens a tab right of the selected one with a new shell, and selects
    /// it. The shell starts in the directory of the selected tab's focused
    /// pane.
    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let directory = self.selected_grid().read(cx).directory_for_new_terminal(cx);
        let size = crate::pane_area::terminal_size(window, &self.theme, cx);
        let theme = &self.theme.terminal;
        let first = FirstPane::start(&self.spawn, theme, directory.as_deref(), size);
        let first = match first {
            Ok(first) => first,
            Err(error) => {
                eprintln!("benterm: could not start a terminal for the new tab: {error}");
                return;
            }
        };
        let tab = Self::new_tab_with(first, self.spawn.clone(), self.theme.clone(), window, cx);
        self.tabs.open(tab);
        self.show_selected(true, window, cx);
    }

    /// Opens a tab right of the selected one with a new shell in
    /// `directory`, which `command` is typed into first, and selects it.
    pub(crate) fn new_tab_typing(
        &mut self,
        directory: &Path,
        command: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let size = crate::pane_area::terminal_size(window, &self.theme, cx).unwrap_or_default();
        let (spawn, theme) = (&self.spawn, &self.theme.terminal);
        let first = FirstPane::start_with(|pane| {
            let mut started = spawn_in(spawn, pane, theme, Some(directory), size)?;
            started.type_first(command);
            Ok(started)
        });
        let first = match first {
            Ok(first) => first,
            Err(error) => {
                eprintln!("benterm: could not start a terminal for the new tab: {error}");
                return;
            }
        };
        let tab = Self::new_tab_with(first, self.spawn.clone(), self.theme.clone(), window, cx);
        self.tabs.open(tab);
        self.show_selected(true, window, cx);
    }

    /// Opens a tab right of the selected one for a terminal that has been
    /// running behind the window. With `select` the tab is shown and gets
    /// the keyboard; without, the selection and the keyboard stay where
    /// they are, so a program that opens tabs does not take them from the
    /// user.
    pub(crate) fn open_tab_adopting(
        &mut self,
        lone: crate::pane_grid::LoneTerminal,
        select: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabId {
        let (spawn, theme) = (self.spawn.clone(), self.theme.clone());
        let grid = cx.new(|cx| PaneGrid::adopting(lone, spawn, theme, window, cx));
        let tab = Self::tab_with(grid, window, cx);
        let before = self.tabs.selected();
        let id = self.tabs.open(tab);
        if select {
            self.show_selected(true, window, cx);
        } else {
            let _ = self.tabs.select(before);
            cx.notify();
        }
        id
    }

    /// Replaces every tab with one for a terminal that has been running
    /// behind the window, and gives it the keyboard. The tabs there were
    /// close with their panes.
    pub(crate) fn replace_with_adopted(
        &mut self,
        lone: crate::pane_grid::LoneTerminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (spawn, theme) = (self.spawn.clone(), self.theme.clone());
        let grid = cx.new(|cx| PaneGrid::adopting(lone, spawn, theme, window, cx));
        self.tabs = TabList::new(Self::tab_with(grid, window, cx));
        self.renaming = None;
        self.show_selected(true, window, cx);
    }

    /// The focused pane of the selected tab, if it may be moved to
    /// another tab: while it has the keyboard, and is not drawn by the
    /// peek, and unless a bot runs in it.
    pub(crate) fn movable_pane(&self, window: &Window, cx: &App) -> Option<PaneId> {
        let grid = self.selected_grid().read(cx);
        let pane = grid.focused();
        let bot = grid.terminal(pane).is_some_and(|view| view.read(cx).bot);
        (grid.pane_has_focus(pane, window, cx) && !grid.is_hidden(pane) && !bot).then_some(pane)
    }

    /// The commands that move the focused pane, with their names, if it
    /// may be moved: to a new tab, unless the pane is alone in its tab,
    /// and to each other tab.
    pub(crate) fn move_commands(
        &self,
        window: &Window,
        cx: &App,
    ) -> Vec<(String, Box<dyn Action>)> {
        if self.movable_pane(window, cx).is_none() {
            return Vec::new();
        }
        let selected = self.tabs.selected();
        let mut commands: Vec<(String, Box<dyn Action>)> = Vec::new();
        if self.selected_grid().read(cx).panes().len() > 1 {
            let name = crate::command_match::command_name(MoveToTabOfItsOwn.name());
            commands.push((name, Box::new(MoveToTabOfItsOwn)));
        }
        for id in self.tabs.ids().into_iter().filter(|id| *id != selected) {
            let name = format!("Pane: Move To Tab: {}", self.label(id, cx));
            commands.push((name, Box::new(MoveToTab(id))));
        }
        commands
    }

    /// Moves the focused pane of the selected tab to the tab `to`, or to a
    /// new tab right of the selected one without it, and selects that tab
    /// with the keyboard in the pane. The pane keeps its id and what runs
    /// in it, and splits the focused pane of the tab it goes to. A tab
    /// left without panes closes. A pane alone in its tab stays where it
    /// is rather than going to a new tab, and a tab too small for another
    /// pane does not take it.
    pub(crate) fn move_focused_pane(
        &mut self,
        to: Option<TabId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pane) = self.movable_pane(window, cx) else {
            return;
        };
        let from = self.tabs.selected();
        let source = self.selected_grid().clone();
        let (content, marked, alone) = {
            let grid = source.read(cx);
            (
                grid.content(pane),
                grid.needs_attention(pane),
                grid.panes().len() == 1,
            )
        };
        let Some(content) = content else {
            return;
        };
        let to = match to {
            Some(to) if to == from => return,
            Some(to) => {
                let Some(grid) = self.grid(to).cloned() else {
                    return;
                };
                let taken = grid.update(cx, |grid, cx| {
                    grid.take_in(pane, content, marked, window, cx)
                });
                if taken.is_err() {
                    return;
                }
                to
            }
            None if alone => return,
            None => {
                let (spawn, theme) = (self.spawn.clone(), self.theme.clone());
                let grid = cx.new(|cx| PaneGrid::holding(pane, content, spawn, theme, window, cx));
                if marked {
                    let marks = HashSet::from([pane]);
                    grid.update(cx, |grid, cx| grid.set_attention(&marks, cx));
                }
                self.tabs.open(Self::tab_with(grid, window, cx))
            }
        };
        if alone {
            let _ = self.close_and_tell(from, false, cx);
            self.end_renaming_of_closed_tab();
        } else {
            source.update(cx, |grid, cx| grid.let_go(pane, cx));
        }
        if self.tabs.select(to).is_ok() {
            self.show_selected(true, window, cx);
        }
    }

    /// Closes the focused pane of the selected tab. With its last pane the
    /// tab closes, and with the last tab the window.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_grid()
            .clone()
            .update(cx, |grid, cx| grid.close_focused(window, cx));
    }

    /// Selects a tab and gives the keyboard to its focused pane.
    pub fn select(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.select(id).is_ok() {
            self.show_selected(true, window, cx);
        }
    }

    /// Moves a tab to `position`, counted from 0 on the left.
    pub fn move_tab(&mut self, id: TabId, position: usize, cx: &mut Context<Self>) {
        if self.tabs.move_to(id, position).is_ok() {
            cx.notify();
        }
    }

    fn select_with(
        &mut self,
        change: impl FnOnce(&mut TabList<Tab>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.tabs.selected();
        change(&mut self.tabs);
        if self.tabs.selected() != before {
            self.show_selected(true, window, cx);
        }
    }

    /// Whether the keyboard focus is in one of the group's panes.
    pub(crate) fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.tabs
            .iter()
            .any(|(_, tab)| tab.grid.read(cx).has_focus(window, cx))
    }

    /// Gives the keyboard to the selected tab's focused pane.
    pub fn focus_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_selected(true, window, cx);
    }

    /// Redraws with the selected tab in view in the bar, and with `focus`
    /// gives the keyboard to its focused pane.
    fn show_selected(&mut self, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(position) = self.tabs.position(self.tabs.selected()) {
            self.scroll.scroll_to_item(position);
        }
        self.follow_selected = true;
        if focus {
            self.selected_grid()
                .clone()
                .update(cx, |grid, cx| grid.focus_terminal(window, cx));
        }
        cx.emit(TabGroupEvent::TitleChanged);
        cx.notify();
    }

    fn tab_of(&self, grid: EntityId) -> Option<TabId> {
        self.tabs
            .iter()
            .find(|(_, tab)| tab.grid.entity_id() == grid)
            .map(|(id, _)| id)
    }

    /// Closes every tab but `id`, with their panes, and selects `id`.
    pub(crate) fn close_other_tabs(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.get(id).is_none() {
            return;
        }
        // The keyboard goes to the tab left only if it was in the group.
        let had_focus = self.has_focus(window, cx);
        for other in self.tabs.ids() {
            if other != id {
                let _ = self.close_and_tell(other, true, cx);
            }
        }
        let renamed = self.end_renaming_of_closed_tab();
        let _ = self.tabs.select(id);
        self.show_selected(had_focus || renamed, window, cx);
    }

    /// Closes a tab and its panes. The last tab empties the group.
    pub(crate) fn close_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.close_tab_with(id, true, window, cx);
    }

    /// Closes a tab and returns what it held. With `keep`, as when the
    /// user closes it, the window is told what it was, to open it again.
    fn close_and_tell(
        &mut self,
        id: TabId,
        keep: bool,
        cx: &mut Context<Self>,
    ) -> Result<Tab, TabError> {
        let position = self.tabs.position(id);
        let name = self.tabs.name(id).map(str::to_owned);
        let closed = self.tabs.close(id);
        if let (true, Ok(tab), Some(position)) = (keep, &closed, position) {
            // Not in the event: an entity in an event is let go only in
            // the next update, and with it the programs.
            self.closed.push((id, tab.grid.clone()));
            cx.emit(TabGroupEvent::TabClosed {
                tab: id,
                position,
                name,
            });
        }
        closed
    }

    fn close_tab_with(
        &mut self,
        id: TabId,
        keep: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_selected = self.tabs.selected() == id;
        // The tab that takes its place gets the keyboard only if the
        // closed one had it. A group in a workspace that is not shown, or
        // one whose window is taking a name, leaves the keyboard alone.
        let had_focus = self
            .grid(id)
            .is_some_and(|grid| grid.read(cx).has_focus(window, cx));
        let closed = self.close_and_tell(id, keep, cx);
        // The field for its name goes with it, and the keyboard with it.
        let renamed = closed.is_ok() && self.end_renaming_of_closed_tab();
        match closed {
            Ok(_) if was_selected || renamed => {
                self.show_selected(had_focus || renamed, window, cx)
            }
            Ok(_) => cx.notify(),
            Err(TabError::LastTab) => cx.emit(TabGroupEvent::Emptied),
            Err(_) => {}
        }
    }

    /// Whether a pane of a tab needs the user.
    pub fn tab_needs_attention(&self, id: TabId, cx: &App) -> bool {
        self.grid(id)
            .is_some_and(|grid| grid.read(cx).has_attention())
    }

    /// Whether a pane of any tab needs the user.
    pub fn needs_attention(&self, cx: &App) -> bool {
        self.tabs
            .iter()
            .any(|(_, tab)| tab.grid.read(cx).has_attention())
    }

    /// Marks the panes of the group that are among `marked`, and only
    /// those.
    pub(crate) fn set_attention(&mut self, marked: &HashSet<PaneId>, cx: &mut Context<Self>) {
        for (_, tab) in self.tabs.iter() {
            tab.grid
                .update(cx, |grid, cx| grid.set_attention(marked, cx));
        }
        cx.notify();
    }

    /// The title the window shows for the selected tab: its name, or the
    /// title of its focused pane.
    pub fn window_title(&self, cx: &App) -> String {
        self.name_or_title(self.tabs.selected(), cx)
            .unwrap_or_else(|| APP_NAME.into())
    }

    /// Where the tabs were drawn last, from left to right, in the window.
    fn tab_spans(&self) -> Vec<(f32, f32)> {
        let scrolled = f32::from(self.scroll.offset().x);
        (0..self.scroll.children_count())
            .filter_map(|place| self.scroll.bounds_for_item(place))
            .map(|tab| {
                let left = f32::from(tab.left()) + scrolled;
                (left, left + f32::from(tab.size.width))
            })
            .collect()
    }

    /// Leaves `inset` at the left of the bar, under the traffic lights.
    /// Leaves `space` between the bar and the panes, for the shelf.
    pub(crate) fn set_shelf_space(&mut self, space: f32, cx: &mut Context<Self>) {
        if self.shelf_space != space {
            self.shelf_space = space;
            cx.notify();
        }
    }

    pub(crate) fn set_leading_inset(&mut self, inset: f32, cx: &mut Context<Self>) {
        if self.leading_inset != inset {
            self.leading_inset = inset;
            cx.notify();
        }
    }

    /// Draws every tab with `theme`, and starts new ones with it.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        for (_, tab) in self.tabs.iter() {
            let theme = theme.clone();
            tab.grid.update(cx, |grid, cx| grid.set_theme(theme, cx));
        }
        if let Some(renaming) = &self.renaming {
            let field = theme.tabs.clone();
            renaming
                .editor
                .update(cx, |editor, cx| editor.set_theme(field, cx));
        }
        self.theme = theme;
        cx.notify();
    }

    fn on_grid_event(
        &mut self,
        grid: EntityId,
        event: PaneGridEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.tab_of(grid) else {
            return;
        };
        match event {
            PaneGridEvent::TitleChanged => {
                if id == self.tabs.selected() {
                    cx.emit(TabGroupEvent::TitleChanged);
                }
                // The tab's label follows the title.
                cx.notify();
            }
            PaneGridEvent::Notified(pane, notification) => {
                cx.emit(TabGroupEvent::Notified(pane, notification));
            }
            PaneGridEvent::CommandFinished(pane, command) => {
                cx.emit(TabGroupEvent::CommandFinished(pane, command));
            }
            PaneGridEvent::Emptied { keep } => self.close_tab_with(id, keep, window, cx),
            PaneGridEvent::PaneClosed(pane, place) => {
                cx.emit(TabGroupEvent::PaneClosed {
                    tab: id,
                    pane,
                    place,
                });
            }
            PaneGridEvent::MenuRequested(pane, position) => {
                cx.emit(TabGroupEvent::MenuRequested(pane, position));
            }
            PaneGridEvent::OpenUrl(pane, url) => cx.emit(TabGroupEvent::OpenUrl(pane, url)),
            PaneGridEvent::OpenPath(pane, path) => cx.emit(TabGroupEvent::OpenPath(pane, path)),
            PaneGridEvent::StartupFailed(pane, failure) => {
                cx.emit(TabGroupEvent::StartupFailed(pane, failure));
            }
        }
    }

    /// The bar of tabs, in the window's top row: each tab is round at both
    /// ends, and the selected one takes the pane background and a line
    /// around it. The parts of the bar without a tab or a button are left
    /// to the window's top row, which moves the window: the tabs and the
    /// buttons keep their presses from it.
    fn tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme.tabs;
        let selected = self.tabs.selected();
        let listed = self.pane_hover.shown();
        // A scroll of the tabs by the user leaves the selected tab where
        // the user scrolled it.
        let stop_following = cx.listener(|this, _: &gpui::ScrollEvent, _, _| {
            this.follow_selected = false;
        });
        let tabs = self.tabs.iter().enumerate().map(|(position, (id, tab))| {
            let label = self.label(id, cx);
            let grid = tab.grid.read(cx);
            let panes = grid.panes();
            // How far the work of the tab is, as the programs in its panes
            // told with OSC 7501 or OSC 9;4: an error first, then the
            // least of the values, as the tab's work is over when the last
            // of them is.
            let progress = benterm_core::tab_progress(panes.iter().map(|pane| {
                grid.terminal(*pane)
                    .and_then(|terminal| terminal.read(cx).tab_progress())
            }));
            let panes = panes.len();
            let attention = tab.grid.read(cx).has_attention();
            // The icon of the pane the tab's keys go to.
            let icon = {
                let grid = tab.grid.read(cx);
                grid.program_icon(grid.focused(), cx)
            };
            let active = id == selected;
            let field = self
                .renaming
                .as_ref()
                .filter(|renaming| renaming.id == id)
                .map(|renaming| renaming.editor.clone());
            let dragged = DraggedTab {
                id,
                label: label.clone(),
                theme: theme.clone(),
            };
            div()
                .id(("tab", id.get()))
                .debug_selector(|| format!("tab-{position}"))
                .relative()
                .overflow_hidden()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .h(px(TAB_HEIGHT))
                .px(px(TAB_PADDING))
                .rounded_full()
                .border_1()
                .border_color(gpui::transparent_black())
                .text_color(hsla(theme.text))
                .cursor_pointer()
                .block_mouse_except_scroll()
                // A tab that is not selected answers the mouse.
                .when(!active, |tab| {
                    tab.opacity(0.72).hover(|tab| {
                        tab.opacity(1.0)
                            .bg(hsla(theme.button_hover_background))
                            .text_color(hsla(theme.active_text))
                    })
                })
                .when(active, |tab| {
                    tab.bg(hsla(theme.active_background))
                        .border_color(hsla(theme.active_indicator))
                        .text_color(hsla(theme.active_text))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                })
                .when(attention, |tab| {
                    tab.child(
                        div()
                            .debug_selector(|| format!("tab-attention-{position}"))
                            .flex_none()
                            .size(px(ATTENTION_MARK))
                            .rounded_full()
                            .bg(hsla(theme.attention)),
                    )
                })
                .children(icon.map(|icon| {
                    let square = theme.program_colors.of(icon);
                    div()
                        .debug_selector(move || format!("tab-{position}-icon-{}", icon.name()))
                        .flex_none()
                        .when(!active, |icon| icon.opacity(UNSELECTED_ICON))
                        .child(crate::icons::program(
                            icon,
                            hsla(square),
                            hsla(ProgramColors::mark_on(square)),
                            theme.font_size,
                        ))
                }))
                .map(|tab| match field {
                    // A press in the field stays there, and does not
                    // select the tab, which would end the typing.
                    Some(field) => tab.child(
                        div()
                            .id("tab-name-editor")
                            .debug_selector(|| "tab-name-editor".into())
                            .flex()
                            .w(px(NAME_FIELD_WIDTH))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(field),
                    ),
                    None => tab.child(
                        div()
                            .debug_selector(move || format!("tab-{position}-label"))
                            .child(label),
                    ),
                })
                .when_some(progress, |tab, progress| {
                    let error = progress.kind == ProgressKind::Error;
                    let shown = match progress.percent {
                        Some(percent) => div()
                            .debug_selector(move || format!("tab-progress-{position}-{percent}"))
                            .child(format!("{percent}%")),
                        // At work without a percent.
                        None => div()
                            .debug_selector(move || {
                                format!("tab-progress-{position}-indeterminate")
                            })
                            .child("…"),
                    };
                    tab.child(
                        div()
                            .debug_selector(|| format!("tab-progress-{position}"))
                            .text_size(px(crate::theme::small_text(theme.font_size)))
                            .text_color(hsla(if error {
                                theme.error
                            } else {
                                theme.secondary_text
                            }))
                            .child(div().child(shown).when(error, |shown| {
                                shown.debug_selector(move || {
                                    format!("tab-progress-error-{position}")
                                })
                            })),
                    )
                })
                .when(panes > 1, |tab| {
                    tab.child(
                        div()
                            .text_size(px(crate::theme::small_text(theme.font_size)))
                            .text_color(hsla(theme.secondary_text))
                            .child(format!("{panes} panes")),
                    )
                })
                // The list of the tab's panes, under it while the mouse
                // rests on it.
                .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                    this.hover_tab(id, *hovered, window, cx)
                }))
                .child(self.tab_drawn_at(id))
                .when(listed == Some(id), |tab| {
                    tab.child(self.pane_list_element(id, cx))
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.pane_hover.dismiss();
                        this.select(id, window, cx)
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.pane_hover.dismiss();
                        cx.notify();
                        cx.emit(TabGroupEvent::TabMenuRequested(id, event.position));
                    }),
                )
                .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                .drag_over::<DraggedTab>({
                    let color = hsla(theme.active_background);
                    move |style, _, _, _| style.bg(color)
                })
                .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                    this.move_tab(dragged.id, position, cx)
                }))
        });
        // The tabs scroll sideways when there are more than fit, and shrink
        // to leave room for the button after them.
        let list = div()
            .id("tab-list")
            .debug_selector(|| "tab-list".into())
            .flex()
            .flex_initial()
            .items_center()
            .gap(px(TAB_GAP))
            .pl(px(TAB_GAP))
            .min_w_0()
            .h_full()
            .overflow_x_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(stop_following)
            .children(tabs);
        // How many tabs are out of view at each end of the list, measured
        // once the list is laid out. A new count draws the bar again.
        let measure = {
            let scroll = self.scroll.clone();
            let hidden = self.hidden.clone();
            let shown = self.shown_hidden;
            let follow = self.follow_selected;
            let selected = self
                .tabs
                .iter()
                .position(|(id, _)| id == selected)
                .unwrap_or(0);
            gpui::canvas(
                move |_, _, _| {},
                move |_, _, window, _| {
                    let measured = HiddenTabs::of(&scroll, selected);
                    hidden.set(measured);
                    if measured != shown || (follow && !measured.selected_in_view) {
                        window.refresh();
                    }
                },
            )
            .absolute()
            .size_0()
        };
        let count = |name: &'static str, text: String| {
            div()
                .debug_selector(move || name.into())
                .flex()
                .flex_none()
                .items_center()
                .h_full()
                .px(px(4.))
                .text_size(px(crate::theme::small_text(theme.font_size)))
                .text_color(hsla(theme.secondary_text))
                .child(text)
        };
        let before = (self.shown_hidden.before > 0).then(|| {
            count(
                "tab-hidden-before",
                format!("‹ {}", self.shown_hidden.before),
            )
        });
        let after = (self.shown_hidden.after > 0)
            .then(|| count("tab-hidden-after", format!("{} ›", self.shown_hidden.after)));
        // A + right of the last tab, drawn as the one by the workspaces'
        // heading in the sidebar.
        let new = div()
            .id("tab-new")
            .debug_selector(|| "tab-new".into())
            .flex()
            .items_center()
            .justify_center()
            .size(px(NEW_TAB_BUTTON))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .text_size(px(theme.font_size + 2.))
            .text_color(hsla(theme.text))
            .cursor_pointer()
            .block_mouse_except_scroll()
            .hover(|button| {
                button
                    .bg(hsla(theme.button_hover_background))
                    .text_color(hsla(theme.active_text))
            })
            .child("+")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.new_tab(window, cx)),
            );
        let new = div()
            .id("tab-new-cell")
            .flex()
            .flex_none()
            .items_center()
            .h_full()
            .px(px(6.))
            .child(new);
        let rest = div()
            .debug_selector(|| "tab-bar-end".into())
            .flex_1()
            .h_full();
        // The space under the traffic lights.
        let start =
            (self.leading_inset > 0.).then(|| div().flex_none().w(px(self.leading_inset)).h_full());
        // The end of the bar is left to the switch of the views, which
        // is drawn under it: nothing of the bar is painted there.
        let painted = div()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            // In a narrow window the tabs are cut at the switch.
            .overflow_hidden()
            .bg(hsla(theme.bar_background).opacity(theme.bar_background_alpha))
            .border_b_1()
            .border_color(hsla(theme.separator))
            .children(start)
            .children(before)
            .child(list)
            .children(after)
            .child(new)
            .child(measure)
            .child(rest);
        // A tab dropped anywhere in the bar but on a tab goes to the place
        // of the nearest one. A tab takes one dropped on it itself.
        let painted = painted.id("tab-bar-tabs").on_drop(cx.listener(
            |this, dragged: &DraggedTab, window, cx| {
                let x = f32::from(window.mouse_position().x);
                if let Some(place) = nearest_tab(&this.tab_spans(), x) {
                    this.move_tab(dragged.id, place, cx)
                }
            },
        ));
        div()
            .id("tab-bar")
            .debug_selector(|| "tab-bar".into())
            .flex()
            .flex_none()
            .h(px(BAR_HEIGHT))
            .font_family(theme.font_family.clone())
            .text_size(px(theme.font_size))
            .child(painted)
            .child(div().flex_none().w(px(crate::main_view::VIEW_SWITCH_WIDTH)))
    }
}

impl EventEmitter<TabGroupEvent> for TabGroup {}

impl Render for TabGroup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_hidden();
        let tabs = &self.tabs;
        self.pane_hover
            .settle(window.mouse_position(), |id| tabs.get(id).is_some());
        div()
            .size_full()
            .flex()
            .flex_col()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &NewTab, window, cx| this.new_tab(window, cx)))
            .on_action(cx.listener(|this, _: &MoveToTabOfItsOwn, window, cx| {
                this.move_focused_pane(None, window, cx);
            }))
            .on_action(cx.listener(|this, action: &MoveToTab, window, cx| {
                this.move_focused_pane(Some(action.0), window, cx);
            }))
            .on_action(cx.listener(|this, _: &Close, window, cx| this.close(window, cx)))
            .on_action(cx.listener(|this, _: &CloseOtherTabs, window, cx| {
                this.close_other_tabs(this.selected(), window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectNextTab, window, cx| {
                this.select_with(TabList::select_next, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPreviousTab, window, cx| {
                this.select_with(TabList::select_previous, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectLastTab, window, cx| {
                this.select_with(TabList::select_last, window, cx)
            }))
            .on_action(cx.listener(|this, _: &RenameTab, window, cx| {
                this.start_renaming(this.selected(), window, cx)
            }))
            .on_action(cx.listener(|this, action: &GotoTab, window, cx| {
                let number = action.0;
                this.select_with(
                    |tabs| {
                        let _ = tabs.goto(number);
                    },
                    window,
                    cx,
                )
            }))
            .child(self.tab_bar(cx))
            .when(self.shelf_space > 0., |group| {
                group.child(div().flex_none().h(px(self.shelf_space)))
            })
            .child(div().flex_1().min_h_0().child(self.selected_grid().clone()))
    }
}

/// A tab being dragged, and how it looks under the mouse.
#[derive(Clone)]
struct DraggedTab {
    id: TabId,
    label: String,
    theme: TabTheme,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        div()
            .flex()
            .items_center()
            .h(px(TAB_HEIGHT))
            .px(px(TAB_PADDING))
            .rounded_full()
            .bg(hsla(theme.active_background))
            .border_1()
            .border_color(hsla(theme.separator))
            .text_color(hsla(theme.active_text))
            .font_family(theme.font_family.clone())
            .text_size(px(theme.font_size))
            .opacity(0.9)
            .child(self.label.clone())
    }
}

#[cfg(test)]
mod tests {
    use benterm_terminal::PtyConfig;
    use gpui::{EntityInputHandler, TestAppContext, VisualTestContext};

    use crate::{bind_keys, open_terminal_window, settings::ConfigFeed};

    #[gpui::test]
    fn escape_during_tab_name_composition_keeps_the_name_and_returns_focus(
        cx: &mut TestAppContext,
    ) {
        cx.executor().allow_parking();
        cx.update(bind_keys);
        let window = cx
            .update(|cx| {
                open_terminal_window(
                    PtyConfig::command("/bin/cat", [] as [&str; 0]),
                    ConfigFeed::defaults(),
                    cx,
                )
            })
            .unwrap();
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.update(|window, _| window.activate_window());
        cx.simulate_keystrokes("cmd-alt-r");
        let (tabs, id, editor) = window
            .read_with(&cx, |root, cx| {
                let tabs = root.tabs();
                let renaming = tabs.read(cx).renaming.as_ref().unwrap();
                (tabs.clone(), renaming.id, renaming.editor.clone())
            })
            .unwrap();
        editor.update_in(&mut cx, |editor, window, cx| {
            editor.replace_and_mark_text_in_range(None, "にほん", None, window, cx);
            assert!(editor.marked_text_range(window, cx).is_some());
        });

        cx.simulate_keystrokes("escape");
        tabs.update_in(&mut cx, |tabs, window, cx| {
            assert!(tabs.renaming.is_none());
            assert_eq!(tabs.name(id), None);
            assert!(tabs.selected_grid().read(cx).has_focus(window, cx));
        });
    }
}
