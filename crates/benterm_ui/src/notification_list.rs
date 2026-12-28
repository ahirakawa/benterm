//! The list of notifications: `Notifications: Show Notifications` in the
//! command palette lists the notifications shown in the bottom right
//! corner, the newest first, with when they were shown, what they said
//! and who they were from, also after they went from the corner. Choosing
//! one goes to its pane, or opens the peek of an agent behind the window,
//! while it is still there.
//!
//! The window keeps them in memory only, as
//! [`benterm_core::NotificationLog`] does, since they can hold a
//! terminal's output or a command. The list answers no permission: a
//! notification read again can be of a question that is over.

use benterm_core::NotificationLog;
use benterm_layout::PaneId;
use benterm_session::past::shown_time;
use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, InteractiveElement, IntoElement,
    KeyBinding, MouseButton, ParentElement, Render, ScrollHandle, StatefulInteractiveElement,
    Styled, Subscription, Window, actions, div, px,
};

use crate::BentermWindow;
use crate::terminal_view::hsla;
use crate::theme::CommandPaletteTheme;
use crate::toast::Toast;

actions!(
    notifications,
    [
        /// Opens the list of the notifications shown, or closes it if it
        /// is open.
        ShowNotifications,
        /// Goes to the pane of the notification selected in the list.
        OpenNotification,
        SelectNextNotification,
        SelectPreviousNotification,
        CloseNotifications,
    ]
);

/// The key context of the list, which its bindings are limited to.
const KEY_CONTEXT: &str = "Notifications";

const WIDTH: f32 = 680.;
/// How far below the top of the window the list floats.
const TOP: f32 = 48.;
const MAX_LIST_HEIGHT: f32 = 420.;

/// What the empty list says.
const EMPTY: &str = "右下に出た通知は、消えたあとも新しい順にここに並びます。";

/// Binds the keys that work while the list has the keyboard.
pub fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNextNotification, context),
        KeyBinding::new("up", SelectPreviousNotification, context),
        KeyBinding::new("enter", OpenNotification, context),
        KeyBinding::new("escape", CloseNotifications, context),
    ]);
}

/// A notification as a row shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownNotification {
    /// The pane it came from.
    pub pane: PaneId,
    /// When it was shown.
    pub time: String,
    /// What happened, as the notification said it.
    pub title: String,
    /// What a program said, under the title.
    pub body: Option<String>,
    /// Who it was from: the agent or program, and the name or folder of
    /// its pane.
    pub source: String,
}

/// What the list tells the window.
pub enum NotificationListEvent {
    /// A row was chosen.
    Open(PaneId),
    Dismissed,
}

/// The list as a view.
pub struct NotificationList {
    rows: Vec<ShownNotification>,
    selected: usize,
    focus: FocusHandle,
    theme: CommandPaletteTheme,
    scroll: ScrollHandle,
}

impl NotificationList {
    fn new(
        log: &NotificationLog<Toast>,
        theme: CommandPaletteTheme,
        cx: &mut Context<Self>,
    ) -> Self {
        let utc_offset = crate::progress_board::utc_offset();
        let rows = log
            .newest_first()
            .map(|logged| {
                let toast = &logged.notification;
                ShownNotification {
                    pane: toast.pane,
                    time: shown_time(logged.at_ms, utc_offset),
                    title: toast.title.clone(),
                    body: toast.body.clone(),
                    source: toast.source.clone(),
                }
            })
            .collect();
        Self {
            rows,
            selected: 0,
            focus: cx.focus_handle(),
            theme,
            scroll: ScrollHandle::new(),
        }
    }

    /// The notifications listed, the newest first.
    pub fn shown(&self) -> Vec<ShownNotification> {
        self.rows.clone()
    }

    /// Which row Enter chooses, if any is listed.
    pub fn selected(&self) -> Option<usize> {
        let count = self.rows.len();
        (count > 0).then(|| self.selected.min(count - 1))
    }

    /// The sentence of the list, when it has no rows.
    pub fn message(&self) -> Option<String> {
        self.rows.is_empty().then(|| EMPTY.to_owned())
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get(index) {
            cx.emit(NotificationListEvent::Open(row.pane));
        }
    }

    fn open_selected(&mut self, _: &OpenNotification, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(selected) = self.selected() {
            self.choose(selected, cx);
        }
    }

    fn close(&mut self, _: &CloseNotifications, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(NotificationListEvent::Dismissed);
    }

    fn select_next(&mut self, _: &SelectNextNotification, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(selected) = self.selected() {
            self.select((selected + 1).min(self.rows.len() - 1), cx);
        }
    }

    fn select_previous(
        &mut self,
        _: &SelectPreviousNotification,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(selected) = self.selected() {
            self.select(selected.saturating_sub(1), cx);
        }
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = index;
        self.scroll.scroll_to_item(index);
        cx.notify();
    }

    fn row(
        &self,
        index: usize,
        shown: ShownNotification,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = &self.theme;
        let small = px(crate::theme::small_text(theme.font_size));
        let place = format!("{} · {}", shown.source, shown.time);
        div()
            .id(("notification", index))
            .debug_selector(|| format!("notification-{index}"))
            .flex()
            .flex_col()
            .mx_1()
            .px(px(10.))
            .py(px(4.))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .cursor_pointer()
            .when(selected, |row| row.bg(hsla(theme.selected_background)))
            .when(!selected, |row| {
                row.hover(|row| row.bg(hsla(theme.selected_background)))
            })
            .child(div().truncate().child(shown.title))
            .children(shown.body.map(|body| {
                div()
                    .flex()
                    .flex_col()
                    .text_size(small)
                    .text_color(hsla(theme.secondary_text))
                    .children(
                        body.lines()
                            .map(|line| div().truncate().child(line.to_owned())),
                    )
            }))
            .child(
                div()
                    .truncate()
                    .text_size(small)
                    .text_color(hsla(theme.secondary_text))
                    .child(place),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.select(index, cx);
                    this.choose(index, cx);
                }),
            )
    }

    fn footer(&self) -> impl IntoElement {
        let theme = &self.theme;
        let hint = |key: &str, label: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .children(crate::design::kbd_group(
                    key,
                    theme.input_background,
                    theme.border,
                    theme.secondary_text,
                    theme.font_size,
                ))
                .child(label)
        };
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .px_3()
            .py(px(6.))
            .bg(hsla(theme.input_background))
            .border_t_1()
            .border_color(crate::design::subtle_border(
                theme.border,
                theme.input_background,
            ))
            .text_size(px(crate::theme::small_text(theme.font_size)))
            .text_color(hsla(theme.secondary_text))
            .child(hint("↑ ↓", "Select"))
            .child(hint("↩", "Open"))
            .child(hint("Esc", "Close"))
    }
}

impl EventEmitter<NotificationListEvent> for NotificationList {}

impl Render for NotificationList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.selected();
        let theme = self.theme.clone();
        let rows: Vec<_> = self
            .shown()
            .into_iter()
            .enumerate()
            .map(|(index, shown)| {
                self.row(index, shown, selected == Some(index), cx)
                    .into_any_element()
            })
            .collect();
        let message = self.message().map(|message| {
            div()
                .px_3()
                .py(px(8.))
                .text_size(px(crate::theme::small_text(theme.font_size)))
                .text_color(hsla(theme.secondary_text))
                .child(message)
        });
        div()
            .id("notifications")
            .debug_selector(|| "notifications".into())
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::open_selected))
            .on_action(cx.listener(Self::close))
            .occlude()
            .relative()
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(hsla(theme.background))
            .border_1()
            .border_color(hsla(theme.border))
            .rounded(px(crate::theme::RADIUS_CARD))
            .shadow_lg()
            .font_family(theme.font_family.clone())
            .text_size(px(theme.font_size))
            .text_color(hsla(theme.text))
            .child(crate::design::top_highlight_bar(theme.background))
            .child(
                div()
                    .px_3()
                    .py_2()
                    .bg(hsla(theme.input_background))
                    .border_b_1()
                    .border_color(hsla(theme.input_border))
                    .child("Notifications"),
            )
            .children(message)
            .when(!rows.is_empty(), |list| {
                list.child(
                    div()
                        .id("notifications-list")
                        .flex()
                        .flex_col()
                        .py_1()
                        .max_h(px(MAX_LIST_HEIGHT))
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .children(rows),
                )
            })
            .child(self.footer())
    }
}

/// The list while it is open in a window.
pub(crate) struct OpenNotificationList {
    view: Entity<NotificationList>,
    _subscriptions: [Subscription; 2],
}

impl BentermWindow {
    /// The list of notifications, while it is open.
    pub fn notification_list(&self) -> Option<Entity<NotificationList>> {
        self.notification_list
            .as_ref()
            .map(|open| open.view.clone())
    }

    /// Opens the list and gives it the keyboard, or closes it if it is
    /// open.
    pub(crate) fn toggle_notification_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.notification_list.is_some() {
            self.close_notification_list(window, cx);
            return;
        }
        self.close_command_palette(None, window, cx);
        self.close_pane_search(window, cx);
        let theme = self.settings.theme().command_palette.clone();
        let log = self.notification_log();
        let view = cx.new(|cx| NotificationList::new(log, theme, cx));
        let events = cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
            // A pane that is gone is not gone to, and the list stays.
            NotificationListEvent::Open(pane) => {
                if this.open_notified(*pane, window, cx) {
                    this.close_notification_list(window, cx);
                }
            }
            NotificationListEvent::Dismissed => this.close_notification_list(window, cx),
        });
        let focus = view.read(cx).focus.clone();
        let list = view.entity_id();
        // The keyboard went somewhere else; the list goes away.
        let blur = cx.on_blur(&focus, window, move |this, _, cx| {
            if this
                .notification_list
                .take_if(|open| open.view.entity_id() == list)
                .is_some()
            {
                cx.notify();
            }
        });
        self.notification_list = Some(OpenNotificationList {
            view,
            _subscriptions: [events, blur],
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Closes the list and gives the keyboard back to the focused pane,
    /// or to the peek it was opened over.
    fn close_notification_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.notification_list.take().is_none() {
            return;
        }
        if !self.focus_peek(window, cx) {
            self.focus_selected(window, cx);
        }
        cx.notify();
    }

    /// The list floating over the top of the window, while it is open.
    pub(crate) fn notification_list_overlay(&self) -> Option<impl IntoElement + use<>> {
        let terminal_bg = self.settings.theme().terminal.background;
        self.notification_list.as_ref().map(|open| {
            div()
                .absolute()
                .inset_0()
                .child(crate::design::modal_scrim(terminal_bg))
                .child(
                    div()
                        .absolute()
                        .top(px(TOP))
                        .left_0()
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(crate::browser::covers())
                        .child(open.view.clone()),
                )
        })
    }
}
