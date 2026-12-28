//! The usage of the agents: `Usage: Show Usage` in the command palette
//! shows the limits of Codex with when they were written, and the tokens
//! Claude Code and Codex used by day and by conversation, with the costs
//! their transcripts have.
//!
//! The transcripts are read on a thread of the background executor, as
//! [`benterm_session::usage`] reads them: only read, a limited part of a
//! limited number, and of them only the counts.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use benterm_session::Agent;
use benterm_session::past::{Roots, shown_time};
use benterm_session::usage::{
    self, ConversationUsage, DayUsage, LIMITS, LimitWindow, Tokens, Usage,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement,
    KeyBinding, ParentElement, Render, ScrollHandle, StatefulInteractiveElement, Styled,
    Subscription, Task, Window, actions, div, px,
};

use crate::BentermWindow;
use crate::terminal_view::hsla;
use crate::theme::CommandPaletteTheme;

actions!(
    usage,
    [
        /// Shows the usage of the agents, or closes it if it is shown.
        ShowUsage,
        CloseUsage,
    ]
);

/// The key context of the view, which its bindings are limited to.
const KEY_CONTEXT: &str = "Usage";

const WIDTH: f32 = 680.;
/// How far below the top of the window the view floats.
const TOP: f32 = 48.;
const MAX_HEIGHT: f32 = 480.;

/// Binds the keys that work while the view has the keyboard.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", CloseUsage, Some(KEY_CONTEXT))]);
}

/// A limit of Codex as the view shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownLimit {
    pub name: String,
    /// What was used of each window.
    pub used: String,
    /// When it was written, and when the windows reset.
    pub note: String,
}

/// A day or a conversation as a row shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownUsage {
    /// The id of the conversation; empty for a day.
    pub id: String,
    pub when: String,
    /// The agent's product name.
    pub agent: String,
    /// All the tokens.
    pub tokens: String,
    /// The tokens of each kind.
    pub detail: String,
    pub cost: Option<String>,
    /// That the counts may be short.
    pub note: Option<String>,
}

fn agent_name(agent: Agent) -> &'static str {
    match agent {
        Agent::Claude => "Claude Code",
        Agent::Codex => "Codex",
        Agent::Antigravity => "Antigravity",
    }
}

/// `count` with a comma every three digits: `1,234,567`.
fn thousands(count: u64) -> String {
    let digits = count.to_string();
    let mut shown = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            shown.push(',');
        }
        shown.push(digit);
    }
    shown
}

fn percent(value: f64) -> String {
    let shown = format!("{value:.1}");
    format!("{}%", shown.strip_suffix(".0").unwrap_or(&shown))
}

fn detail(tokens: &Tokens) -> String {
    format!(
        "Input {} · Cache Read {} · Cache Write {} · Output {}",
        thousands(tokens.input),
        thousands(tokens.cache_read),
        thousands(tokens.cache_write),
        thousands(tokens.output)
    )
}

fn dollars(cost: f64) -> String {
    format!("${cost:.2}")
}

/// The length of a window: `5 時間`, `7 日`.
fn window_name(window: &LimitWindow) -> String {
    match window.window_minutes {
        Some(minutes) if minutes > 0 && minutes % 1440 == 0 => format!("{} 日", minutes / 1440),
        Some(minutes) if minutes > 0 && minutes % 60 == 0 => format!("{} 時間", minutes / 60),
        Some(minutes) => format!("{minutes} 分"),
        None => "枠".to_owned(),
    }
}

/// The window in a sentence: `5 時間の枠`, or `枠` when its length is not
/// known.
fn window_label(window: &LimitWindow) -> String {
    match window.window_minutes {
        Some(_) => format!("{}の枠", window_name(window)),
        None => "枠".to_owned(),
    }
}

/// The view of the usage.
pub struct UsageView {
    /// `None` while the transcripts are read.
    usage: Option<Usage>,
    days: Vec<DayUsage>,
    utc_offset: i64,
    /// When the view was opened, which the reset times are weighed
    /// against.
    now_ms: u64,
    focus: FocusHandle,
    /// Set to stop the reading when the view closes.
    stop: Arc<AtomicBool>,
    _load: Task<()>,
    theme: CommandPaletteTheme,
    scroll: ScrollHandle,
}

impl UsageView {
    fn new(roots: Roots, theme: CommandPaletteTheme, cx: &mut Context<Self>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let load = {
            let stop = Arc::clone(&stop);
            cx.spawn(async move |this, cx| {
                let read = cx
                    .background_spawn(async move { usage::read(&roots, LIMITS, &stop) })
                    .await;
                let Some(read) = read else { return };
                let _ = this.update(cx, |this, cx| {
                    this.days = usage::days(&read.conversations, this.utc_offset);
                    this.usage = Some(read);
                    cx.notify();
                });
            })
        };
        let now_ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            });
        Self {
            usage: None,
            days: Vec::new(),
            utc_offset: crate::progress_board::utc_offset(),
            now_ms,
            focus: cx.focus_handle(),
            stop,
            _load: load,
            theme,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn is_loading(&self) -> bool {
        self.usage.is_none()
    }

    /// The limits of Codex, by name.
    pub fn limits_shown(&self) -> Vec<ShownLimit> {
        let Some(usage) = &self.usage else {
            return Vec::new();
        };
        usage
            .limits
            .iter()
            .map(|limit| {
                let windows: Vec<_> = [&limit.primary, &limit.secondary]
                    .into_iter()
                    .flatten()
                    .collect();
                let used = windows
                    .iter()
                    .map(|w| format!("{} {}", window_name(w), percent(w.used_percent)))
                    .collect::<Vec<_>>()
                    .join(" · ");
                let mut note = format!(
                    "{} の記録です。",
                    shown_time(limit.recorded_ms, self.utc_offset)
                );
                for window in &windows {
                    let Some(at) = window.resets_at_ms else {
                        continue;
                    };
                    let at = shown_time(at, self.utc_offset);
                    let name = window_label(window);
                    if window.has_reset(self.now_ms) {
                        note.push_str(&format!("{name}は、リセットの時刻 {at} を過ぎています。"));
                    } else {
                        note.push_str(&format!("{name}は {at} にリセットされます。"));
                    }
                }
                ShownLimit {
                    name: format!("Codex {}", limit.name),
                    used,
                    note,
                }
            })
            .collect()
    }

    /// The tokens of each day and agent, the newest day first.
    pub fn days_shown(&self) -> Vec<ShownUsage> {
        self.days
            .iter()
            .map(|day| ShownUsage {
                id: String::new(),
                when: format!("{} · 会話 {} 件", day.day, day.conversations),
                agent: agent_name(day.agent).to_owned(),
                tokens: thousands(day.tokens.total()),
                detail: detail(&day.tokens),
                cost: day.cost_usd.map(dollars),
                note: day
                    .partial
                    .then(|| "一部だけを読んだ記録を含みます".to_owned()),
            })
            .collect()
    }

    /// The tokens of each conversation, the newest first.
    pub fn conversations_shown(&self) -> Vec<ShownUsage> {
        let Some(usage) = &self.usage else {
            return Vec::new();
        };
        usage
            .conversations
            .iter()
            .map(|c: &ConversationUsage| ShownUsage {
                id: c.conversation.id().to_owned(),
                when: shown_time(c.last_ms, self.utc_offset),
                agent: agent_name(c.conversation.agent).to_owned(),
                tokens: thousands(c.tokens.total()),
                detail: detail(&c.tokens),
                cost: c.cost_usd.map(dollars),
                note: c.partial.then(|| "記録の一部だけを読みました".to_owned()),
            })
            .collect()
    }

    /// The sentences about what was read and what cannot be shown.
    pub fn notes(&self) -> Vec<String> {
        let Some(usage) = &self.usage else {
            return vec!["使用量の記録を読んでいます…".to_owned()];
        };
        let mut notes = Vec::new();
        if usage.conversations.is_empty() && usage.limits.is_empty() {
            notes.push(
                "Claude Code と Codex の使用量の記録がありません。\
                 記録は Claude Code の projects フォルダーと Codex の sessions フォルダーから読みます。"
                    .to_owned(),
            );
        }
        if usage.left_out > 0 {
            notes.push(format!(
                "新しい順に {} 件の記録を読みました。それより古い {} 件は読んでいません。",
                LIMITS.max_files, usage.left_out
            ));
        }
        if usage.cut > 0 {
            notes.push(format!(
                "{} 件の記録は大きすぎるので、一部だけを読みました。その会話の数は少なめに出ているかもしれません。",
                usage.cut
            ));
        }
        if usage.unreadable > 0 {
            notes.push(format!("{} 件の記録を読めませんでした。", usage.unreadable));
        }
        if !usage.conversations.is_empty() {
            notes.push(
                "日ごとの数は、会話の記録が最後に書かれた日にまとめています。金額は Claude Code が記録に書いた値で、Codex の記録には金額がありません。"
                    .to_owned(),
            );
        }
        notes.push("Claude Code の記録には残りの枠が書かれていないので、出せません。".to_owned());
        notes.push("Antigravity は記録の形が分からないので、使用量を出せません。".to_owned());
        notes
    }

    fn close(&mut self, _: &CloseUsage, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        cx.emit(UsageEvent::Dismissed);
    }

    fn heading(&self, text: &'static str) -> impl IntoElement {
        div()
            .px_3()
            .pt(px(10.))
            .pb(px(4.))
            .text_size(px(crate::theme::small_text(self.theme.font_size)))
            .text_color(hsla(self.theme.secondary_text))
            .child(text)
    }

    fn row(&self, left: String, right: String, below: String, note: Option<String>) -> AnyElement {
        let theme = &self.theme;
        div()
            .flex()
            .flex_col()
            .px_3()
            .py(px(4.))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(px(12.))
                    .child(div().truncate().child(left))
                    .child(div().flex_none().child(right)),
            )
            .child(
                div()
                    .text_size(px(crate::theme::small_text(theme.font_size)))
                    .text_color(hsla(theme.secondary_text))
                    .child(below),
            )
            .children(note.map(|note| {
                div()
                    .text_size(px(crate::theme::small_text(theme.font_size)))
                    .text_color(hsla(theme.error))
                    .child(note)
            }))
            .into_any_element()
    }

    fn usage_row(&self, shown: ShownUsage) -> AnyElement {
        let mut left = format!("{}  {}", shown.when, shown.agent);
        if let Some(short) = shown.id.get(..8) {
            left.push_str(&format!("  {short}"));
        }
        let right = match &shown.cost {
            Some(cost) => format!("{} tokens · {cost}", shown.tokens),
            None => format!("{} tokens", shown.tokens),
        };
        self.row(left, right, shown.detail, shown.note)
    }
}

/// What the view tells the window.
pub enum UsageEvent {
    Dismissed,
}

impl gpui::EventEmitter<UsageEvent> for UsageView {}

impl Render for UsageView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme.clone();
        let limits: Vec<_> = self
            .limits_shown()
            .into_iter()
            .map(|limit| self.row(limit.name, limit.used, limit.note, None))
            .collect();
        let days: Vec<_> = self
            .days_shown()
            .into_iter()
            .map(|day| self.usage_row(day))
            .collect();
        let conversations: Vec<_> = self
            .conversations_shown()
            .into_iter()
            .map(|c| self.usage_row(c))
            .collect();
        let notes = self.notes().into_iter().map(|note| {
            div()
                .px_3()
                .py(px(2.))
                .text_size(px(crate::theme::small_text(theme.font_size)))
                .text_color(hsla(theme.secondary_text))
                .child(note)
        });
        div()
            .id("usage")
            .debug_selector(|| "usage".into())
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::close))
            .occlude()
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
                    .id("usage-list")
                    .flex()
                    .flex_col()
                    .py_1()
                    .max_h(px(MAX_HEIGHT))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .when(!limits.is_empty(), |list| {
                        list.child(self.heading("Limits")).children(limits)
                    })
                    .when(!days.is_empty(), |list| {
                        list.child(self.heading("Days")).children(days)
                    })
                    .when(!conversations.is_empty(), |list| {
                        list.child(self.heading("Conversations"))
                            .children(conversations)
                    })
                    .child(div().py(px(6.)).children(notes)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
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
                    .children(crate::design::kbd_group(
                        "Esc",
                        theme.input_background,
                        theme.border,
                        theme.secondary_text,
                        theme.font_size,
                    ))
                    .child("Close"),
            )
    }
}

/// The view while it is open in a window.
pub(crate) struct OpenUsage {
    view: Entity<UsageView>,
    _subscriptions: [Subscription; 2],
}

impl BentermWindow {
    /// The view of the usage, while it is open.
    pub fn usage(&self) -> Option<Entity<UsageView>> {
        self.usage.as_ref().map(|open| open.view.clone())
    }

    /// Opens the view and gives it the keyboard, or closes it if it is
    /// open.
    pub(crate) fn toggle_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.usage.is_some() {
            self.close_usage(window, cx);
            return;
        }
        self.close_command_palette(None, window, cx);
        self.close_pane_search(window, cx);
        let roots = Roots {
            claude: self.transcript_roots.claude.clone(),
            codex: self.transcript_roots.codex.clone(),
        };
        let theme = self.settings.theme().command_palette.clone();
        let view = cx.new(|cx| UsageView::new(roots, theme, cx));
        let events = cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
            UsageEvent::Dismissed => this.close_usage(window, cx),
        });
        let focus = view.read(cx).focus.clone();
        let shown = view.entity_id();
        // The keyboard went somewhere else; the view goes away.
        let blur = cx.on_blur(&focus, window, move |this, _, cx| {
            if let Some(open) = this.usage.take_if(|open| open.view.entity_id() == shown) {
                open.view.read(cx).stop.store(true, Ordering::Relaxed);
                cx.notify();
            }
        });
        self.usage = Some(OpenUsage {
            view,
            _subscriptions: [events, blur],
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Closes the view and gives the keyboard back to the focused pane,
    /// or to the peek it was opened over.
    fn close_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.usage.take() else {
            return;
        };
        open.view.read(cx).stop.store(true, Ordering::Relaxed);
        if !self.focus_peek(window, cx) {
            self.focus_selected(window, cx);
        }
        cx.notify();
    }

    /// The view floating over the top of the window, while it is open.
    pub(crate) fn usage_overlay(&self) -> Option<impl IntoElement + use<>> {
        let terminal_bg = self.settings.theme().terminal.background;
        self.usage.as_ref().map(|open| {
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
