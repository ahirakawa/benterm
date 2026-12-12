//! The list of the panes of a tab, which shows under the tab when the
//! mouse rests on it: for each pane the program in front, its directory
//! and the state of the agent in it, and a row that goes to the pane.
//!
//! The list is drawn over the panes, never over the tab bar, so that the
//! tabs drag and the empty parts of the bar move the window as before. It
//! takes no keyboard: the keys go where they went. It shows when the
//! mouse has rested on the tab for [`SHOW_DELAY`], as a tooltip does, and
//! at once on another tab while one is shown. A press on a tab hides it,
//! and no list shows while a tab is dragged.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use benterm_agent::AgentState;
use benterm_layout::{PaneId, TabId};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Bounds, Context, InteractiveElement, IntoElement, ParentElement, Pixels, Point,
    StatefulInteractiveElement, Styled, Task, Window, anchored, canvas, deferred, div, px,
};

use crate::AgentStatus;
use crate::session_rows::SessionState;
use crate::tab_group::TabGroup;
use crate::terminal_view::hsla;
use crate::theme::{RADIUS_CONTROL, Theme, small_text};

/// How long the mouse rests on a tab before its list shows: GPUI's wait
/// before a tooltip.
pub(crate) const SHOW_DELAY: Duration = Duration::from_millis(500);

/// The narrowest the list is drawn.
const MIN_WIDTH: f32 = 220.;
/// The widest the list is drawn; a longer directory is cut.
const MAX_WIDTH: f32 = 420.;

/// One pane of a tab, as its list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabPaneRow {
    pub pane: PaneId,
    /// The program in front, or what the tab says of a terminal whose
    /// program has not been read yet.
    pub program: String,
    /// The directory of the program in front, with the home directory as
    /// `~`, or the title of a browser's page.
    pub directory: Option<String>,
    /// What the agent in the pane is doing, as the session list says it;
    /// `None` for a program that is no agent and tells no state.
    pub state: Option<SessionState>,
    /// Whether it is the pane the tab's keys go to.
    pub focused: bool,
}

/// The state a row tells for an agent: that of the session list, but for
/// a turn over, which is idle here whether it has been looked at or not.
pub(crate) fn pane_state(status: AgentStatus) -> Option<SessionState> {
    match status.state {
        AgentState::Working => Some(SessionState::Working),
        AgentState::Waiting(reason) => Some(SessionState::Waiting(reason)),
        AgentState::Error => Some(SessionState::Error),
        AgentState::Done if status.agent.is_some() => Some(SessionState::Idle),
        AgentState::Done | AgentState::Unknown => None,
    }
}

/// Where the tabs and the list were drawn in the last frame, in the
/// window.
#[derive(Default)]
struct Drawn {
    tabs: HashMap<TabId, Bounds<Pixels>>,
    list: Option<Bounds<Pixels>>,
}

/// Where the mouse is over the tabs and the list, and which list shows.
#[derive(Default)]
pub(crate) struct PaneListHover {
    /// The tab the mouse is on.
    on_tab: Option<TabId>,
    /// Whether the mouse is on the list.
    on_list: bool,
    shown: Option<TabId>,
    /// The wait before the list of the tab the mouse is on shows.
    wait: Option<Task<()>>,
    /// Filled while the tab bar is drawn, and read when it is drawn
    /// next.
    drawn: Rc<RefCell<Drawn>>,
}

impl PaneListHover {
    pub(crate) fn shown(&self) -> Option<TabId> {
        self.shown
    }

    /// Hides the list, and lets the tab the mouse is on show it only when
    /// the mouse comes onto it again.
    pub(crate) fn dismiss(&mut self) {
        self.shown = None;
        self.on_list = false;
        self.wait = None;
    }

    /// Hides the list when the mouse is on neither its tab nor it, or its
    /// tab has closed. A move from the tab into the list tells that it
    /// left the one and came onto the other in the same event, in either
    /// order; what to show is settled once both are told.
    ///
    /// The tab or the list the mouse was last told to be on counts only
    /// while `mouse` is still where it was drawn. GPUI tells nothing to
    /// elements it does not draw: when a key shows another workspace or
    /// another view in place of the tabs, the tab the mouse rested on
    /// never hears that it left, nor does the list.
    pub(crate) fn settle(&mut self, mouse: Point<Pixels>, is_open: impl Fn(TabId) -> bool) {
        {
            let mut drawn = self.drawn.borrow_mut();
            if let Some(tab) = self.on_tab
                && !drawn
                    .tabs
                    .get(&tab)
                    .is_some_and(|bounds| bounds.contains(&mouse))
            {
                self.on_tab = None;
                self.wait = None;
            }
            if self.on_list && !drawn.list.is_some_and(|bounds| bounds.contains(&mouse)) {
                self.on_list = false;
            }
            // What this frame draws fills it again.
            *drawn = Drawn::default();
        }
        if let Some(shown) = self.shown
            && (!is_open(shown) || (self.on_tab != Some(shown) && !self.on_list))
        {
            self.dismiss();
        }
    }
}

/// An element that fills its parent, a tab or the list, with the border,
/// and tells `record` where it was drawn.
fn drawn_at(record: impl Fn(Bounds<Pixels>) + 'static) -> impl IntoElement {
    canvas(move |bounds, _, _| record(bounds), |_, _, _, _| {})
        .absolute()
        .top(px(-1.))
        .bottom(px(-1.))
        .left(px(-1.))
        .right(px(-1.))
}

impl TabGroup {
    /// The tab whose list of panes is shown, if one is.
    pub fn pane_list(&self) -> Option<TabId> {
        self.pane_hover.shown()
    }

    /// The rows of the list of a tab's panes, in the order of the panes.
    pub fn pane_rows(&self, id: TabId, cx: &gpui::App) -> Vec<TabPaneRow> {
        let Some(grid) = self.grid(id) else {
            return Vec::new();
        };
        let grid = grid.read(cx);
        let focused = grid.focused();
        grid.panes()
            .into_iter()
            .map(|pane| {
                let header = grid.header(pane, cx);
                let state = grid
                    .terminal(pane)
                    .and_then(|view| pane_state(view.read(cx).agent_status()));
                TabPaneRow {
                    pane,
                    program: header
                        .as_ref()
                        .map_or_else(|| crate::tab_group::UNTITLED.into(), |h| h.name.clone()),
                    directory: header.and_then(|header| header.detail),
                    state,
                    focused: pane == focused,
                }
            })
            .collect()
    }

    /// Tells that the mouse came onto the tab `id`, or left it. A list
    /// that is shown moves to the tab at once; else the tab's shows after
    /// the wait, if the mouse is still on it then. Nothing shows while a
    /// tab is dragged.
    pub(crate) fn hover_tab(
        &mut self,
        id: TabId,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hover = &mut self.pane_hover;
        if !hovered {
            if hover.on_tab == Some(id) {
                hover.on_tab = None;
                hover.wait = None;
            }
            cx.notify();
            return;
        }
        if cx.has_active_drag() {
            return;
        }
        hover.on_tab = Some(id);
        if hover.shown.is_some() {
            hover.shown = Some(id);
            hover.wait = None;
            cx.notify();
            return;
        }
        hover.wait = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SHOW_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                let hover = &mut this.pane_hover;
                hover.wait = None;
                if hover.on_tab == Some(id) && !cx.has_active_drag() {
                    hover.shown = Some(id);
                    cx.notify();
                }
            });
        }));
    }

    /// What tells where the tab `id` was drawn, to be laid in the tab.
    pub(crate) fn tab_drawn_at(&self, id: TabId) -> impl IntoElement {
        let drawn = self.pane_hover.drawn.clone();
        drawn_at(move |bounds| {
            drawn.borrow_mut().tabs.insert(id, bounds);
        })
    }

    /// Selects the tab `id` and gives its pane `pane` the keyboard.
    fn go_to_pane(&mut self, id: TabId, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        self.pane_hover.dismiss();
        if let Some(grid) = self.grid(id).cloned() {
            grid.update(cx, |grid, cx| grid.focus(pane, window, cx));
        }
        self.select(id, window, cx);
        cx.notify();
    }

    /// The list of the panes of tab `id`, laid under the tab it is a child
    /// of and drawn over everything but the menus.
    pub(crate) fn pane_list_element(&self, id: TabId, cx: &mut Context<Self>) -> AnyElement {
        let theme: &Theme = &self.theme;
        let menu = &theme.menu;
        let states = &theme.sidebar;
        let rows = self.pane_rows(id, cx);
        let rows = rows.into_iter().enumerate().map(|(index, row)| {
            let pane = row.pane;
            let program = row.program.clone();
            div()
                .id(("tab-pane", pane.get()))
                .debug_selector(move || format!("tab-panes-{index}"))
                .flex()
                .flex_col()
                .px(px(8.))
                .py(px(4.))
                .rounded(px(RADIUS_CONTROL))
                .cursor_pointer()
                .hover(|row| row.bg(hsla(menu.selected_background)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .debug_selector(move || {
                                    format!("tab-panes-{index}-program:{program}")
                                })
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(hsla(menu.text))
                                .when(row.focused, |name| {
                                    name.font_weight(gpui::FontWeight::SEMIBOLD)
                                })
                                .child(row.program),
                        )
                        .children(row.state.map(|state| {
                            let label = state.label();
                            div()
                                .debug_selector(move || format!("tab-panes-{index}-state:{label}"))
                                .flex_none()
                                .text_size(px(small_text(menu.font_size)))
                                .text_color(hsla(crate::session_list::state_color(states, state)))
                                .child(label)
                        })),
                )
                .children(row.directory.map(|directory| {
                    div()
                        .debug_selector({
                            let directory = directory.clone();
                            move || format!("tab-panes-{index}-directory:{directory}")
                        })
                        .truncate()
                        .text_size(px(small_text(menu.font_size)))
                        .text_color(hsla(menu.key_text))
                        .child(directory)
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.go_to_pane(id, pane, window, cx);
                }))
        });
        let list = div()
            .id("tab-panes")
            .debug_selector(|| "tab-panes".into())
            .relative()
            .overflow_hidden()
            .flex()
            .flex_col()
            .min_w(px(MIN_WIDTH))
            .max_w(px(MAX_WIDTH))
            .p(px(4.))
            .rounded(px(RADIUS_CONTROL))
            .bg(hsla(menu.background))
            .border_1()
            .border_color(hsla(menu.border))
            .shadow_md()
            .font_family(menu.font_family.clone())
            .text_size(px(menu.font_size))
            .font_weight(gpui::FontWeight::NORMAL)
            // The panes under the list get neither its presses nor the
            // mouse over it.
            .occlude()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.pane_hover.on_list = *hovered;
                cx.notify();
            }))
            .child(crate::design::top_highlight_bar(menu.background))
            .child({
                let drawn = self.pane_hover.drawn.clone();
                drawn_at(move |bounds| drawn.borrow_mut().list = Some(bounds))
            })
            .children(rows);
        // Under the tab, from its left end, and kept inside the window.
        div()
            .absolute()
            .left_0()
            .top_full()
            .child(deferred(
                anchored().snap_to_window_with_margin(px(8.)).child(list),
            ))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use benterm_agent::{AgentState, WaitReason};

    use super::pane_state;
    use crate::AgentStatus;
    use crate::session_rows::SessionState;

    fn status(agent: Option<&'static str>, state: AgentState) -> AgentStatus {
        AgentStatus { agent, state }
    }

    #[test]
    fn an_agent_tells_its_state_and_a_turn_over_is_idle() {
        let claude = Some("claude");
        assert_eq!(
            pane_state(status(claude, AgentState::Working)),
            Some(SessionState::Working)
        );
        assert_eq!(
            pane_state(status(claude, AgentState::Waiting(WaitReason::Permission))),
            Some(SessionState::Waiting(WaitReason::Permission))
        );
        assert_eq!(
            pane_state(status(claude, AgentState::Error)),
            Some(SessionState::Error)
        );
        assert_eq!(
            pane_state(status(claude, AgentState::Done)),
            Some(SessionState::Idle)
        );
    }

    #[test]
    fn a_program_that_is_no_agent_tells_a_state_only_at_work() {
        assert_eq!(pane_state(status(None, AgentState::Unknown)), None);
        assert_eq!(pane_state(status(None, AgentState::Done)), None);
        assert_eq!(
            pane_state(status(None, AgentState::Working)),
            Some(SessionState::Working)
        );
    }
}
