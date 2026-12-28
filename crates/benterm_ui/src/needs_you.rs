//! The Needs You list: what waits for the user's decision, in one place.
//! The button Needs You of the Bots part of the sidebar opens it, as
//! does the command palette.
//!
//! It has the questions bots asked with `bot.ask`, which
//! `benterm_task::BotAsks` keeps beside the session file, so they are
//! still there after a restart; and the bots whose terminals wait for a
//! permission or an answer now, which are not kept. The row of each bot
//! in the sidebar counts both.
//!
//! The user answers each question with one of its choices or in their
//! own words, which go in place of the choice. The answers go to the
//! bot's terminal while it runs and takes text, or else wait for it and
//! go in its first message when it next starts. The bot wrote the
//! questions, so they are shown as text and nothing in them is a link.
//!
//! It also has the work bots asked for with `bot.work`: each that waits
//! for the user's approval, with Approve and Decline; each held back by a
//! limit, with why; and each cut off when the app last closed, until the
//! user dismisses it. Stop All Work at its top stops every worker of the
//! bots, and Resume starts work again.
//!
//! Escape closes the list and gives the keyboard back to where it was.

use std::collections::HashMap;

use benterm_agent::{AgentState, WaitReason};
use benterm_ipc::{ApiError, AskTaken, AskUser, ErrorCode};
use benterm_layout::PaneId;
use benterm_task::{BotAsk, BotAskError, BotAsks, BotQuestion, BotWork, bot_answers_line};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, KeyBinding, MouseButton, ParentElement, ScrollHandle, StatefulInteractiveElement,
    Styled, Subscription, Window, actions, div, px,
};

use crate::BentermWindow;
use crate::name_editor::{NameEditor, NameEditorEvent};
use crate::session_list::Unsent;
use crate::terminal_view::hsla;
use crate::theme::{RADIUS_CARD, RADIUS_CONTROL, small_text};

actions!(
    bot,
    [
        /// Opens the list of what waits for the user: the questions of
        /// the bots, and the bots that wait in their terminals.
        OpenNeedsYou,
    ]
);

actions!(needs_you, [CloseNeedsYou]);

const KEY_CONTEXT: &str = "NeedsYou";
const WIDTH: f32 = 560.;
/// How far below the top of the window the list floats, and how far
/// above the bottom it ends at the most.
const TOP: f32 = 48.;
const PADDING: f32 = 16.;

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", CloseNeedsYou, Some(KEY_CONTEXT))]);
}

/// One row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NeedsYou {
    /// A question a bot asked, not answered yet.
    Question(BotAsk),
    /// A work a bot asked for, which waits for the user's approval.
    Approval(BotWork),
    /// An approved work that a limit holds back, with why.
    Queued(BotWork),
    /// A work cut off when the app last closed, which the user has not
    /// dismissed.
    Interrupted(BotWork),
    /// The terminal of the bot `bot`, in `pane`, waits for the user.
    Waiting {
        bot: String,
        pane: PaneId,
        reason: WaitReason,
    },
}

/// What the user has chosen and written for an ask, until it is sent.
struct Draft {
    /// The choice of each question, by its place.
    choices: Vec<Option<usize>>,
    /// The field of each question for an answer in the user's own words.
    replies: Vec<Entity<NameEditor>>,
    _subscriptions: Vec<Subscription>,
}

/// The list while it is open.
pub(crate) struct OpenList {
    focus: FocusHandle,
    /// What had the keyboard when the list opened.
    back: Option<FocusHandle>,
    drafts: HashMap<u64, Draft>,
    /// Why the answers of an ask did not go, by the ask's number.
    notes: HashMap<u64, String>,
    /// Why an approval or a decline did not go, by the work's number.
    work_notes: HashMap<u64, String>,
    scroll: ScrollHandle,
}

/// The questions of the bots, as the file held them when last read, and
/// the list while it is open.
#[derive(Default)]
pub(crate) struct NeedsYouState {
    store: BotAsks,
    /// The asks without an answer, oldest first.
    asks: Vec<BotAsk>,
    /// Why the file could not be read.
    notice: Option<String>,
    open: Option<OpenList>,
}

impl NeedsYouState {
    pub(crate) fn new(store: BotAsks) -> Self {
        let mut state = Self {
            store,
            ..Self::default()
        };
        state.read();
        state
    }

    /// How many asks of the bot named `bot` wait for an answer.
    pub(crate) fn unanswered(&self, bot: &str) -> usize {
        self.asks.iter().filter(|ask| ask.bot == bot).count()
    }

    pub(crate) fn store(&self) -> &BotAsks {
        &self.store
    }

    pub(crate) fn read(&mut self) {
        match self.store.asks() {
            Ok(asks) => {
                self.asks = asks
                    .into_iter()
                    .filter(|ask| ask.answers.is_none())
                    .collect();
                self.notice = None;
            }
            Err(error) => {
                self.notice = Some(format!("判断待ちの記録を読めませんでした（{error}）。"));
            }
        }
    }
}

/// How the list names what a terminal waits for: the state's name.
fn reason_name(reason: WaitReason) -> &'static str {
    match reason {
        WaitReason::Permission => "Waiting: Permission",
        WaitReason::Trust => "Waiting: Trust",
        WaitReason::Question => "Waiting: Question",
        WaitReason::Choice => "Waiting: Choice",
    }
}

/// Why the answers did not go to the bot that runs, and what to do.
fn unsent_text(unsent: Unsent) -> String {
    match unsent {
        Unsent::Working => {
            "Bot は作業中で、入力を読んでいません。止まってから、もう一度送ってください。"
        }
        Unsent::Asking => {
            "Bot は端末で確認を待っています。先に Bot の端末で答えてから、もう一度送ってください。"
        }
        Unsent::Unknown => {
            "Bot が何をしているか分かりません。Bot の端末を開いて確かめてから、もう一度送ってください。"
        }
        Unsent::Full => "Bot が入力を読んでいません。少し待ってから、もう一度送ってください。",
        Unsent::Empty | Unsent::Gone | Unsent::Exited => "答えを送れませんでした。",
    }
    .to_owned()
}

/// Why a bot's ask was not taken, for the bot.
fn refused(error: BotAskError) -> ApiError {
    let code = match error {
        BotAskError::Failed(_) => ErrorCode::Failed,
        _ => ErrorCode::InvalidParams,
    };
    ApiError::new(code, error.to_string())
}

impl BentermWindow {
    /// `bot.ask`: keeps the questions of the bot whose agent runs in the
    /// pane of the request. Any other pane is refused.
    pub(crate) fn ask_user(
        &mut self,
        request: AskUser,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<AskTaken, ApiError> {
        let pane = request.pane.get();
        let bot = self
            .bots()
            .iter()
            .map(|bot| bot.name.clone())
            .find(|name| self.bot_agent(name).is_some_and(|at| at.get() == pane))
            .or_else(|| self.looking_bot_in(pane))
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::Forbidden,
                    format!("pane {pane} is not the pane of a bot; only a bot asks the user"),
                )
            })?;
        if self.bot_is_stopped(&bot) {
            return Err(ApiError::new(
                ErrorCode::Forbidden,
                format!(
                    "the user has stopped the bot {bot}; it asks the user nothing until they \
                     resume it"
                ),
            ));
        }
        let questions = request
            .questions
            .into_iter()
            .map(|asked| BotQuestion {
                text: asked.question,
                options: asked.options,
            })
            .collect();
        let id = self.needs_you.store.ask(&bot, questions).map_err(refused)?;
        self.needs_you.read();
        self.sync_needs_you_drafts(window, cx);
        cx.notify();
        Ok(AskTaken { id })
    }

    /// What waits for the user: the questions of the bots, oldest first,
    /// then the bots whose terminals wait.
    pub fn needs_you(&self, cx: &App) -> Vec<NeedsYou> {
        let mut rows: Vec<NeedsYou> = self
            .needs_you
            .asks
            .iter()
            .cloned()
            .map(NeedsYou::Question)
            .collect();
        let work = &self.bot_work;
        rows.extend(work.approvals().cloned().map(NeedsYou::Approval));
        rows.extend(work.held().cloned().map(NeedsYou::Queued));
        rows.extend(work.interrupted().cloned().map(NeedsYou::Interrupted));
        for bot in self.bots() {
            let Some(pane) = self.bot_agent(&bot.name) else {
                continue;
            };
            let Some(view) = self.terminal_with_id(pane, cx) else {
                continue;
            };
            if let AgentState::Waiting(reason) = view.read(cx).agent_status().state {
                rows.push(NeedsYou::Waiting {
                    bot: bot.name.clone(),
                    pane,
                    reason,
                });
            }
        }
        rows
    }

    /// How many rows of the list are of the bot named `name`.
    pub fn bot_needs_you_count(&self, name: &str, cx: &App) -> usize {
        self.needs_you(cx)
            .iter()
            .filter(|row| match row {
                NeedsYou::Question(ask) => ask.bot == name,
                NeedsYou::Approval(work) | NeedsYou::Queued(work) | NeedsYou::Interrupted(work) => {
                    work.bot == name
                }
                NeedsYou::Waiting { bot, .. } => bot == name,
            })
            .count()
    }

    /// Whether the list is open.
    pub fn needs_you_is_open(&self) -> bool {
        self.needs_you.open.is_some()
    }

    /// Why the answers of the question at `row` of the list did not go,
    /// while the list says it.
    pub fn needs_you_note(&self, row: usize) -> Option<String> {
        let open = self.needs_you.open.as_ref()?;
        let ask = self.needs_you.asks.get(row)?;
        open.notes.get(&ask.id).cloned()
    }

    /// Opens the list, which takes the keyboard.
    pub fn open_needs_you(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.needs_you.read();
        self.bot_work.read();
        if self.needs_you.open.is_none() {
            let focus = cx.focus_handle();
            self.needs_you.open = Some(OpenList {
                focus,
                back: window.focused(cx),
                drafts: HashMap::new(),
                notes: HashMap::new(),
                work_notes: HashMap::new(),
                scroll: ScrollHandle::new(),
            });
        }
        self.sync_needs_you_drafts(window, cx);
        if let Some(open) = &self.needs_you.open {
            window.focus(&open.focus, cx);
        }
        cx.notify();
    }

    /// Closes the list, and gives the keyboard back to where it was.
    pub fn close_needs_you(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.needs_you.open.take() else {
            return;
        };
        match open.back {
            Some(back) => window.focus(&back, cx),
            None => self.focus_selected(window, cx),
        }
        cx.notify();
    }

    /// Gives each ask of the open list a draft, and drops the drafts of
    /// the asks that are gone.
    fn sync_needs_you_drafts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.needs_you.open else {
            return;
        };
        let theme = self.settings.theme().sidebar.clone();
        let new: Vec<(u64, usize)> = self
            .needs_you
            .asks
            .iter()
            .filter(|ask| !open.drafts.contains_key(&ask.id))
            .map(|ask| (ask.id, ask.questions.len()))
            .collect();
        let mut drafts = Vec::new();
        for (id, questions) in new {
            let mut replies = Vec::new();
            let mut subscriptions = Vec::new();
            for _ in 0..questions {
                let theme = theme.clone();
                let reply = cx.new(|cx| NameEditor::new("", theme, cx).without_underline());
                subscriptions.push(cx.subscribe_in(
                    &reply,
                    window,
                    move |this, _, event, window, cx| match event {
                        NameEditorEvent::Confirmed(_) => this.send_needs_you(id, window, cx),
                        NameEditorEvent::Cancelled => this.close_needs_you(window, cx),
                    },
                ));
                subscriptions.push(cx.observe(&reply, |_, _, cx| cx.notify()));
                replies.push(reply);
            }
            drafts.push((
                id,
                Draft {
                    choices: vec![None; questions],
                    replies,
                    _subscriptions: subscriptions,
                },
            ));
        }
        let asks: Vec<u64> = self.needs_you.asks.iter().map(|ask| ask.id).collect();
        if let Some(open) = &mut self.needs_you.open {
            open.drafts.extend(drafts);
            open.drafts.retain(|id, _| asks.contains(id));
            open.notes.retain(|id, _| asks.contains(id));
        }
    }

    fn choose_needs_you(
        &mut self,
        id: u64,
        question: usize,
        option: usize,
        cx: &mut Context<Self>,
    ) {
        if let Some(open) = &mut self.needs_you.open {
            if let Some(choice) = open
                .drafts
                .get_mut(&id)
                .and_then(|draft| draft.choices.get_mut(question))
            {
                *choice = Some(option);
            }
            open.notes.remove(&id);
            cx.notify();
        }
    }

    /// Sends the answers of the ask `id`, as the list has them: for each
    /// question what is written in its field, or else its choice. While a
    /// question has neither nothing goes, and the list names it.
    fn send_needs_you(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.needs_you.asks.iter().find(|ask| ask.id == id).cloned() else {
            return;
        };
        let Some(draft) = self.needs_you.open.as_ref().and_then(|o| o.drafts.get(&id)) else {
            return;
        };
        let mut answers = Vec::new();
        let mut unanswered = Vec::new();
        for (at, question) in ask.questions.iter().enumerate() {
            let written = draft
                .replies
                .get(at)
                .map(|reply| reply.read(cx).text().trim().to_owned())
                .filter(|text| !text.is_empty());
            let chosen = draft
                .choices
                .get(at)
                .copied()
                .flatten()
                .and_then(|option| question.options.get(option).cloned());
            match written.or(chosen) {
                Some(answer) => answers.push(answer),
                None => unanswered.push(format!("「{}」", question.text.trim())),
            }
        }
        let result = if unanswered.is_empty() {
            self.answer_bot_ask(id, answers, cx)
        } else {
            Err(format!(
                "{}に答えてください。選択肢を選ぶか、答えを書いてください。",
                unanswered.join("、")
            ))
        };
        match result {
            Ok(()) => {
                self.sync_needs_you_drafts(window, cx);
                if let Some(open) = &self.needs_you.open {
                    window.focus(&open.focus, cx);
                }
            }
            Err(note) => {
                if let Some(open) = &mut self.needs_you.open {
                    open.notes.insert(id, note);
                }
            }
        }
        cx.notify();
    }

    /// Answers the ask `id` with `answers`, one for each question. The
    /// bot is given them in its terminal if it runs; otherwise they are
    /// kept for its next first message. Why they did not go is returned.
    pub fn answer_bot_ask(
        &mut self,
        id: u64,
        answers: Vec<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(ask) = self.needs_you.asks.iter().find(|ask| ask.id == id).cloned() else {
            return Err("この質問はもうありません。".to_owned());
        };
        if answers.len() != ask.questions.len() || answers.iter().any(|a| a.trim().is_empty()) {
            return Err("すべての質問に答えてください。".to_owned());
        }
        let mut answered = ask.clone();
        answered.answers = Some(answers.clone());
        let given = match self.bot_agent(&ask.bot) {
            Some(pane) => match self.reply_to_session(pane, &bot_answers_line(&answered), cx) {
                Ok(()) => true,
                // The bot is gone: it is given them when it next starts.
                Err(Unsent::Gone | Unsent::Exited) => false,
                Err(unsent) => return Err(unsent_text(unsent)),
            },
            None => false,
        };
        let failed =
            |error: &dyn std::fmt::Display| format!("答えを保存できませんでした（{error}）。");
        let kept = self.needs_you.store.answer(id, answers);
        if given {
            // Given already, whether or not it could be written down.
            self.needs_you
                .store
                .given(&[id])
                .map_err(|error| failed(&error))?;
        } else {
            kept.map_err(|error| failed(&error))?;
        }
        self.needs_you.read();
        cx.notify();
        Ok(())
    }

    /// The list floating over the pane area, while it is open.
    pub(crate) fn needs_you_overlay(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.needs_you.open.as_ref()?;
        let theme = self.settings.theme();
        let colors = &theme.sidebar;
        let room = (window.viewport_size().height - px(2. * TOP)).max(px(120.));
        let rows = self.needs_you(cx);
        let mut body: Vec<AnyElement> = Vec::new();
        if let Some(notice) = &self.needs_you.notice {
            body.push(
                div()
                    .debug_selector(|| "needs-you-notice".into())
                    .text_color(hsla(colors.session_waiting))
                    .child(notice.clone())
                    .into_any_element(),
            );
        }
        if self.bot_work.is_stopped() {
            body.push(
                div()
                    .debug_selector(|| "needs-you-stopped".into())
                    .text_color(hsla(colors.session_waiting))
                    .child(
                        "Bot の作業を全部止めています。作業者は起動せず、Bot の新しい依頼も受け付けません。再開するときは Resume を押してください。",
                    )
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            body.push(
                div()
                    .debug_selector(|| "needs-you-empty".into())
                    .text_color(hsla(colors.item_secondary_text))
                    .child(
                        "判断待ちはありません。Bot が benterm bot ask で質問を出したとき、benterm bot work で作業者を頼んだとき、Bot の端末が確認を待っているときに、ここに出ます。",
                    )
                    .into_any_element(),
            );
            // With the shelf, its buttons are said too.
            let shelf = self.shelf_shown();
            if shelf {
                body.push(
                    div()
                        .debug_selector(|| "needs-you-shelf-note".into())
                        .text_color(hsla(colors.item_secondary_text))
                        .child(crate::crew_shelf::SHELF_NEEDS_YOU_NOTE)
                        .into_any_element(),
                );
            }
            let hint = crate::hints::hint_line(
                benterm_layout::Hint::Bots,
                if shelf {
                    crate::crew_shelf::SHELF_BOTS_HINT
                } else {
                    "Bot は、決まった時刻や間隔で同じ頼みごとを流します。コマンドパレットの Bot: New Bot で作れます。"
                },
                &crate::hints::HintColors {
                    text: colors.item_text,
                    muted: colors.item_secondary_text,
                    border: colors.border,
                    font_size: colors.font_size,
                },
                cx,
            );
            body.extend(hint.map(|hint| {
                if shelf {
                    div()
                        .debug_selector(|| "hint-bots-shelf".into())
                        .child(hint)
                        .into_any_element()
                } else {
                    hint
                }
            }));
        }
        if let Some(notice) = self.bot_work.notice() {
            body.push(
                div()
                    .debug_selector(|| "needs-you-work-notice".into())
                    .text_color(hsla(colors.session_waiting))
                    .child(notice.to_owned())
                    .into_any_element(),
            );
        }
        let mut question_row = 0;
        let mut wait_row = 0;
        let mut approval_row = 0;
        let mut queued_row = 0;
        let mut interrupted_row = 0;
        for row in &rows {
            match row {
                NeedsYou::Question(ask) => {
                    body.push(self.ask_box(open, question_row, ask, cx));
                    question_row += 1;
                }
                NeedsYou::Approval(work) => {
                    body.push(self.approval_box(open, approval_row, work, cx));
                    approval_row += 1;
                }
                NeedsYou::Queued(work) => {
                    body.push(self.queued_box(queued_row, work));
                    queued_row += 1;
                }
                NeedsYou::Interrupted(work) => {
                    body.push(self.interrupted_box(interrupted_row, work, cx));
                    interrupted_row += 1;
                }
                NeedsYou::Waiting { bot, reason, .. } => {
                    body.push(self.wait_box(wait_row, bot, *reason, cx));
                    wait_row += 1;
                }
            }
        }
        let close = div()
            .id("needs-you-close")
            .debug_selector(|| "needs-you-close".into())
            .px(px(8.))
            .py(px(2.))
            .rounded(px(RADIUS_CONTROL))
            .text_size(px(small_text(colors.font_size)))
            .text_color(hsla(colors.item_secondary_text))
            .cursor_pointer()
            .hover(|button| button.bg(hsla(colors.item_hover_background)))
            .child("Close")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_needs_you(window, cx)
                }),
            );
        let panel = div()
            .id("needs-you")
            .debug_selector(|| "needs-you".into())
            .key_context(KEY_CONTEXT)
            .track_focus(&open.focus)
            .on_action(
                cx.listener(|this, _: &CloseNeedsYou, window, cx| this.close_needs_you(window, cx)),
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
                            .child(format!("Needs You ({})", rows.len())),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(self.stop_control(cx))
                            .child(close),
                    ),
            )
            .child(
                div()
                    .id("needs-you-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&open.scroll)
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .p(px(PADDING))
                    .children(body),
            )
            .child(
                div()
                    .px(px(PADDING))
                    .py(px(8.))
                    .border_t_1()
                    .border_color(hsla(colors.border))
                    .text_size(px(small_text(colors.font_size)))
                    .text_color(hsla(colors.item_secondary_text))
                    .child("Esc で閉じる"),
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

    /// An ask of a bot at `row` of the questions: each question with its
    /// choices and a field for the user's own words, then the button
    /// that sends the answers.
    fn ask_box(
        &self,
        open: &OpenList,
        row: usize,
        ask: &BotAsk,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = &self.settings.theme().sidebar;
        let accent = colors.item_active_indicator;
        let draft = open.drafts.get(&ask.id);
        let id = ask.id;
        let questions = ask.questions.iter().enumerate().map(|(at, question)| {
            let chosen = draft.and_then(|draft| draft.choices.get(at).copied().flatten());
            let options = question.options.iter().enumerate().map(|(option, text)| {
                let selected = chosen == Some(option);
                div()
                    .id(("needs-you-option", row * 100 + at * 10 + option))
                    .debug_selector(move || format!("needs-you-option-{row}-{at}-{option}"))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(RADIUS_CONTROL))
                    .border_1()
                    .border_color(if selected {
                        hsla(accent)
                    } else {
                        crate::design::subtle_border(colors.border, colors.field_background)
                    })
                    .when(selected, |card| {
                        card.bg(crate::design::with_alpha(accent, 0.11))
                    })
                    .cursor_pointer()
                    .hover(|card| card.border_color(hsla(accent)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.choose_needs_you(id, at, option, cx)
                        }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .size(px(10.))
                            .rounded_full()
                            .border_1()
                            .border_color(if selected {
                                hsla(accent)
                            } else {
                                hsla(colors.item_secondary_text)
                            })
                            .when(selected, |dot| dot.bg(hsla(accent))),
                    )
                    // The bot's words, as text.
                    .child(div().min_w_0().child(text.clone()))
            });
            let field = draft.and_then(|draft| draft.replies.get(at)).map(|reply| {
                let focus = reply.read(cx).focus_handle().clone();
                div()
                    .id(("needs-you-reply", row * 10 + at))
                    .debug_selector(move || format!("needs-you-reply-{row}-{at}"))
                    .flex()
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(RADIUS_CONTROL))
                    .border_1()
                    .border_color(hsla(colors.border))
                    .bg(hsla(colors.field_background))
                    .cursor_text()
                    .child(reply.clone())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |_, _, window, cx| {
                            cx.stop_propagation();
                            window.focus(&focus, cx);
                        }),
                    )
            });
            let what = if question.options.is_empty() {
                "答えを書いてください。"
            } else {
                "自分の言葉で答える（書くと、選んだ選択肢の代わりにこれを送ります）"
            };
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(question.text.clone()),
                )
                .children(options)
                .child(
                    div()
                        .text_size(px(small_text(colors.font_size)))
                        .text_color(hsla(colors.item_secondary_text))
                        .child(what),
                )
                .children(field)
        });
        let note = open.notes.get(&id).map(|note| {
            div()
                .debug_selector(move || format!("needs-you-note-{row}"))
                .flex_1()
                .min_w_0()
                .text_color(hsla(colors.session_waiting))
                .child(note.clone())
        });
        let send = div()
            .id(("needs-you-send", row))
            .debug_selector(move || format!("needs-you-send-{row}"))
            .flex_none()
            .px(px(10.))
            .py(px(3.))
            .rounded(px(RADIUS_CONTROL))
            .bg(hsla(accent))
            .text_color(hsla(colors.workspace_icon_text))
            .text_size(px(small_text(colors.font_size)))
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .child("Send")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.send_needs_you(id, window, cx)
                }),
            );
        div()
            .id(("needs-you-ask", row))
            .debug_selector(move || format!("needs-you-ask-{row}"))
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(10.))
            .rounded(px(RADIUS_CONTROL))
            .bg(hsla(colors.field_background))
            .border_1()
            .border_color(hsla(colors.border))
            .child(self.bot_head(&ask.bot, format!("{} · Question", ask.bot)))
            .children(questions)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .children(note)
                    .child(send),
            )
            .into_any_element()
    }

    /// A bot at `row` of the waiting bots, whose terminal waits, with the
    /// button that opens it.
    fn wait_box(
        &self,
        row: usize,
        bot: &str,
        reason: WaitReason,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = &self.settings.theme().sidebar;
        let name = bot.to_owned();
        let open = div()
            .id(("needs-you-open", row))
            .debug_selector(move || format!("needs-you-open-{row}"))
            .flex_none()
            .px(px(10.))
            .py(px(3.))
            .rounded(px(RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(colors.border))
            .text_size(px(small_text(colors.font_size)))
            .cursor_pointer()
            .hover(|button| button.bg(hsla(colors.item_hover_background)))
            .child("Open")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.needs_you.open = None;
                    this.open_bot(&name, window, cx)
                }),
            );
        div()
            .id(("needs-you-wait", row))
            .debug_selector(move || format!("needs-you-wait-{row}"))
            .flex()
            .items_center()
            .gap(px(8.))
            .p(px(10.))
            .rounded(px(RADIUS_CONTROL))
            .bg(hsla(colors.field_background))
            .border_1()
            .border_color(hsla(colors.border))
            .child(self.bot_picture(bot))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(small_text(colors.font_size)))
                            .text_color(hsla(colors.item_secondary_text))
                            .child(format!("{bot} · {}", reason_name(reason))),
                    )
                    .child("Bot の端末が確認を待っています。端末を開いて答えてください。"),
            )
            .child(open)
            .into_any_element()
    }

    /// The picture of the character of the bot named `bot`.
    fn bot_picture(&self, bot: &str) -> gpui::Div {
        let character = self.bot_character(bot);
        let selector = format!("needs-you-character-{bot}-{}", character.name());
        crate::character::picture(character, crate::character::SIDE)
            .debug_selector(move || selector.clone())
    }

    /// The head of a box of the bot named `bot`: the picture of its
    /// character, then `text`, which has its name.
    fn bot_head(&self, bot: &str, text: String) -> AnyElement {
        let colors = &self.settings.theme().sidebar;
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(self.bot_picture(bot))
            .child(
                div()
                    .min_w_0()
                    .text_size(px(small_text(colors.font_size)))
                    .text_color(hsla(colors.item_secondary_text))
                    .child(text),
            )
            .into_any_element()
    }

    /// Stop All Work, or Resume while all work is stopped.
    fn stop_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = &self.settings.theme().sidebar;
        let stopped = self.bot_work.is_stopped();
        let (selector, label) = if stopped {
            ("needs-you-resume", "Resume")
        } else {
            ("needs-you-stop", "Stop All Work")
        };
        div()
            .id(selector)
            .debug_selector(move || selector.into())
            .px(px(8.))
            .py(px(2.))
            .rounded(px(RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(colors.border))
            .text_size(px(small_text(colors.font_size)))
            .cursor_pointer()
            .hover(|button| button.bg(hsla(colors.item_hover_background)))
            .child(label)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    if stopped {
                        this.resume_bot_work(window, cx);
                    } else {
                        this.stop_bot_work(window, cx);
                    }
                }),
            )
            .into_any_element()
    }

    /// The head of the box of a work: its bot and state, its repository
    /// and issue, and the request as the bot wrote it, as text.
    fn work_head(&self, work: &BotWork) -> Vec<AnyElement> {
        let colors = &self.settings.theme().sidebar;
        let issue = work
            .issue
            .map(|issue| format!(" · #{issue}"))
            .unwrap_or_default();
        vec![
            self.bot_head(&work.bot, format!("{} · {}", work.bot, work.state.name())),
            div()
                .text_size(px(small_text(colors.font_size)))
                .text_color(hsla(colors.item_secondary_text))
                .child(format!("{}{issue}", work.repository.display()))
                .into_any_element(),
            div()
                .min_w_0()
                .child(work.request.clone())
                .into_any_element(),
        ]
    }

    fn work_box(&self, id: (&'static str, usize), selector: String) -> gpui::Stateful<gpui::Div> {
        let colors = &self.settings.theme().sidebar;
        div()
            .id(id)
            .debug_selector(move || selector.clone())
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(10.))
            .rounded(px(RADIUS_CONTROL))
            .bg(hsla(colors.field_background))
            .border_1()
            .border_color(hsla(colors.border))
    }

    /// A work at `row` of those that wait for approval, with Approve and
    /// Decline.
    fn approval_box(
        &self,
        open: &OpenList,
        row: usize,
        work: &BotWork,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = &self.settings.theme().sidebar;
        let accent = colors.item_active_indicator;
        let id = work.id;
        let approve = div()
            .id(("needs-you-approve", row))
            .debug_selector(move || format!("needs-you-approve-{row}"))
            .flex_none()
            .px(px(10.))
            .py(px(3.))
            .rounded(px(RADIUS_CONTROL))
            .bg(hsla(accent))
            .text_color(hsla(colors.workspace_icon_text))
            .text_size(px(small_text(colors.font_size)))
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .child("Approve")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    let result = this.approve_bot_work(id, window, cx);
                    this.note_work(id, result, cx);
                }),
            );
        let decline = div()
            .id(("needs-you-decline", row))
            .debug_selector(move || format!("needs-you-decline-{row}"))
            .flex_none()
            .px(px(10.))
            .py(px(3.))
            .rounded(px(RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(colors.border))
            .text_size(px(small_text(colors.font_size)))
            .cursor_pointer()
            .hover(|button| button.bg(hsla(colors.item_hover_background)))
            .child("Decline")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    let result = this.decline_bot_work(id, cx);
                    this.note_work(id, result, cx);
                }),
            );
        let note = open.work_notes.get(&id).map(|note| {
            div()
                .flex_1()
                .min_w_0()
                .text_color(hsla(colors.session_waiting))
                .child(note.clone())
        });
        self.work_box(("needs-you-approval", row), format!("needs-you-approval-{row}"))
            .children(self.work_head(work))
            .child(
                div()
                    .text_size(px(small_text(colors.font_size)))
                    .text_color(hsla(colors.item_secondary_text))
                    .child(
                        "Approve を押すと、worktree とブランチを作って作業者を起動します。作業者はマージしません。",
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .children(note)
                    .child(decline)
                    .child(approve),
            )
            .into_any_element()
    }

    /// Keeps why the answer to the work `id` did not go, for the list.
    fn note_work(&mut self, id: u64, result: Result<(), String>, cx: &mut Context<Self>) {
        if let Some(open) = &mut self.needs_you.open {
            match result {
                Ok(()) => {
                    open.work_notes.remove(&id);
                }
                Err(note) => {
                    open.work_notes.insert(id, note);
                }
            }
        }
        cx.notify();
    }

    /// An approved work at `row` of those a limit holds back, with why.
    fn queued_box(&self, row: usize, work: &BotWork) -> AnyElement {
        let colors = &self.settings.theme().sidebar;
        self.work_box(("needs-you-queued", row), format!("needs-you-queued-{row}"))
            .children(self.work_head(work))
            .child(
                div()
                    .text_color(hsla(colors.session_waiting))
                    .child(work.reason.clone().unwrap_or_default()),
            )
            .into_any_element()
    }

    /// A work at `row` of those cut off when the app last closed, with
    /// Dismiss.
    fn interrupted_box(&self, row: usize, work: &BotWork, cx: &mut Context<Self>) -> AnyElement {
        let colors = &self.settings.theme().sidebar;
        let id = work.id;
        let dismiss = div()
            .id(("needs-you-dismiss", row))
            .debug_selector(move || format!("needs-you-dismiss-{row}"))
            .flex_none()
            .px(px(10.))
            .py(px(3.))
            .rounded(px(RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(colors.border))
            .text_size(px(small_text(colors.font_size)))
            .cursor_pointer()
            .hover(|button| button.bg(hsla(colors.item_hover_background)))
            .child("Dismiss")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.dismiss_bot_work(id, cx)
                }),
            );
        self.work_box(
            ("needs-you-interrupted", row),
            format!("needs-you-interrupted-{row}"),
        )
        .children(self.work_head(work))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div().flex_1().min_w_0().child(
                        "Benterm が閉じたので、この作業は中断しました。自動では再開しません。続けるときは、Bot にもう一度頼んでください。",
                    ),
                )
                .child(dismiss),
        )
        .into_any_element()
    }
}
