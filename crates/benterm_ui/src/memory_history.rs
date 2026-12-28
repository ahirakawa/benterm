//! The history of a bot's memory in the window.
//!
//! When a bot starts, and each time a turn of it ends, which is when its
//! agent stops working, the window keeps what its `MEMORY.md` holds if
//! that changed. `benterm_task::MemoryHistory` keeps it beside the
//! session file, outside the bot's home, where the bot cannot write.
//!
//! The button History of a bot's row opens the list of its versions,
//! newest first, with the diff of the chosen one against the one before
//! it. Restore puts the chosen version back in the memory file, and that
//! is kept as a version too. Up and Down choose, Cmd-Enter restores and
//! Escape closes the list and gives the keyboard back to where it was.

use std::collections::HashSet;

use benterm_agent::AgentState;
use benterm_layout::PaneId;
use benterm_task::{LineKind, MemoryHistory, MemoryVersion, memory_diff};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, InteractiveElement, IntoElement, KeyBinding,
    MouseButton, ParentElement, ScrollHandle, StatefulInteractiveElement, Styled, Window, actions,
    div, px,
};

use crate::terminal_view::hsla;
use crate::theme::{RADIUS_CARD, RADIUS_CONTROL, small_text};
use crate::{AgentNews, BentermWindow};

actions!(
    memory_history,
    [
        CloseMemoryHistory,
        NextMemoryVersion,
        PreviousMemoryVersion,
        RestoreMemoryVersion,
    ]
);

const KEY_CONTEXT: &str = "MemoryHistory";
const WIDTH: f32 = 640.;
/// How far below the top of the window the list floats, and how far
/// above the bottom it ends at the most.
const TOP: f32 = 48.;
const PADDING: f32 = 16.;
/// The most rows of versions shown before the list scrolls.
const LIST_HEIGHT: f32 = 160.;

pub fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("escape", CloseMemoryHistory, context),
        KeyBinding::new("down", NextMemoryVersion, context),
        KeyBinding::new("up", PreviousMemoryVersion, context),
        KeyBinding::new("cmd-enter", RestoreMemoryVersion, context),
    ]);
}

/// The list while it is open.
struct OpenHistory {
    bot: String,
    /// Newest first.
    versions: Vec<MemoryVersion>,
    /// The place of the chosen version in `versions`.
    chosen: usize,
    /// Why the versions could not be read, or one not be put back.
    note: Option<String>,
    focus: FocusHandle,
    /// What had the keyboard when the list opened.
    back: Option<FocusHandle>,
    scroll: ScrollHandle,
}

/// The history of the bots' memory, and the list while it is open.
#[derive(Default)]
pub(crate) struct MemoryHistoryState {
    store: MemoryHistory,
    /// The panes of the bots whose agent is working.
    working: HashSet<PaneId>,
    open: Option<OpenHistory>,
}

impl MemoryHistoryState {
    pub(crate) fn new(store: MemoryHistory) -> Self {
        Self {
            store,
            ..Self::default()
        }
    }

    pub(crate) fn store(&self) -> &MemoryHistory {
        &self.store
    }
}

/// The day and the time of `at_ms`, milliseconds since 1970, on the
/// user's clock.
fn when(at_ms: u64) -> String {
    let seconds = (at_ms / 1000) as libc::time_t;
    // SAFETY: `localtime_r` writes only into the `tm` it is given.
    unsafe {
        let mut local: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&seconds, &mut local).is_null() {
            return String::new();
        }
        format!(
            "{}-{:02}-{:02} {:02}:{:02}",
            local.tm_year + 1900,
            local.tm_mon + 1,
            local.tm_mday,
            local.tm_hour,
            local.tm_min
        )
    }
}

impl BentermWindow {
    /// Keeps the memory of the bot named `name` if it changed since its
    /// newest version.
    pub(crate) fn note_bot_memory(&mut self, name: &str) {
        let Some(bot) = self.bots().iter().find(|bot| bot.name == name) else {
            return;
        };
        let memory = bot.memory_path();
        if let Err(error) = self.memory_history.store.note(name, &memory) {
            eprintln!("benterm: could not keep the memory of the bot {name}: {error}");
        }
        if self
            .memory_history
            .open
            .as_ref()
            .is_some_and(|open| open.bot == name)
        {
            self.read_memory_history();
        }
    }

    /// Keeps the memory of a bot when a turn of it has ended: when its
    /// agent in `pane` was working and is no longer.
    pub(crate) fn bot_memory_news(&mut self, pane: PaneId, news: AgentNews) {
        let working = match news {
            AgentNews::Changed(status) => status.state == AgentState::Working,
            AgentNews::Closed => false,
        };
        let was_working = if working {
            !self.memory_history.working.insert(pane)
        } else {
            self.memory_history.working.remove(&pane)
        };
        if working || !was_working {
            return;
        }
        if let Some(name) = self.bot_in(pane) {
            self.note_bot_memory(&name);
        }
    }

    pub fn memory_history_is_open(&self) -> bool {
        self.memory_history.open.is_some()
    }

    /// Opens the list of the versions of the memory of the bot named
    /// `name`, which takes the keyboard.
    pub fn open_memory_history(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        self.memory_history.open = Some(OpenHistory {
            bot: name.to_owned(),
            versions: Vec::new(),
            chosen: 0,
            note: None,
            focus: focus.clone(),
            back: window.focused(cx),
            scroll: ScrollHandle::new(),
        });
        self.read_memory_history();
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Closes the list, and gives the keyboard back to where it was.
    pub fn close_memory_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.memory_history.open.take() else {
            return;
        };
        match open.back {
            Some(back) => window.focus(&back, cx),
            None => self.focus_selected(window, cx),
        }
        cx.notify();
    }

    /// Reads the versions of the open list again, and chooses the newest.
    fn read_memory_history(&mut self) {
        let Some(open) = &mut self.memory_history.open else {
            return;
        };
        match self.memory_history.store.versions(&open.bot) {
            Ok(mut versions) => {
                versions.reverse();
                open.versions = versions;
                open.note = None;
            }
            Err(error) => {
                open.note = Some(format!("記憶の履歴を読めませんでした（{error}）。"));
            }
        }
        open.chosen = 0;
    }

    fn choose_memory_version(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(open) = &mut self.memory_history.open
            && !open.versions.is_empty()
        {
            let last = open.versions.len() as isize - 1;
            open.chosen = (open.chosen as isize + by).clamp(0, last) as usize;
            open.scroll.scroll_to_item(open.chosen);
            cx.notify();
        }
    }

    /// Puts the chosen version back in the bot's memory file.
    fn restore_memory_version(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.memory_history.open else {
            return;
        };
        let Some(version) = open.versions.get(open.chosen) else {
            return;
        };
        let (name, id) = (open.bot.clone(), version.id);
        let memory = self
            .bots()
            .iter()
            .find(|bot| bot.name == name)
            .map(|bot| bot.memory_path());
        let result = match memory {
            Some(memory) => self
                .memory_history
                .store
                .restore(&name, id, &memory)
                .map(|_| ())
                .map_err(|error| format!("記憶を #{id} の内容に戻せませんでした（{error}）。")),
            None => Err(format!(
                "Bot「{name}」が見つかりません。ほかのウィンドウで削除されたかもしれません。"
            )),
        };
        self.read_memory_history();
        if let (Err(note), Some(open)) = (result, &mut self.memory_history.open) {
            open.note = Some(note);
        }
        cx.notify();
    }

    /// The list floating over the top of the window, while it is open.
    pub(crate) fn memory_history_overlay(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.memory_history.open.as_ref()?;
        let theme = self.settings.theme();
        let colors = &theme.sidebar;
        let diff_theme = &theme.diff;
        let room = (window.viewport_size().height - px(2. * TOP)).max(px(160.));
        let small = px(small_text(colors.font_size));
        let mut body: Vec<AnyElement> = Vec::new();
        if let Some(note) = &open.note {
            body.push(
                div()
                    .debug_selector(|| "memory-history-note".into())
                    .text_color(hsla(theme.command_palette.error))
                    .child(note.clone())
                    .into_any_element(),
            );
        }
        if open.versions.is_empty() {
            body.push(
                div()
                    .debug_selector(|| "memory-history-empty".into())
                    .text_color(hsla(colors.item_secondary_text))
                    .child(
                        "記憶の変更はまだありません。Bot を起動したときと、Bot のターンが終わるたびに MEMORY.md を確かめ、変わっていればその内容をここに残します。",
                    )
                    .into_any_element(),
            );
        } else {
            let rows = open.versions.iter().enumerate().map(|(place, version)| {
                let chosen = place == open.chosen;
                let what = match version.restored_from {
                    Some(from) => div()
                        .debug_selector(move || format!("memory-restored-{place}"))
                        .text_color(hsla(colors.item_secondary_text))
                        .child(format!("Restored from #{from}")),
                    None if place + 1 == open.versions.len() => div()
                        .text_color(hsla(colors.item_secondary_text))
                        .child("Oldest"),
                    None => div()
                        .text_color(hsla(colors.item_secondary_text))
                        .child("Changed"),
                };
                div()
                    .id(("memory-version", place))
                    .debug_selector(move || format!("memory-version-{place}"))
                    .flex()
                    .gap(px(12.))
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(RADIUS_CONTROL))
                    .cursor_pointer()
                    .map(|row| {
                        if chosen {
                            row.bg(hsla(colors.item_hover_background))
                                .font_weight(FontWeight::SEMIBOLD)
                        } else {
                            row.hover(|row| row.bg(hsla(colors.item_hover_background)))
                        }
                    })
                    .child(div().w(px(48.)).child(format!("#{}", version.id)))
                    .child(div().w(px(140.)).child(when(version.at_ms)))
                    .child(what)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(open) = &mut this.memory_history.open {
                                open.chosen = place;
                            }
                            cx.notify();
                        }),
                    )
            });
            body.push(
                div()
                    .id("memory-versions")
                    .max_h(px(LIST_HEIGHT))
                    .flex_none()
                    .overflow_y_scroll()
                    .track_scroll(&open.scroll)
                    .flex()
                    .flex_col()
                    .children(rows)
                    .into_any_element(),
            );
            let after = &open.versions[open.chosen].content;
            let before = open
                .versions
                .get(open.chosen + 1)
                .map_or("", |version| version.content.as_str());
            let lines = memory_diff(before, after);
            let (mut added, mut removed) = (0, 0);
            let rows: Vec<AnyElement> = lines
                .iter()
                .map(|line| {
                    let (mark, background, selector) = match line.kind {
                        LineKind::Added => {
                            added += 1;
                            (
                                "+",
                                Some(diff_theme.added_background),
                                Some(format!("memory-diff-added-{}", added - 1)),
                            )
                        }
                        LineKind::Removed => {
                            removed += 1;
                            (
                                "-",
                                Some(diff_theme.removed_background),
                                Some(format!("memory-diff-removed-{}", removed - 1)),
                            )
                        }
                        LineKind::Context => (" ", None, None),
                    };
                    div()
                        .flex()
                        .px(px(8.))
                        .when_some(background, |row, background| row.bg(hsla(background)))
                        .when_some(selector, |row, selector| {
                            row.debug_selector(move || selector.clone())
                        })
                        .child(div().w(px(16.)).flex_none().child(mark))
                        .child(div().flex_1().min_w_0().child(line.text.clone()))
                        .into_any_element()
                })
                .collect();
            let changes = if added == 0 && removed == 0 {
                div()
                    .px(px(8.))
                    .py(px(4.))
                    .text_color(hsla(diff_theme.secondary_text))
                    .child("前の版と同じ内容です。")
                    .into_any_element()
            } else {
                div().flex().flex_col().children(rows).into_any_element()
            };
            body.push(
                div()
                    .debug_selector(|| "memory-diff".into())
                    .flex()
                    .flex_col()
                    .py(px(4.))
                    .rounded(px(RADIUS_CONTROL))
                    .border_1()
                    .border_color(hsla(diff_theme.border))
                    .bg(hsla(diff_theme.background))
                    .text_color(hsla(diff_theme.text))
                    .font_family(crate::theme::installed_mono_font(&theme.terminal, cx))
                    .text_size(small)
                    .child(changes)
                    .into_any_element(),
            );
        }
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .px(px(8.))
                .py(px(2.))
                .rounded(px(RADIUS_CONTROL))
                .border_1()
                .border_color(hsla(theme.command_palette.input_border))
                .cursor_pointer()
                .hover(|button| button.bg(hsla(colors.item_hover_background)))
                .child(label)
        };
        let close = button("memory-history-close", "Close").on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.close_memory_history(window, cx)
            }),
        );
        let restore = (!open.versions.is_empty()).then(|| {
            button("memory-restore", "Restore  ⌘↵").on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.restore_memory_version(cx)
                }),
            )
        });
        let panel = div()
            .id("memory-history")
            .debug_selector(|| "memory-history".into())
            .key_context(KEY_CONTEXT)
            .track_focus(&open.focus)
            .on_action(cx.listener(|this, _: &CloseMemoryHistory, window, cx| {
                this.close_memory_history(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &NextMemoryVersion, _, cx| this.choose_memory_version(1, cx)),
            )
            .on_action(cx.listener(|this, _: &PreviousMemoryVersion, _, cx| {
                this.choose_memory_version(-1, cx)
            }))
            .on_action(
                cx.listener(|this, _: &RestoreMemoryVersion, _, cx| {
                    this.restore_memory_version(cx)
                }),
            )
            .occlude()
            .w(px(WIDTH))
            .max_w_full()
            .max_h(room)
            .flex()
            .flex_col()
            .bg(hsla(theme.command_palette.background))
            .border_1()
            .border_color(hsla(theme.command_palette.border))
            .rounded(px(RADIUS_CARD))
            .shadow_lg()
            .font_family(colors.font_family.clone())
            .text_size(px(colors.font_size))
            .text_color(hsla(colors.item_text))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(PADDING))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(hsla(colors.border))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("Memory History: {}", open.bot)),
                    )
                    .child(close),
            )
            .child(
                div()
                    .id("memory-history-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .p(px(PADDING))
                    .children(body),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .px(px(PADDING))
                    .py(px(8.))
                    .border_t_1()
                    .border_color(hsla(colors.border))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(small)
                            .text_color(hsla(colors.item_secondary_text))
                            .child("差分は選んだ版と1つ前の版の違いです。↑↓ で選ぶ · Esc で閉じる"),
                    )
                    .children(restore),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .child(crate::design::modal_scrim(theme.terminal.background))
                .child(
                    div()
                        .absolute()
                        .top(px(TOP))
                        .left_0()
                        .right_0()
                        .px(px(PADDING))
                        .flex()
                        .justify_center()
                        .child(crate::browser::covers())
                        .child(panel),
                )
                .into_any_element(),
        )
    }
}
