//! Opening again the pane or the tab the user closed last.
//!
//! A closed pane or tab is kept as the session file would have it, with
//! what each of its terminals showed, and is opened again as a saved
//! session is: the same splits, each shell in its directory, the
//! conversation of each agent taken up again, each browser at its
//! address. The programs that ran in it have ended. The window keeps
//! [`benterm_layout::KEEP_CLOSED`] of them, each for
//! [`benterm_layout::KEEP_CLOSED_FOR`].
//!
//! Only what the user closes is kept: not a pane whose program ended,
//! not an agent closed through the socket API, and not a workspace.
//! What was closed in a workspace goes when the workspace closes.
//!
//! The conversation of an agent started over the socket API from a
//! command of its own, without a role, is not taken up again: its
//! arguments, which may have limited what it was allowed to do, are not
//! known. Its pane comes back as a shell in its directory.

use benterm_core::history_bytes_within;
use benterm_layout::{ClosedList, PaneId, PanePlace, TabId, WorkspaceId};
use benterm_session::{MAX_SCROLLBACK_BYTES, Node, Tab};
use gpui::{App, Context, KeyBinding, Window, actions};

use crate::BentermWindow;
use crate::pane_grid::{Content, RestoredPanes, StartedPane};
use crate::session::{leaf_of, shape_of, start_leaf, tab_of};
use crate::terminal_view::TerminalView;

actions!(
    tab,
    [
        /// Opens the pane or the tab closed last again, where it was.
        ReopenClosed,
    ]
);

/// Binds Cmd-Shift-T, which reopens a closed tab in Safari and Chrome
/// too, and which no other command of the window or of a page has.
pub fn bind_keys(cx: &mut App) {
    let context = Some(crate::sidebar::KEY_CONTEXT);
    cx.bind_keys([KeyBinding::new("cmd-shift-t", ReopenClosed, context)]);
}

/// The panes and tabs the user closed, to open again.
pub(crate) type Closed = ClosedList<ClosedItem>;

/// A pane or a tab the user closed.
pub(crate) enum ClosedItem {
    Pane {
        workspace: WorkspaceId,
        tab: TabId,
        /// The id the pane had.
        pane: PaneId,
        place: PanePlace,
        node: Node,
        /// What the pane showed, if it was a terminal.
        history: Option<Vec<u8>>,
    },
    Tab {
        workspace: WorkspaceId,
        /// The id the tab had.
        id: TabId,
        position: usize,
        tab: Tab,
        /// The ids the panes had, in tree order.
        panes: Vec<PaneId>,
        /// What each pane showed, in the same order.
        histories: Vec<Option<Vec<u8>>>,
    },
}

impl ClosedItem {
    fn workspace(&self) -> WorkspaceId {
        match self {
            Self::Pane { workspace, .. } | Self::Tab { workspace, .. } => *workspace,
        }
    }
}

impl BentermWindow {
    /// How many closed panes and tabs the window keeps to open again.
    pub fn kept_closed_count(&self) -> usize {
        self.closed.len()
    }

    /// Drops what was closed in `workspace`, which closes.
    pub(crate) fn forget_closed_in(&mut self, workspace: WorkspaceId, cx: &mut Context<Self>) {
        self.closed.retain(|item| item.workspace() != workspace);
        self.watch_closed_expiry(cx);
    }

    /// Drops each closed pane and tab once its time is up, also while
    /// nothing else is closed or opened again: what it showed may hold
    /// a password or a token.
    fn watch_closed_expiry(&mut self, cx: &mut Context<Self>) {
        self.closed_expiry = self.closed.expires_at().map(|at| {
            let wait = at.saturating_duration_since(cx.background_executor().now());
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |this, cx| {
                    let now = cx.background_executor().now();
                    this.closed.forget_expired(now);
                    this.watch_closed_expiry(cx);
                });
            })
        });
    }

    /// The conversation of `view`'s agent, if a pane opened again can
    /// take it up.
    fn conversation_to_take_up(view: &TerminalView) -> Option<benterm_session::Conversation> {
        view.conversation().filter(|_| !view.own_command)
    }

    /// What a terminal shows, as a saved session keeps it: none when no
    /// rows are kept.
    fn kept_history(&self, view: &TerminalView) -> Option<Vec<u8>> {
        let lines = self.settings.scrollback_lines();
        if lines == 0 {
            return None;
        }
        let rows = view.history(lines)?;
        Some(history_bytes_within(&rows, MAX_SCROLLBACK_BYTES))
    }

    /// Keeps a pane the user closed in tab `tab` of `workspace`. What
    /// it showed is let go here, which ends its program.
    pub(crate) fn keep_closed_pane(
        &mut self,
        workspace: WorkspaceId,
        tab: TabId,
        pane: PaneId,
        place: PanePlace,
        cx: &mut Context<Self>,
    ) {
        let Some(tabs) = self.workspace_tabs(workspace) else {
            return;
        };
        let Some(grid) = tabs.read(cx).grid(tab).cloned() else {
            return;
        };
        let Some(content) = grid.update(cx, |grid, _| grid.take_closed(pane)) else {
            return;
        };
        let (node, history) = match &content {
            Content::Terminal(view) => {
                let view = view.read(cx);
                let directory = view
                    .working_directory()
                    .or_else(|| self.known_directory(pane));
                let mut terminal = benterm_session::Terminal::in_directory(directory.as_deref());
                terminal.conversation = Self::conversation_to_take_up(view);
                terminal.restricted = view.restricted.clone();
                (Node::Terminal(terminal), self.kept_history(view))
            }
            Content::Browser(view) => {
                let url = view.read(cx).url().unwrap_or_default();
                (Node::Browser(benterm_session::Browser::at(&url)), None)
            }
        };
        let now = cx.background_executor().now();
        self.closed.push(
            now,
            ClosedItem::Pane {
                workspace,
                tab,
                pane,
                place,
                node,
                history,
            },
        );
        self.watch_closed_expiry(cx);
    }

    /// Keeps a tab the user closed in `workspace`, which was at
    /// `position` with `name`. Its panes are let go here, which ends
    /// their programs.
    pub(crate) fn keep_closed_tab(
        &mut self,
        workspace: WorkspaceId,
        id: TabId,
        position: usize,
        name: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(tabs) = self.workspace_tabs(workspace) else {
            return;
        };
        let Some(grid) = tabs.update(cx, |tabs, _| tabs.take_closed_tab(id)) else {
            return;
        };
        let grid = grid.read(cx);
        let panes = grid.panes();
        let tab = tab_of(grid, name, &mut |pane| {
            let (mut node, _) = leaf_of(grid, pane, self.known_directory(pane).as_ref(), cx);
            if let (Node::Terminal(terminal), Some(view)) = (&mut node, grid.terminal(pane)) {
                terminal.conversation = Self::conversation_to_take_up(view.read(cx));
            }
            node
        });
        let histories = panes
            .iter()
            .map(|pane| self.kept_history(grid.terminal(*pane)?.read(cx)))
            .collect();
        let now = cx.background_executor().now();
        self.closed.push(
            now,
            ClosedItem::Tab {
                workspace,
                id,
                position,
                tab,
                panes,
                histories,
            },
        );
        self.watch_closed_expiry(cx);
    }

    /// Opens the pane or the tab closed last again, in its workspace,
    /// which is shown. What was closed in a workspace or a tab that has
    /// closed since is passed over.
    pub(crate) fn reopen_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        loop {
            let now = cx.background_executor().now();
            let Some(item) = self.closed.pop(now) else {
                return;
            };
            if self.reopen(item, window, cx) {
                return;
            }
        }
    }

    /// Opens `item` again. Returns whether there was a place for it.
    fn reopen(&mut self, item: ClosedItem, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let shells = self.shells.clone();
        let roles = self.settings.roles().to_vec();
        match item {
            ClosedItem::Pane {
                workspace,
                tab,
                pane,
                place,
                node,
                history,
            } => {
                let Some(tabs) = self.workspace_tabs(workspace) else {
                    return false;
                };
                let Some(grid) = tabs.read(cx).grid(tab).cloned() else {
                    return false;
                };
                self.select_workspace(workspace, window, cx);
                tabs.update(cx, |tabs, cx| tabs.select(tab, window, cx));
                self.show_terminals(cx);
                let reopened = grid.update(cx, |grid, cx| {
                    let start = |id, spawn: &_, theme: &_| {
                        let mut started =
                            start_leaf(id, &node, spawn, theme, shells.as_ref(), &roles)?;
                        if let (StartedPane::Terminal(started), Some(history)) =
                            (&mut started, history)
                        {
                            started.show_before(history);
                        }
                        Ok(started)
                    };
                    grid.reopen_pane(&place, start, window, cx)
                });
                match reopened {
                    Ok(new) => self.renamed(None, &[(pane, new)]),
                    Err(error) => eprintln!("benterm: could not open a closed pane: {error:?}"),
                }
                true
            }
            ClosedItem::Tab {
                workspace,
                id,
                position,
                tab,
                panes,
                histories,
            } => {
                let Some(tabs) = self.workspace_tabs(workspace) else {
                    return false;
                };
                let spawn = tabs.read(cx).spawn().clone();
                let theme = self.settings.theme().terminal.clone();
                let started = RestoredPanes::start_with(shape_of(&tab.root), tab.focused_pane, {
                    |id, node| start_leaf(id, node, &spawn, &theme, shells.as_ref(), &roles)
                });
                let mut started = match started {
                    Ok(started) => started,
                    Err(error) => {
                        eprintln!("benterm: could not open a closed tab: {error}");
                        return true;
                    }
                };
                let mut renamed = Vec::new();
                for (index, (old, history)) in panes.into_iter().zip(histories).enumerate() {
                    if let Some(history) = history {
                        started.show_before(index, history);
                    }
                    renamed.extend(started.id(index).map(|new| (old, new)));
                }
                self.select_workspace(workspace, window, cx);
                self.show_terminals(cx);
                let new = tabs.update(cx, |tabs, cx| {
                    tabs.reopen_tab(started, position, tab.name.as_deref(), window, cx)
                });
                self.renamed(Some((id, new)), &renamed);
                true
            }
        }
    }

    /// Follows a tab and panes that were opened again under new ids in
    /// what is still kept.
    fn renamed(&mut self, tab: Option<(TabId, TabId)>, panes: &[(PaneId, PaneId)]) {
        for item in self.closed.iter_mut() {
            if let ClosedItem::Pane { tab: of, place, .. } = item {
                if let Some((old, new)) = tab
                    && *of == old
                {
                    *of = new;
                }
                place.rename(panes);
            }
        }
    }
}
