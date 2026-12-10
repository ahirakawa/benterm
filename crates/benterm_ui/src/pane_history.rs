//! Back and Forward through the panes the user was in, across the tabs
//! and workspaces of the window. The history lives as long as the window
//! and is not saved with the session.
//!
//! A terminal seen in the peek is not a visit: the peek is a look that
//! leaves the focused pane where it is, and its terminal may be in no
//! pane at all.

use std::cell::OnceCell;
use std::collections::HashSet;

use benterm_layout::{PaneId, TabId, WorkspaceId};
use gpui::{App, Context, InteractiveElement, KeyBinding, Window, actions};

use crate::{BentermWindow, MainView, sidebar};

actions!(
    pane_history,
    [
        /// Goes back to the pane the user was in before, in whichever
        /// tab or workspace it is.
        Back,
        /// Goes forward again to the pane Back left.
        Forward,
    ]
);

/// Binds the keys, which work anywhere in the window. Command and option
/// with the arrows move between the panes of a tab, and the brackets with
/// command alone are the browser pane's Back and Forward, with shift the
/// tabs' and with control the workspaces'.
pub fn bind_keys(cx: &mut App) {
    let context = Some(sidebar::KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("cmd-alt-[", Back, context),
        KeyBinding::new("cmd-alt-]", Forward, context),
    ]);
}

impl BentermWindow {
    /// Counts the focused pane of the tab on view as visited, unless the
    /// pane area shows another view or the peek is open.
    pub(crate) fn visit_focused_pane(&mut self, cx: &App) {
        if self.peeked().is_none() && self.main_view() == MainView::Terminals {
            let pane = self.grid(cx).read(cx).focused();
            // Made only when the visit is a new one, the first time a
            // pane of the history is looked up.
            let mut history = std::mem::take(&mut self.pane_history);
            let open = OnceCell::new();
            let is_open = |pane| open.get_or_init(|| self.open_panes(cx)).contains(&pane);
            history.visit(pane, is_open);
            self.pane_history = history;
        }
    }

    fn go_through_history(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        // From the palette, the keys close it as Escape does, and then go.
        self.close_command_palette(None, window, cx);
        // The focus may have moved since the window last looked.
        self.visit_focused_pane(cx);
        let mut history = std::mem::take(&mut self.pane_history);
        let open = self.open_panes(cx);
        let is_open = |pane| open.contains(&pane);
        let target = if back {
            history.back(is_open)
        } else {
            history.forward(is_open)
        };
        self.pane_history = history;
        if let Some(pane) = target
            && let Some((workspace, tab)) = self.pane_place(pane, cx)
        {
            self.show_pane_at(pane, workspace, tab, window, cx);
        }
    }

    /// Every pane of the window, a terminal or a browser.
    fn open_panes(&self, cx: &App) -> HashSet<PaneId> {
        let mut panes = HashSet::new();
        for workspace in self.workspaces.iter() {
            let tabs = workspace.content().tabs.read(cx);
            for tab in tabs.tabs() {
                if let Some(grid) = tabs.grid(tab) {
                    panes.extend(grid.read(cx).panes());
                }
            }
        }
        panes
    }

    /// The workspace and the tab of a pane, a terminal or a browser.
    fn pane_place(&self, pane: PaneId, cx: &App) -> Option<(WorkspaceId, TabId)> {
        self.workspaces.iter().find_map(|workspace| {
            let tabs = workspace.content().tabs.read(cx);
            tabs.tabs()
                .into_iter()
                .find(|tab| {
                    tabs.grid(*tab)
                        .is_some_and(|grid| grid.read(cx).panes().contains(&pane))
                })
                .map(|tab| (workspace.id(), tab))
        })
    }

    /// The actions of the history, for the root of the window.
    pub(crate) fn pane_history_actions<E: InteractiveElement>(
        &self,
        element: E,
        cx: &mut Context<Self>,
    ) -> E {
        element
            .on_action(
                cx.listener(|this, _: &Back, window, cx| this.go_through_history(true, window, cx)),
            )
            .on_action(cx.listener(|this, _: &Forward, window, cx| {
                this.go_through_history(false, window, cx)
            }))
    }
}
