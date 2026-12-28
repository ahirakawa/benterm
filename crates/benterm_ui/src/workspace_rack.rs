//! The rack at the left with `[ui] workspace_rack = true`: a record for
//! each workspace with its name under it, in place of the Workspaces part
//! of the sidebar. A record turns only while a session of its workspace
//! is at work; one whose workspace waits or failed stands still, with the
//! color of its state around it and the word under its name. A press on
//! a record goes to its workspace.
//!
//! Only the open workspace and those with a session at work, waiting or
//! stopped on an error have a record. The rest are in one bundle at the
//! bottom, which says how many they are. A press on it lists them beside
//! the rack; a row goes to its workspace, and Escape closes the list and
//! gives the keyboard back to where it was.
//!
//! The rack starts closed, with only its buttons, and opens with
//! Cmd-Shift-\ or its button; the window keeps which it was in its
//! session. The rack is narrow, so the Bots and Sessions parts of the
//! sidebar are beside it while it is opened. With `crew_shelf` on too,
//! the shelf under the title bar has them, and the sidebar never does.
//! With both on, a workspace that a pane's program made with
//! `task.create` is that pane's child while the pane is open: it has no
//! record and is not in the bundle, and the record of the workspace at
//! the top of its parents stands for it.
//!
//! What turns, how big the records are and when the rack scrolls is
//! decided in [`benterm_layout::workspace_rack`].

use std::cell::Cell;
use std::time::Instant;

use benterm_layout::workspace_rack::{
    self as rack, CONTROLS_HEIGHT, Disc, FRAME, GAP, Look, NAME_LINE, NAME_LINES, PADDING, Paint,
    RACK_WIDTH, SLOT_WIDTH, Shape, Size, Slot, WORD_LINE,
};
use benterm_layout::{PaneId, WorkspaceId};
use gpui::prelude::FluentBuilder;
use gpui::{
    App, Bounds, Context, FocusHandle, FontWeight, Hsla, InteractiveElement, IntoElement,
    KeyBinding, LineCap, LineJoin, MouseButton, ParentElement, PathBuilder, PathStyle, Pixels,
    Point, StatefulInteractiveElement, StrokeOptions, Styled, Subscription, Task, TextRun, Window,
    actions, anchored, canvas, deferred, div, fill, font, point, px, size, transparent_black,
};

use crate::BentermWindow;
use crate::sidebar::SidebarItem;
use crate::terminal_view::hsla;
use crate::work_state::WorkState;

actions!(
    workspace_rack,
    [
        /// Closes the list of the workspaces in the bundle.
        CloseRackList,
    ]
);

/// The key context of the list of the bundle.
const LIST_CONTEXT: &str = "RackList";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", CloseRackList, Some(LIST_CONTEXT))]);
}

/// What the bundle says when the pointer is on it.
const BUNDLE_TIP: &str = "ほかの Workspace の一覧を開きます";

/// The width of the list of the bundle.
const LIST_WIDTH: f32 = 220.;

/// The size of the text of a name and of a word.
const NAME_TEXT: f32 = 10.;
const WORD_TEXT: f32 = 9.5;

/// What the window keeps for its rack.
#[derive(Default)]
pub(crate) struct RackState {
    /// Whether the rack is opened, and with it the Bots and Sessions
    /// parts beside it.
    pub(crate) open: bool,
    /// When the records started turning, which their angle is counted
    /// from.
    started: Option<Instant>,
    /// The angle the turning records were last drawn at.
    angle: Cell<f32>,
    /// Draws the window again while a record turns.
    tick: Option<Task<()>>,
    /// The list of the bundle, while it is open.
    list: Option<RackList>,
}

/// The list of the workspaces in the bundle, while it is open.
struct RackList {
    focus: FocusHandle,
    /// What had the keyboard before the list took it.
    back: Option<FocusHandle>,
    /// Where it opens, in window coordinates.
    position: Point<Pixels>,
    _blur: Subscription,
}

/// What a record shows of the state of its workspace.
fn disc(state: Option<WorkState>) -> Disc {
    match state {
        Some(WorkState::Working) => Disc::Playing,
        Some(WorkState::Waiting) => Disc::Waiting,
        Some(WorkState::Error) => Disc::Error,
        _ => Disc::Still,
    }
}

/// The colors a record is painted with.
#[derive(Clone, Copy)]
struct Colors {
    record: Hsla,
    rim: Hsla,
    groove: Hsla,
    label: Hsla,
    hole: Hsla,
    mark: Hsla,
    state: Hsla,
    selected: Hsla,
    cursor: Hsla,
}

impl Colors {
    /// The colors of the theme for a record in the color `label`, whose
    /// state has the color `state`.
    fn of(theme: &crate::theme::Theme, label: Hsla, state: Hsla) -> Self {
        let card = theme.card;
        let sidebar = &theme.sidebar;
        Self {
            record: hsla(card.record),
            rim: hsla(card.record_rim),
            groove: hsla(card.groove).opacity(card.groove_alpha),
            label,
            hole: hsla(card.record),
            mark: gpui::white().opacity(0.7),
            state,
            selected: hsla(sidebar.item_active_indicator),
            cursor: hsla(sidebar.item_secondary_text),
        }
    }

    fn get(&self, paint: Paint) -> Hsla {
        match paint {
            Paint::Record => self.record,
            Paint::Rim => self.rim,
            Paint::Groove => self.groove,
            Paint::Label => self.label,
            Paint::Hole => self.hole,
            Paint::Mark => self.mark,
            Paint::State => self.state,
            Paint::Selected => self.selected,
            Paint::Cursor => self.cursor,
        }
    }
}

/// The width of the field of the name of a workspace over the window.
const RENAME_WIDTH: f32 = 280.;

impl BentermWindow {
    /// Whether the rack takes the place of the Workspaces part.
    pub fn rack_shown(&self) -> bool {
        self.settings.workspace_rack()
    }

    /// Whether the Bots and Sessions parts are hidden from the sidebar,
    /// as the shelf under the title bar has them.
    pub(crate) fn rack_hides_lists(&self) -> bool {
        self.rack_shown() && self.settings.crew_shelf()
    }

    /// Whether the Bots and Sessions parts are beside the rack.
    pub(crate) fn rack_lists_shown(&self) -> bool {
        self.rack.open && !self.rack_hides_lists()
    }

    /// The angle the turning records were last drawn at, in radians.
    pub fn rack_angle(&self) -> f32 {
        self.rack.angle.get()
    }

    /// Whether the workspace a pane's program made is that pane's child:
    /// its sessions are on the shelf of the parent's workspace, and it is
    /// not on the rack. Only with both the shelf and the rack.
    pub(crate) fn children_on_shelf(&self) -> bool {
        self.settings.crew_shelf() && self.settings.workspace_rack()
    }

    /// The pane whose program made the workspace `id`, while that pane is
    /// open, in a tab or behind the window.
    pub fn workspace_parent(&self, id: WorkspaceId, cx: &App) -> Option<PaneId> {
        let parent = self.workspaces.get(id)?.content().parent.get()?;
        self.workspace_of_pane(parent, cx).map(|_| parent)
    }

    /// The workspace of the pane `pane`, or of a terminal behind the
    /// window, that of the pane that started it.
    fn workspace_of_pane(&self, pane: PaneId, cx: &App) -> Option<WorkspaceId> {
        let agents = self.agents(cx);
        let mut pane = pane;
        for _ in 0..=agents.len() {
            if let Some(place) = self.locate(pane.get(), cx) {
                return Some(place.workspace);
            }
            let agent = agents.iter().find(|agent| agent.pane == pane)?;
            pane = agent.parent?;
        }
        None
    }

    /// For each workspace in their order, the place of the workspace of
    /// the pane that made it, while that pane is open. None at all
    /// without [`children_on_shelf`](Self::children_on_shelf).
    pub(crate) fn workspace_parents(&self, cx: &App) -> Vec<Option<usize>> {
        let ids: Vec<WorkspaceId> = self.workspaces.iter().map(|w| w.id()).collect();
        if !self.children_on_shelf() {
            return vec![None; ids.len()];
        }
        ids.iter()
            .map(|id| {
                let parent = self.workspaces.get(*id)?.content().parent.get()?;
                let workspace = self.workspace_of_pane(parent, cx)?;
                ids.iter().position(|other| *other == workspace)
            })
            .collect()
    }

    /// The workspace whose record stands for `id` on the rack: itself,
    /// or for a child, the workspace at the top of its parents.
    pub(crate) fn rack_home(&self, id: WorkspaceId, cx: &App) -> WorkspaceId {
        let ids: Vec<WorkspaceId> = self.workspaces.iter().map(|w| w.id()).collect();
        let Some(at) = ids.iter().position(|other| *other == id) else {
            return id;
        };
        ids[rack::home(&self.workspace_parents(cx), at)]
    }

    /// The workspaces with a record on the rack, and those in its
    /// bundle, each in the order of the workspaces. The children of
    /// panes are in neither while their parents are open.
    pub fn rack_workspaces(&self, cx: &App) -> (Vec<WorkspaceId>, Vec<WorkspaceId>) {
        let states = self.workspace_states(cx);
        let ids: Vec<WorkspaceId> = self.workspaces.iter().map(|w| w.id()).collect();
        let discs: Vec<Disc> = ids.iter().map(|id| disc(states.get(id).copied())).collect();
        let selected = self.workspaces.selected();
        let parents = self.workspace_parents(cx);
        let shown = rack::shown_without_children(
            &discs,
            &parents,
            ids.iter().position(|id| *id == selected),
        );
        let pick = |places: Vec<usize>| places.into_iter().map(|at| ids[at]).collect();
        (pick(shown.discs), pick(shown.bundled))
    }

    /// Whether the list of the bundle is open.
    pub fn rack_list_open(&self) -> bool {
        self.rack.list.is_some()
    }

    /// Opens the list of the bundle at `position` and gives it the
    /// keyboard. It closes when the keyboard goes elsewhere.
    fn open_rack_list(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let back = window.focused(cx);
        let focus = cx.focus_handle();
        let blur = cx.on_blur(&focus, window, |this, _, cx| {
            this.rack.list = None;
            cx.notify();
        });
        window.focus(&focus, cx);
        self.rack.list = Some(RackList {
            focus,
            back,
            position,
            _blur: blur,
        });
        cx.notify();
    }

    /// Closes the list of the bundle and gives the keyboard back to what
    /// had it before, or to the selected workspace.
    fn close_rack_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(list) = self.rack.list.take() else {
            return;
        };
        match list.back {
            Some(back) => window.focus(&back, cx),
            None => self.focus_selected(window, cx),
        }
        cx.notify();
    }

    /// A press on a row of the list: it closes, and the window goes to
    /// the workspace `id`.
    fn choose_from_rack_list(
        &mut self,
        id: WorkspaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rack.list = None;
        self.select_workspace(id, window, cx);
        cx.notify();
    }

    /// The field of the name of a workspace being typed, over the middle
    /// of the window: the rack has no room for it, and the sidebar of
    /// before, which has, is not drawn with the rack. Enter takes the
    /// name and Escape keeps the old one, as in the sidebar.
    pub(crate) fn rack_rename_overlay(&self) -> Option<impl IntoElement + use<>> {
        if !self.rack_shown() {
            return None;
        }
        let editor = self.renaming.as_ref()?.editor.clone();
        let menu = &self.settings.theme().menu;
        let shape = self.settings.theme().shape;
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .debug_selector(|| "workspace-rename".into())
                        .occlude()
                        .w(px(RENAME_WIDTH))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .p(px(10.))
                        .bg(hsla(menu.background))
                        .border_1()
                        .border_color(hsla(menu.border))
                        .rounded(px(shape.radius_float))
                        .shadow_lg()
                        .font_family(menu.font_family.clone())
                        .text_size(px(menu.font_size))
                        .text_color(hsla(menu.key_text))
                        .child("Rename Workspace")
                        .child(div().text_color(hsla(menu.text)).child(editor)),
                ),
        )
    }

    /// The list of the bundle over everything, while it is open, with a
    /// layer under it that takes a press anywhere else and closes it.
    pub(crate) fn rack_list_overlay(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let list = self.rack.list.as_ref()?;
        if !self.rack_shown() || !self.rack.open {
            return None;
        }
        let (_, bundled) = self.rack_workspaces(cx);
        let theme = self.settings.theme().sidebar.clone();
        let menu = self.settings.theme().menu.clone();
        let shape = self.settings.theme().shape;
        let rows = bundled.into_iter().enumerate().filter_map(|(at, id)| {
            let workspace = self.workspaces.iter().find(|w| w.id() == id)?;
            let name = self.drawn_workspace(id, cx).name;
            let label = name.clone();
            Some(
                div()
                    .id(("rack-list-row", id.get()))
                    .debug_selector(move || format!("rack-list-row-{at}"))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(shape.radius_row))
                    .cursor_pointer()
                    .hover(|row| row.bg(hsla(menu.selected_background)))
                    .child(
                        div()
                            .flex_none()
                            .size(px(8.))
                            .rounded(px(4.))
                            .bg(hsla(theme.workspace_color(workspace.color()))),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("rack-list-row-{at}:{label}"))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(name),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.choose_from_rack_list(id, window, cx);
                        }),
                    ),
            )
        });
        let panel = div()
            .id("rack-list")
            .debug_selector(|| "rack-list".into())
            .track_focus(&list.focus)
            .key_context(LIST_CONTEXT)
            .on_action(
                cx.listener(|this, _: &CloseRackList, window, cx| this.close_rack_list(window, cx)),
            )
            .occlude()
            .w(px(LIST_WIDTH))
            .max_h(px(360.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .p(px(4.))
            .bg(hsla(menu.background))
            .border_1()
            .border_color(hsla(menu.border))
            .rounded(px(shape.radius_float))
            .shadow_lg()
            .font_family(menu.font_family.clone())
            .text_size(px(menu.font_size))
            .text_color(hsla(menu.text))
            .children(rows);
        let layer = div()
            .id("rack-list-layer")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.close_rack_list(window, cx);
            }))
            .child(
                anchored()
                    .position(list.position)
                    .snap_to_window_with_margin(px(8.))
                    .child(panel),
            );
        Some(deferred(layer).with_priority(1))
    }

    /// Opens or closes the rack, and the Bots and Sessions parts beside
    /// it.
    pub(crate) fn toggle_rack_lists(&mut self, cx: &mut Context<Self>) {
        self.rack.open = !self.rack.open;
        if !self.rack.open {
            self.rack.list = None;
            self.forget_session_hover();
        }
        cx.notify();
    }

    /// Keeps the window drawn again every [`FRAME`] while a record
    /// turns, and stops when none does.
    pub(crate) fn keep_turning(&mut self, turning: bool, cx: &mut Context<Self>) {
        if !turning {
            self.rack.tick = None;
            self.rack.started = None;
            return;
        }
        if self.rack.tick.is_some() {
            return;
        }
        self.rack.tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FRAME).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }));
    }

    /// How many lines the name `text` takes in a slot.
    fn name_lines(&self, window: &Window, text: &str) -> usize {
        if text.is_empty() {
            return 1;
        }
        let theme = &self.settings.theme().sidebar;
        let run = TextRun {
            len: text.len(),
            font: font(theme.font_family.clone()),
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line =
            window
                .text_system()
                .shape_line(text.to_owned().into(), px(NAME_TEXT), &[run], None);
        let width = f32::from(line.width);
        // A little room is kept for where the lines are broken.
        (width / (SLOT_WIDTH - 6.)).ceil().max(1.) as usize
    }

    /// The rack: a row of buttons, and under it the records, which
    /// scroll when there are more than its height holds.
    pub(crate) fn workspace_rack(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        if !self.rack.open {
            self.keep_turning(false, cx);
            return self.closed_rack(cx);
        }
        let motion = self.settings.motion();
        let states = self.workspace_states(cx);
        let (on_rack, bundled) = self.rack_workspaces(cx);
        if bundled.is_empty() {
            self.rack.list = None;
        }
        let shown: Vec<_> = self
            .workspaces
            .iter()
            .filter(|workspace| on_rack.contains(&workspace.id()))
            .map(|workspace| {
                let id = workspace.id();
                let name = self.drawn_workspace(id, cx).name;
                let disc = disc(states.get(&id).copied());
                (id, workspace.color(), name, disc)
            })
            .collect();
        let mut slots: Vec<Slot> = shown
            .iter()
            .map(|(_, _, name, disc)| Slot {
                name_lines: self.name_lines(window, name),
                word: disc.word().is_some(),
            })
            .collect();
        // The bundle takes a slot with a line of text under its picture.
        let bundle_slot = (!bundled.is_empty()).then(Slot::default);
        slots.extend(bundle_slot);
        let top = benterm_layout::titlebar::top_space(window.is_fullscreen());
        let height = f32::from(window.viewport_size().height) - top - CONTROLS_HEIGHT;
        let fit = rack::fit(&slots, height);

        let turning = shown.iter().any(|(_, _, _, disc)| disc.spins(motion));
        self.keep_turning(turning, cx);
        let now = cx.background_executor().now();
        let angle = if turning {
            let started = *self.rack.started.get_or_insert(now);
            rack::angle(now.saturating_duration_since(started))
        } else {
            0.
        };
        self.rack.angle.set(angle);

        let whole_theme = self.settings.theme().clone();
        let theme = whole_theme.sidebar.clone();
        let tooltip_theme = whole_theme.menu.clone();
        let selected = self.rack_home(self.workspaces.selected(), cx);
        let records = shown
            .into_iter()
            .zip(slots.iter().copied())
            .enumerate()
            .map(|(at, ((id, color, name, disc), slot))| {
                let is_selected = id == selected;
                let at_cursor = self.sidebar.at(&SidebarItem::Workspace(id));
                let spins = disc.spins(motion);
                let state_color = match disc {
                    Disc::Waiting => Some(theme.session_waiting),
                    Disc::Error => Some(theme.session_error),
                    _ => None,
                };
                let ring = match disc {
                    Disc::Playing => theme.session_working,
                    _ => state_color.unwrap_or(theme.border),
                };
                let colors =
                    Colors::of(&whole_theme, hsla(theme.workspace_color(color)), hsla(ring));
                let look = Look {
                    disc,
                    spins,
                    selected: is_selected,
                    cursor: at_cursor,
                };
                let shapes = rack::record_shapes(fit.size, look, angle);
                let label = name.clone();
                let record = div()
                    .debug_selector(move || format!("rack-state-{at}:{}", disc.name()))
                    .flex_none()
                    .size(px(fit.size.disc()))
                    .child(
                        div()
                            .when(spins, |box_| {
                                box_.debug_selector(move || format!("rack-turning-{at}"))
                            })
                            .when(is_selected, |box_| {
                                box_.debug_selector(move || format!("rack-disc-{at}-selected"))
                            })
                            .size_full()
                            .child(paint_shapes(shapes, colors)),
                    );
                let name_line = div()
                    .debug_selector(move || format!("rack-name-{at}:{label}"))
                    .w(px(SLOT_WIDTH - 4.))
                    .h(px(slot.lines() as f32 * NAME_LINE))
                    .overflow_hidden()
                    .text_center()
                    .text_size(px(NAME_TEXT))
                    .line_height(px(NAME_LINE))
                    .line_clamp(NAME_LINES)
                    .text_ellipsis()
                    .text_color(hsla(if is_selected {
                        theme.item_text
                    } else {
                        theme.item_secondary_text
                    }))
                    .when(is_selected, |name| name.font_weight(FontWeight::BOLD))
                    .child(name.clone());
                let word = disc.word().map(|word| {
                    div()
                        .debug_selector(move || format!("rack-word-{at}:{word}"))
                        .h(px(WORD_LINE))
                        .line_height(px(WORD_LINE))
                        .text_size(px(WORD_TEXT))
                        .font_weight(FontWeight::BOLD)
                        .text_color(hsla(state_color.unwrap_or(theme.item_text)))
                        .child(word)
                });
                div()
                    .id(("rack-disc", id.get()))
                    .debug_selector(move || format!("rack-disc-{at}"))
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .items_center()
                    .w(px(SLOT_WIDTH))
                    .h(px(slot.height(fit.size)))
                    .pt(px(fit.size.top()))
                    .gap(px(fit.size.name_gap()))
                    .cursor_pointer()
                    .tooltip(crate::tooltip::Tooltip::text(
                        name.clone(),
                        tooltip_theme.clone(),
                    ))
                    .child(self.sidebar.drawn_at(SidebarItem::Workspace(id)))
                    .child(record)
                    .child(name_line)
                    .children(word)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.select_workspace(id, window, cx)
                        }),
                    )
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        let bundle = bundle_slot.map(|slot| {
            let label = rack::bundle_label(bundled.len());
            let selector = format!("rack-bundle-label:{label}");
            let open = self.rack.list.is_some();
            let colors = Colors::of(
                &whole_theme,
                hsla(theme.item_secondary_text),
                hsla(theme.border),
            );
            div()
                .id("rack-bundle")
                .debug_selector(|| "rack-bundle".into())
                .flex()
                .flex_col()
                .flex_none()
                .items_center()
                .w(px(SLOT_WIDTH))
                .h(px(slot.height(fit.size)))
                .pt(px(fit.size.top()))
                .gap(px(fit.size.name_gap()))
                .cursor_pointer()
                .tooltip(crate::tooltip::Tooltip::text(
                    BUNDLE_TIP,
                    tooltip_theme.clone(),
                ))
                .child(
                    div()
                        .flex_none()
                        .size(px(fit.size.disc()))
                        .child(paint_bundle(fit.size, colors, open)),
                )
                .child(
                    div()
                        .debug_selector(move || selector.clone())
                        .h(px(NAME_LINE))
                        .line_height(px(NAME_LINE))
                        .text_size(px(NAME_TEXT))
                        .text_color(hsla(theme.item_secondary_text))
                        .child(label),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        if this.rack.list.is_some() {
                            this.close_rack_list(window, cx);
                        } else {
                            let at = point(px(RACK_WIDTH + 4.), event.position.y);
                            this.open_rack_list(at, window, cx);
                        }
                    }),
                )
        });

        let button = |id: &'static str, label: &'static str, tip: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .flex()
                .items_center()
                .justify_center()
                .size(px(26.))
                .rounded(px(crate::theme::RADIUS_CONTROL))
                .text_color(hsla(theme.section_header_text))
                .cursor_pointer()
                .hover(|button| {
                    button
                        .bg(hsla(theme.item_hover_background))
                        .text_color(hsla(theme.item_text))
                })
                .tooltip(crate::tooltip::Tooltip::text(tip, tooltip_theme.clone()))
                .child(label)
        };
        let toggle = button("rack-expand", "«", "Hide Workspaces").on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.toggle_rack_lists(cx)),
        );
        let new = button("rack-new", "+", "New Workspace").on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| this.new_workspace(window, cx)),
        );
        div()
            .id("workspace-rack")
            .debug_selector(|| "workspace-rack".into())
            .flex()
            .flex_col()
            .flex_none()
            .w(px(RACK_WIDTH))
            .h_full()
            .min_h_0()
            .font_family(theme.font_family.clone())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .gap(px(2.))
                    .h(px(CONTROLS_HEIGHT))
                    .child(toggle)
                    .child(new),
            )
            .child(
                div()
                    .id("rack-scroll")
                    .debug_selector(|| "rack-scroll".into())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(GAP))
                    .py(px(PADDING))
                    .children(records)
                    .children(bundle),
            )
            .into_any_element()
    }
}

impl BentermWindow {
    /// The rack while it is closed: its buttons, one under the other.
    fn closed_rack(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.settings.theme().sidebar.clone();
        let tooltip_theme = self.settings.theme().menu.clone();
        let button = |id: &'static str, label: &'static str, tip: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .flex()
                .items_center()
                .justify_center()
                .size(px(26.))
                .rounded(px(crate::theme::RADIUS_CONTROL))
                .text_color(hsla(theme.section_header_text))
                .cursor_pointer()
                .hover(|button| {
                    button
                        .bg(hsla(theme.item_hover_background))
                        .text_color(hsla(theme.item_text))
                })
                .tooltip(crate::tooltip::Tooltip::text(tip, tooltip_theme.clone()))
                .child(label)
        };
        div()
            .id("workspace-rack-closed")
            .debug_selector(|| "workspace-rack-closed".into())
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .pt(px((CONTROLS_HEIGHT - 26.) / 2.))
            .w(px(rack::CLOSED_WIDTH))
            .h_full()
            .font_family(theme.font_family.clone())
            .child(button("rack-expand", "»", "Show Workspaces").on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.toggle_rack_lists(cx)),
            ))
            .child(button("rack-new", "+", "New Workspace").on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.new_workspace(window, cx)),
            ))
            .into_any_element()
    }
}

/// Paints one of `shapes` in the color of its part, `offset` from the
/// center of `bounds`.
fn paint_shape(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    shape: &Shape,
    offset: (f32, f32),
    colors: &Colors,
) {
    let center = bounds.center();
    let at = |x: f32, y: f32| center + point(px(offset.0 + x), px(offset.1 + y));
    let circle =
        |radius: f32| Bounds::new(at(-radius, -radius), size(px(2. * radius), px(2. * radius)));
    let color = colors.get(shape.paint());
    match *shape {
        Shape::Disc { radius, .. } => {
            window.paint_quad(fill(circle(radius), color).corner_radii(px(radius)));
        }
        Shape::Ring { radius, width, .. } => window.paint_quad(
            fill(circle(radius), transparent_black())
                .corner_radii(px(radius))
                .border_widths(px(width))
                .border_color(color),
        ),
        Shape::Line {
            from, to, width, ..
        } => line(window, at(from.0, from.1), at(to.0, to.1), width, color),
    }
}

/// Paints the parts of a record, from the center of the box it is in.
fn paint_shapes(shapes: Vec<Shape>, colors: Colors) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, (), window, _| {
            for shape in &shapes {
                paint_shape(window, bounds, shape, (0., 0.), &colors);
            }
        },
    )
    .size_full()
}

/// The parts of the bundle: three records laid one on another, with a
/// ring around them while its list is open, each with how far it is
/// from the center.
fn bundle_shapes(scale: Size, open: bool) -> Vec<(Shape, (f32, f32))> {
    let outer = scale.disc() / 2.;
    let radius = outer * 0.5;
    let step = outer * 0.24;
    let mut shapes = Vec::new();
    for at in [-1f32, 0., 1.] {
        let offset = (at * step, -at * step * 0.5);
        shapes.push((
            Shape::Disc {
                radius,
                paint: Paint::Record,
            },
            offset,
        ));
        shapes.push((
            Shape::Ring {
                radius,
                width: 1.,
                paint: Paint::Rim,
            },
            offset,
        ));
        shapes.push((
            Shape::Disc {
                radius: radius * 0.4,
                paint: Paint::Label,
            },
            offset,
        ));
    }
    if open {
        shapes.push((
            Shape::Ring {
                radius: outer,
                width: 1.5,
                paint: Paint::Selected,
            },
            (0., 0.),
        ));
    }
    shapes
}

/// Paints the bundle.
fn paint_bundle(scale: Size, colors: Colors, open: bool) -> impl IntoElement {
    let shapes = bundle_shapes(scale, open);
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, (), window, _| {
            for (shape, offset) in &shapes {
                paint_shape(window, bounds, shape, *offset, &colors);
            }
        },
    )
    .size_full()
}

/// A straight line with round ends.
fn line(
    window: &mut Window,
    from: gpui::Point<Pixels>,
    to: gpui::Point<Pixels>,
    width: f32,
    color: Hsla,
) {
    let mut path = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    }));
    path.move_to(from);
    path.line_to(to);
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// The records drawn into a picture, without GPUI, with the colors of the
/// theme in each appearance, so that how they look can be seen. With
/// `BENTERM_RACK_PICTURES` set to a directory, the pictures are written
/// there as `rack-dark.png` and `rack-light.png`.
#[cfg(test)]
mod picture {
    use benterm_config::Appearance;
    use benterm_layout::WorkspaceColor;
    use benterm_layout::workspace_rack::{Disc, Look, Shape, Size, record_shapes};

    use super::{Colors, bundle_shapes, hsla};
    use crate::theme::Theme;

    /// How many pixels a point is.
    const SCALE: f32 = 8.;
    /// The side of a cell, in points.
    const CELL: f32 = 48.;

    fn rgba(color: gpui::Hsla) -> [f32; 4] {
        let c = gpui::Rgba::from(color);
        [c.r, c.g, c.b, c.a]
    }

    fn covers(shape: &Shape, x: f32, y: f32) -> bool {
        match *shape {
            Shape::Disc { radius, .. } => x.hypot(y) <= radius,
            Shape::Ring { radius, width, .. } => {
                let d = x.hypot(y);
                d <= radius && d >= radius - width
            }
            Shape::Line {
                from, to, width, ..
            } => {
                let (dx, dy) = (to.0 - from.0, to.1 - from.1);
                let t =
                    (((x - from.0) * dx + (y - from.1) * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
                (x - from.0 - t * dx).hypot(y - from.1 - t * dy) <= width / 2.
            }
        }
    }

    /// The color at `(x, y)` from the center of a cell, over `under`.
    fn color_at(
        shapes: &[(Shape, (f32, f32))],
        colors: &Colors,
        under: [f32; 4],
        x: f32,
        y: f32,
    ) -> [f32; 4] {
        let mut out = under;
        for (shape, (dx, dy)) in shapes {
            if covers(shape, x - dx, y - dy) {
                let c = rgba(colors.get(shape.paint()));
                for i in 0..3 {
                    out[i] = c[i] * c[3] + out[i] * (1. - c[3]);
                }
            }
        }
        out
    }

    /// The records of the rack in `appearance`, in a row: still,
    /// turning, waiting, failed, open, open and waiting, under the
    /// cursor, and the bundle.
    fn picture(appearance: Appearance) -> image::RgbaImage {
        let config = benterm_config::parse("[light]\ntheme = \"catppuccin-latte\"\n")
            .unwrap()
            .config;
        let theme = Theme::from_config(&config.for_appearance(appearance));
        let look = |disc, spins, selected, cursor| Look {
            disc,
            spins,
            selected,
            cursor,
        };
        let records = [
            look(Disc::Still, false, false, false),
            look(Disc::Playing, true, false, false),
            look(Disc::Waiting, false, false, false),
            look(Disc::Error, false, false, false),
            look(Disc::Still, false, true, false),
            look(Disc::Waiting, false, true, false),
            look(Disc::Still, false, false, true),
        ];
        let mut cells: Vec<Vec<(Shape, (f32, f32))>> = records
            .iter()
            .map(|look| {
                record_shapes(Size::Normal, *look, 1.)
                    .into_iter()
                    .map(|shape| (shape, (0., 0.)))
                    .collect()
            })
            .collect();
        cells.push(bundle_shapes(Size::Normal, false));
        let sidebar = &theme.sidebar;
        let under = rgba(hsla(sidebar.background));
        let side = (CELL * SCALE) as u32;
        let mut image = image::RgbaImage::new(side * cells.len() as u32, side);
        for (at, shapes) in cells.iter().enumerate() {
            let disc = records.get(at).map_or(Disc::Still, |look| look.disc);
            let state = match disc {
                Disc::Playing => sidebar.session_working,
                Disc::Waiting => sidebar.session_waiting,
                Disc::Error => sidebar.session_error,
                Disc::Still => sidebar.border,
            };
            let label = sidebar
                .workspace_color(WorkspaceColor::from_index(at % WorkspaceColor::COUNT).unwrap());
            let colors = Colors::of(&theme, hsla(label), hsla(state));
            for py in 0..side {
                for px in 0..side {
                    let x = (px as f32 + 0.5) / SCALE - CELL / 2.;
                    let y = (py as f32 + 0.5) / SCALE - CELL / 2.;
                    let c = color_at(shapes, &colors, under, x, y);
                    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
                    image.put_pixel(
                        at as u32 * side + px,
                        py,
                        image::Rgba([byte(c[0]), byte(c[1]), byte(c[2]), 255]),
                    );
                }
            }
        }
        image
    }

    #[test]
    fn the_records_are_drawn_round_on_the_rack_in_both_appearances() {
        for (appearance, name) in [(Appearance::Dark, "dark"), (Appearance::Light, "light")] {
            let image = picture(appearance);
            let at = |x: f32, y: f32| {
                *image.get_pixel(
                    ((CELL / 2. + x) * SCALE) as u32,
                    ((CELL / 2. + y) * SCALE) as u32,
                )
            };
            let under = at(-CELL / 2. + 0.2, -CELL / 2. + 0.2);
            // On the record, between its grooves, it is not the rack.
            let on_record = at(0., -0.77 * 16.5);
            let differ = (0..3)
                .map(|i| (on_record[i] as i32 - under[i] as i32).abs())
                .max()
                .unwrap();
            assert!(differ > 40, "{name}: {on_record:?} on {under:?}");
            // The corners of a cell are the rack: nothing square is drawn.
            for (x, y) in [(-20., -20.), (20., -20.), (-20., 20.), (20., 20.)] {
                assert_eq!(at(x, y), under, "{name}: a corner at {x} {y}");
            }
            if let Some(dir) = std::env::var_os("BENTERM_RACK_PICTURES") {
                let path = std::path::Path::new(&dir).join(format!("rack-{name}.png"));
                image.save(&path).unwrap();
            }
        }
    }
}
