//! The panel of a checked report: the last report of an agent that its
//! Stop hook let through ([`crate::checked_reports`]), floating over the
//! window. The line under the agent's row of the session list opens it,
//! as does R at that row in the sidebar.
//!
//! The panel reads the report of its pane every time it is drawn, so a
//! new report of the pane takes the place of the old one at once, and the
//! panel closes when its pane does.
//!
//! A cursor goes from choice to choice of the questions with the arrows,
//! Enter chooses the choice at the cursor, and Cmd-Enter sends the
//! answers, as the button at the end of the questions does.
//!
//! Under the questions, or under the conclusion of a report without
//! any, is a field for a reply, which goes in place of the answers when
//! something is written in it. The button at the top shows the diff of
//! the workspace of the report's agent.
//!
//! The answers chosen and the reply written stay when the panel closes,
//! until they are sent or the agent has a new report.
//!
//! The panel takes the keyboard while it is open. Escape closes it and
//! gives the keyboard back to where it was: the row in the sidebar it was
//! opened from, or whatever had it before. When the keyboard goes
//! anywhere else, by a click on a pane or a key that shows another view,
//! the panel goes away and the keyboard stays where it went, as the
//! command palette does.

use benterm_layout::PaneId;
use benterm_report::ReportStatus;
use gpui::AppContext as _;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, FontWeight, Hsla, InteractiveElement,
    IntoElement, KeyBinding, MouseButton, ParentElement, ScrollHandle, StatefulInteractiveElement,
    Styled, Subscription, Window, actions, div, px,
};

use crate::checked_reports::{CheckedReport, shown_line, shown_text};
use crate::name_editor::{NameEditor, NameEditorEvent};
use crate::terminal_view::hsla;
use crate::theme::SidebarTheme;
use crate::theme::{RADIUS_CARD, RADIUS_CONTROL, Theme, small_text};
use crate::{BentermWindow, MainView, sidebar};

actions!(
    report_panel,
    [
        /// Opens the checked report of the agent at the sidebar's
        /// cursor, in the peek, or in the focused pane.
        OpenReport,
        CloseReport,
        /// Moves the cursor of the panel to the next choice, on into
        /// the next question.
        NextChoice,
        PreviousChoice,
        /// Chooses the choice at the cursor as the answer to its
        /// question.
        ChooseAnswer,
        /// Sends the answers to all the questions of the report.
        SendAnswers,
    ]
);

/// The key context of the panel, which its bindings are limited to.
const KEY_CONTEXT: &str = "ReportPanel";

const WIDTH: f32 = 560.;
/// How far below the top of the window the panel floats, and how far
/// above the bottom it ends at the most.
const TOP: f32 = 48.;
/// The space around the contents of the panel.
const PADDING: f32 = 16.;
/// The space between the parts of the panel.
const GAP: f32 = 14.;

/// Binds R at the sidebar's cursor, and the keys of the panel. R is not
/// bound in the fields of the sidebar, where it is a letter. Cmd-Enter
/// sends, as it does in the task form.
pub fn bind_keys(cx: &mut App) {
    let panel = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("r", OpenReport, Some(sidebar::CURSOR_CONTEXT)),
        KeyBinding::new("escape", CloseReport, panel),
        KeyBinding::new("down", NextChoice, panel),
        KeyBinding::new("up", PreviousChoice, panel),
        KeyBinding::new("enter", ChooseAnswer, panel),
        KeyBinding::new("cmd-enter", SendAnswers, panel),
    ]);
}

/// Where the keyboard goes back to when the panel closes.
enum Back {
    /// The row of this agent in the sidebar, under the cursor.
    Sidebar(PaneId),
    /// What had the keyboard, or the pane area if nothing had it.
    Focus(Option<FocusHandle>),
}

/// What the panel of a report keeps while it is closed: the answers
/// chosen and the reply written.
pub(crate) struct KeptAnswers {
    choices: std::collections::HashMap<usize, String>,
    reply: String,
}

/// The panel while it is open.
pub(crate) struct OpenPanel {
    pane: PaneId,
    focus: FocusHandle,
    back: Back,
    /// Selected option label per decision index, initialized from `recommend`.
    choices: std::collections::HashMap<usize, String>,
    /// The field for a reply in place of the answers.
    reply: Entity<NameEditor>,
    /// Why the answers did not go, beside the send button, until a
    /// choice changes.
    note: Option<String>,
    /// The question and the choice the cursor is at, if there is any
    /// choice.
    cursor: Option<(usize, usize)>,
    /// Of the body, which the cursor is kept in view of.
    scroll: ScrollHandle,
    /// Of each question, which knows where its choices were drawn.
    questions: Vec<ScrollHandle>,
    _subscriptions: [Subscription; 3],
}

impl BentermWindow {
    /// The pane whose report the panel shows, while it is open.
    pub fn report_panel(&self) -> Option<PaneId> {
        self.report_panel.as_ref().map(|panel| panel.pane)
    }

    /// What the panel says beside its send button: why the answers did
    /// not go, if they did not.
    pub fn report_panel_note(&self) -> Option<String> {
        self.report_panel.as_ref()?.note.clone()
    }

    /// The question and the choice the cursor of the panel is at.
    pub fn report_panel_cursor(&self) -> Option<(usize, usize)> {
        self.report_panel.as_ref()?.cursor
    }

    /// What is written in the field for a reply of the open panel.
    pub fn report_panel_reply(&self, cx: &App) -> Option<String> {
        let open = self.report_panel.as_ref()?;
        Some(open.reply.read(cx).text().to_owned())
    }

    pub fn report_panel_title(&self, _: &App) -> Option<String> {
        let checked = self.checked_report(self.report_panel()?)?;
        Some(shown_line(&checked.report.title))
    }

    /// Opens the panel of the checked report of the agent in `pane`, and
    /// gives it the keyboard. Returns whether the agent has a report.
    pub fn open_report(
        &mut self,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(checked) = self.checked_report(pane) else {
            return false;
        };
        let (first, cursor) = first_answers(checked);
        let questions = checked
            .report
            .decisions
            .iter()
            .map(|_| ScrollHandle::new())
            .collect();
        let back = match self.report_panel.take() {
            // Another report was open: the keyboard goes back to where
            // it was before that one.
            Some(open) => {
                self.keep_report_answers(&open, cx);
                open.back
            }
            None => match self.sidebar.session_at_cursor() {
                Some(at) if self.sidebar_has_keyboard(window) => Back::Sidebar(at),
                _ => Back::Focus(window.focused(cx)),
            },
        };
        let kept = self.report_answers.get(&pane);
        let choices = kept.map_or(first, |kept| kept.choices.clone());
        let text = kept.map_or("", |kept| kept.reply.as_str());
        let theme = self.settings.theme().sidebar.clone();
        let reply = cx.new(|cx| {
            NameEditor::new(text, theme, cx)
                .with_placeholder("Reply")
                .without_underline()
                .with_caret_at_end()
        });
        let events = cx.subscribe_in(&reply, window, |this, _, event, window, cx| match event {
            NameEditorEvent::Confirmed(_) => this.send_report_answers(window, cx),
            NameEditorEvent::Cancelled => this.close_report(window, cx),
        });
        // The label of the send button follows what is written.
        let typed = cx.observe(&reply, |_, _, cx| cx.notify());
        let focus = cx.focus_handle();
        let watched = focus.clone();
        // Out of the panel, its field too.
        let blur = cx.on_focus_out(&focus, window, move |this, _, _, cx| {
            // The keyboard went somewhere else; a panel closed already is
            // not this one.
            if this
                .report_panel
                .as_ref()
                .is_some_and(|open| open.focus == watched)
                && let Some(open) = this.report_panel.take()
            {
                this.keep_report_answers(&open, cx);
                cx.notify();
            }
        });
        self.report_panel = Some(OpenPanel {
            pane,
            focus: focus.clone(),
            back,
            choices,
            reply,
            note: None,
            cursor,
            scroll: ScrollHandle::new(),
            questions,
            _subscriptions: [events, typed, blur],
        });
        window.focus(&focus, cx);
        cx.notify();
        true
    }

    /// Gives the questions of a new report in the open panel the answers
    /// and the cursor a report starts with, so that no choice made for a
    /// question of the old report is taken for one of the new.
    pub(crate) fn start_report_answers_anew(&mut self, cx: &mut Context<Self>) {
        let Some(pane) = self.report_panel() else {
            return;
        };
        let Some(checked) = self.checked_report(pane) else {
            return;
        };
        let (choices, cursor) = first_answers(checked);
        let questions = checked.report.decisions.len();
        if let Some(open) = &mut self.report_panel {
            open.choices = choices;
            open.cursor = cursor;
            open.note = None;
            open.questions = (0..questions).map(|_| ScrollHandle::new()).collect();
            open.reply.update(cx, |reply, cx| reply.clear(cx));
        }
    }

    /// Keeps what was chosen and written in `open` for the next time the
    /// panel of its report opens.
    fn keep_report_answers(&mut self, open: &OpenPanel, cx: &App) {
        let kept = KeptAnswers {
            choices: open.choices.clone(),
            reply: open.reply.read(cx).text().to_owned(),
        };
        self.report_answers.insert(open.pane, kept);
    }

    /// Forgets what was chosen and written for the report of `pane`.
    pub(crate) fn forget_report_answers(&mut self, pane: PaneId) {
        self.report_answers.remove(&pane);
    }

    /// Gives the field of the open panel the look of `theme`.
    pub(crate) fn set_report_panel_theme(&self, theme: &SidebarTheme, cx: &mut App) {
        if let Some(open) = &self.report_panel {
            let theme = theme.clone();
            open.reply
                .update(cx, |reply, cx| reply.set_theme(theme, cx));
        }
    }

    /// Closes the panel and shows the diff of the workspace of the
    /// report's agent.
    fn open_report_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.report_panel() else {
            return;
        };
        let Some((workspace, _)) = self.place_of(pane, cx) else {
            return;
        };
        if let Some(open) = self.report_panel.take() {
            self.keep_report_answers(&open, cx);
        }
        let _ = self.workspaces.select(workspace);
        self.show_view(MainView::Diff, window, cx);
    }

    /// Closes the panel, and gives the keyboard back to where it was
    /// when the panel opened.
    pub fn close_report(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.report_panel.take() else {
            return;
        };
        self.keep_report_answers(&open, cx);
        match open.back {
            Back::Sidebar(pane) => self.focus_sidebar_at_session(pane, window, cx),
            Back::Focus(Some(focus)) => window.focus(&focus, cx),
            Back::Focus(None) => self.focus_pane_area(window, cx),
        }
        cx.notify();
    }

    /// Closes the panel of a pane that closed. What had the keyboard
    /// before may have been the pane, so it goes to the pane area,
    /// unless the panel was opened from the sidebar.
    pub(crate) fn close_report_of_closed_pane(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.report_panel.take() else {
            return;
        };
        let had_keyboard = open.focus.is_focused(window);
        match open.back {
            Back::Sidebar(_) if had_keyboard => self.focus_sidebar(window, cx),
            _ if had_keyboard => self.focus_pane_area(window, cx),
            _ => {}
        }
        cx.notify();
    }

    /// Gives the keyboard to the peek if it is open, or else to what
    /// the pane area shows.
    fn focus_pane_area(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus_peek(window, cx) {
            return;
        }
        match self.main_view() {
            MainView::Terminals => self.focus_selected(window, cx),
            view => self.show_view(view, window, cx),
        }
    }

    /// Opens the report of the agent at the sidebar's cursor, in the
    /// peek, or in the focused pane, the first of them there is.
    fn open_report_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self
            .sidebar
            .session_at_cursor()
            .or_else(|| self.peeked())
            .unwrap_or_else(|| self.grid(cx).read(cx).focused());
        self.open_report(pane, window, cx);
    }

    /// The actions of the panel, for the root of the window.
    pub(crate) fn report_panel_actions<E: InteractiveElement>(
        &self,
        element: E,
        cx: &mut Context<Self>,
    ) -> E {
        element.on_action(
            cx.listener(|this, _: &OpenReport, window, cx| this.open_report_here(window, cx)),
        )
    }

    /// Moves the cursor `by` choices on, or back, but not past the first
    /// or the last choice, and keeps the question of the cursor in view.
    fn move_report_cursor(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(open) = &self.report_panel else {
            return;
        };
        let Some(checked) = self.checked_report(open.pane) else {
            return;
        };
        let places = choice_places(checked);
        if places.is_empty() {
            return;
        }
        let now = open
            .cursor
            .and_then(|cursor| places.iter().position(|&place| place == cursor))
            .unwrap_or(0);
        let place = places[now.saturating_add_signed(by).min(places.len() - 1)];
        let child = first_decision_child(checked) + place.0;
        if let Some(open) = &mut self.report_panel {
            open.cursor = Some(place);
            // The choice, where it was last drawn; the question, if it
            // was not drawn yet.
            let (at, option) = place;
            let choice = open
                .questions
                .get(at)
                .and_then(|question| question.bounds_for_item(QUESTION_CHOICES + option));
            match choice {
                Some(choice) => reveal(&open.scroll, choice, PADDING),
                None => open.scroll.scroll_to_item(child),
            }
            cx.notify();
        }
    }

    /// Chooses the choice at the cursor.
    fn choose_at_report_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.report_panel else {
            return;
        };
        let Some((at, option)) = open.cursor else {
            return;
        };
        let label = self
            .checked_report(open.pane)
            .and_then(|checked| checked.report.decisions.get(at))
            .and_then(|decision| decision.options.get(option))
            .map(|choice| choice.label.trim().to_owned());
        if let Some(label) = label.filter(|label| !label.is_empty()) {
            self.select_report_choice(at, label, cx);
        }
    }

    fn select_report_choice(&mut self, decision: usize, label: String, cx: &mut Context<Self>) {
        if let Some(open) = &mut self.report_panel {
            open.choices.insert(decision, label);
            open.note = None;
            cx.notify();
        }
    }

    /// Sends the reply written in the field, or else the answers to all
    /// the questions of the report in one message, a line for each in
    /// the order of the questions, and closes the panel. While a
    /// question has no answer nothing goes, and the panel names the
    /// questions without one; when the agent takes no answer now, the
    /// panel says why. What was sent is not kept.
    fn send_report_answers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.report_panel else {
            return;
        };
        let pane = open.pane;
        let Some(checked) = self.checked_report(pane) else {
            return;
        };
        let reply = open.reply.read(cx).text().trim().to_owned();
        if !reply.is_empty() || checked.report.decisions.is_empty() {
            match self.reply_to_session(pane, &reply, cx) {
                Ok(()) => self.close_report_sent(window, cx),
                Err(unsent) => self.set_report_note(Some(unsent.reason().to_owned()), cx),
            }
            return;
        }
        let mut lines = Vec::new();
        let mut unanswered = Vec::new();
        for (at, decision) in checked.report.decisions.iter().enumerate() {
            let question = shown_line(&decision.question);
            // Only a choice of this question, with a label, which the
            // panel shows chosen; a label is on one line, as shown.
            let choice = open
                .choices
                .get(&at)
                .filter(|label| !label.is_empty())
                .filter(|label| decision.options.iter().any(|o| o.label.trim() == *label))
                .map(|label| shown_line(label));
            match choice {
                Some(choice) if question.is_empty() => {
                    lines.push(format!("Proceed with {choice}."))
                }
                Some(choice) => {
                    lines.push(format!("Regarding \"{question}\": proceed with {choice}."))
                }
                None if question.is_empty() => unanswered.push(format!("question {}", at + 1)),
                None => unanswered.push(format!("\"{question}\"")),
            }
        }
        if !unanswered.is_empty() {
            let note = match unanswered.as_slice() {
                [one] => format!("Choose an answer to {one} first."),
                [rest @ .., last] => {
                    format!("Choose answers to {} and {last} first.", rest.join(", "))
                }
                [] => unreachable!(),
            };
            self.set_report_note(Some(note), cx);
            return;
        }
        // On one line: a terminal that takes no bracketed paste would
        // take a line break for Enter, and send the first answer alone.
        match self.reply_to_session(pane, &lines.join(" "), cx) {
            Ok(()) => self.close_report_sent(window, cx),
            Err(unsent) => self.set_report_note(Some(unsent.reason().to_owned()), cx),
        }
    }

    /// Closes the panel of answers that were sent, and forgets them.
    fn close_report_sent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.report_panel();
        self.close_report(window, cx);
        if let Some(pane) = pane {
            self.forget_report_answers(pane);
        }
    }

    /// Says `note` beside the send button, and scrolls the body to it.
    fn set_report_note(&mut self, note: Option<String>, cx: &mut Context<Self>) {
        let send_row = self
            .report_panel()
            .and_then(|pane| self.checked_report(pane))
            .map(reply_child);
        if let Some(open) = &mut self.report_panel {
            open.note = note;
            if let Some(send_row) = send_row {
                open.scroll.scroll_to_item(send_row);
            }
            cx.notify();
        }
    }

    /// The panel floating over the top of the window, while it is open.
    pub(crate) fn report_panel_overlay(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.report_panel.as_ref()?;
        let checked = self.checked_report(open.pane)?;
        let theme = self.settings.theme();
        let room = (window.viewport_size().height - px(2. * TOP)).max(px(120.));
        let panel = div()
            .id("report-panel")
            .debug_selector(|| "report-panel".into())
            .key_context(KEY_CONTEXT)
            .track_focus(&open.focus)
            .on_action(
                cx.listener(|this, _: &CloseReport, window, cx| this.close_report(window, cx)),
            )
            .on_action(cx.listener(|this, _: &NextChoice, _, cx| this.move_report_cursor(1, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousChoice, _, cx| this.move_report_cursor(-1, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ChooseAnswer, _, cx| this.choose_at_report_cursor(cx)),
            )
            .on_action(
                cx.listener(|this, _: &SendAnswers, window, cx| {
                    this.send_report_answers(window, cx)
                }),
            )
            // A click where nothing is to press, as on the title, stops
            // here: the pane under the panel would take the keyboard,
            // and the panel would go away.
            .occlude()
            .relative()
            .overflow_hidden()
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
            .font_family(theme.sidebar.font_family.clone())
            .text_size(px(theme.sidebar.font_size))
            .text_color(hsla(theme.sidebar.item_text))
            .child(crate::design::top_highlight_bar(
                theme.command_palette.background,
            ))
            .child(self.report_head(open.pane, checked, theme, cx))
            .child(
                div()
                    .id("report-panel-body")
                    .debug_selector(|| "report-panel-body".into())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&open.scroll)
                    .flex()
                    .flex_col()
                    .p(px(PADDING))
                    // Each part apart from the one before by its own
                    // space, so that each question is a part of the
                    // body of its own, which the cursor scrolls to.
                    .children(
                        self.report_body(open, checked, theme, cx)
                            .into_iter()
                            .enumerate()
                            .map(|(at, (space, part))| {
                                div()
                                    .flex_none()
                                    .when(at > 0, |part| part.pt(px(space)))
                                    .child(part)
                            }),
                    ),
            )
            .child(keys_bar(!checked.report.decisions.is_empty(), theme));
        Some(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                // Over the pane area, so that the row it was opened from
                // is still seen.
                .left(px(self.sidebar_width()))
                .right_0()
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

    /// The top of the panel: the title, the conclusion and the goal, and
    /// the button that closes it.
    fn report_head(
        &self,
        pane: PaneId,
        checked: &CheckedReport,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = &theme.sidebar;
        let report = &checked.report;
        // An agent behind the window has no workspace to show the diff of.
        let diff = self.place_of(pane, cx).is_some().then(|| {
            div()
                .id("report-panel-diff")
                .debug_selector(|| "report-panel-diff".into())
                .flex_none()
                .px(px(8.))
                .py(px(2.))
                .rounded(px(RADIUS_CONTROL))
                .border_1()
                .border_color(crate::design::subtle_border(
                    colors.border,
                    theme.command_palette.background,
                ))
                .text_size(px(small_text(colors.font_size)))
                .text_color(hsla(colors.item_text))
                .cursor_pointer()
                .hover(|button| button.bg(hsla(colors.item_hover_background)))
                .child("Open Diff")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.open_report_diff(window, cx);
                    }),
                )
        });
        let close = div()
            .id("report-panel-close")
            .debug_selector(|| "report-panel-close".into())
            .flex_none()
            .px(px(6.))
            .py(px(2.))
            .rounded(px(RADIUS_CONTROL))
            .text_size(px(small_text(colors.font_size)))
            .text_color(hsla(colors.item_secondary_text))
            .cursor_pointer()
            .hover(|button| {
                button
                    .bg(hsla(colors.item_hover_background))
                    .text_color(hsla(colors.item_text))
            })
            .child("✕  esc")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_report(window, cx)),
            );
        let status = report.status().map(|status| {
            let color = match status {
                ReportStatus::Pass => colors.session_done,
                ReportStatus::Issues => colors.session_waiting,
                ReportStatus::Blocked => colors.session_error,
            };
            let label = crate::session_rows::report_label(status);
            badge(label, hsla(color), small_text(colors.font_size))
        });
        let goal = (!report.goal.trim().is_empty()).then(|| {
            div()
                .min_w_0()
                .text_color(hsla(colors.item_secondary_text))
                .child(shown_line(&report.goal))
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(6.))
            .px(px(PADDING))
            .pt(px(PADDING - 4.))
            .pb(px(12.))
            .border_b_1()
            .border_color(hsla(theme.command_palette.border))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(small_text(colors.font_size)))
                            .text_color(hsla(colors.section_header_text))
                            .child("REPORT"),
                    )
                    .children(status)
                    .child(div().flex_1())
                    .children(diff)
                    .child(close),
            )
            .child(
                div()
                    .debug_selector(|| "report-panel-title".into())
                    .text_size(px(colors.font_size + 2.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(shown_line(&report.title)),
            )
            .children(goal)
            .into_any_element()
    }
}

/// Which child of the box of a question its first choice is: after the
/// question.
const QUESTION_CHOICES: usize = 1;

/// The answers a report starts with, which are its recommended choices,
/// and the cursor: at the chosen choice of the first question, or at
/// its first.
fn first_answers(
    checked: &CheckedReport,
) -> (
    std::collections::HashMap<usize, String>,
    Option<(usize, usize)>,
) {
    let choices: std::collections::HashMap<usize, String> = checked
        .report
        .decisions
        .iter()
        .enumerate()
        .filter_map(|(idx, d)| {
            // A recommendation that is none of the choices chooses
            // nothing, as nothing would be shown chosen.
            let rec = d.recommend.trim();
            let offered = d.options.iter().any(|o| o.label.trim() == rec);
            (!rec.is_empty() && offered).then(|| (idx, rec.to_owned()))
        })
        .collect();
    let cursor = choice_places(checked).first().map(|&(at, _)| {
        let decision = &checked.report.decisions[at];
        let chosen = choices.get(&at).and_then(|label| {
            decision
                .options
                .iter()
                .position(|o| o.label.trim() == label)
        });
        (at, chosen.unwrap_or(0))
    });
    (choices, cursor)
}

/// Scrolls the body of `scroll` as little as it takes for `target`,
/// where it was last drawn, to be in view, `padding` from the edges of
/// the body; of a target taller than the body, its top.
fn reveal(scroll: &ScrollHandle, target: gpui::Bounds<gpui::Pixels>, padding: f32) {
    let view = scroll.bounds();
    let (top, bottom) = (view.top() + px(padding), view.bottom() - px(padding));
    let mut offset = scroll.offset();
    if target.top() < top {
        offset.y += top - target.top();
    } else if target.bottom() > bottom {
        offset.y -= (target.bottom() - bottom).min(target.top() - top);
    }
    scroll.set_offset(offset);
}

/// The question and the choice of every choice of the report, in the
/// order the cursor goes through them.
fn choice_places(checked: &CheckedReport) -> Vec<(usize, usize)> {
    checked
        .report
        .decisions
        .iter()
        .enumerate()
        .flat_map(|(at, decision)| (0..decision.options.len()).map(move |option| (at, option)))
        .collect()
}

/// Which part of the body the first question is: after what is still
/// wrong, the conclusion, and the heading of DECIDE.
fn first_decision_child(checked: &CheckedReport) -> usize {
    usize::from(!checked.passed())
        + usize::from(!shown_text(&checked.report.summary).is_empty())
        + 1
}

/// Which part of the body the field for a reply and the send button
/// are: after the questions, or after the conclusion without any.
fn reply_child(checked: &CheckedReport) -> usize {
    match checked.report.decisions.len() {
        0 => first_decision_child(checked) - 1,
        questions => first_decision_child(checked) + questions,
    }
}

/// The keys of the panel, at its bottom, as the command palette lists
/// its own. The keys of the questions are there when there are any.
fn keys_bar(questions: bool, theme: &Theme) -> impl IntoElement {
    let colors = &theme.command_palette;
    let hint = |key: &str, label: &'static str| {
        div()
            .flex()
            .items_center()
            .gap(px(5.))
            .children(crate::design::kbd_group(
                key,
                colors.input_background,
                colors.border,
                colors.secondary_text,
                colors.font_size,
            ))
            .child(label)
    };
    div()
        .debug_selector(|| "report-panel-keys".into())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(14.))
        .px_3()
        .py(px(6.))
        .bg(hsla(colors.input_background))
        .border_t_1()
        .border_color(crate::design::subtle_border(
            colors.border,
            colors.input_background,
        ))
        .text_size(px(small_text(colors.font_size)))
        .text_color(hsla(colors.secondary_text))
        .when(questions, |bar| {
            bar.child(hint("↑ ↓", "Move")).child(hint("↩", "Choose"))
        })
        .child(hint("⌘ ↩", "Send"))
        .child(hint("Esc", "Close"))
}

/// A small label with a border in `color`.
fn badge(label: &'static str, color: Hsla, size: f32) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(5.))
        .rounded(px(RADIUS_CONTROL))
        .border_1()
        .border_color(color)
        .text_color(color)
        .text_size(px(size))
        .font_weight(FontWeight::SEMIBOLD)
        .child(label)
}

/// A part of the panel under a heading.
fn section(heading: &'static str, theme: &Theme) -> gpui::Div {
    let colors = &theme.sidebar;
    div().flex().flex_col().gap(px(6.)).child(
        div()
            .text_size(px(small_text(colors.font_size)))
            .text_color(hsla(colors.section_header_text))
            .child(heading),
    )
}

/// The lines of `items`, each after a dot, or "None" without items.
fn list(items: &[String], theme: &Theme) -> Vec<AnyElement> {
    let colors = &theme.sidebar;
    if items.is_empty() {
        let none = div()
            .text_color(hsla(colors.item_secondary_text))
            .child("None");
        return vec![none.into_any_element()];
    }
    items
        .iter()
        .map(|item| {
            div()
                .flex()
                .gap(px(8.))
                .child(
                    div()
                        .flex_none()
                        .text_color(hsla(colors.item_secondary_text))
                        .child("\u{2022}"),
                )
                .child(div().min_w_0().child(shown_text(item)))
                .into_any_element()
        })
        .collect()
}

impl BentermWindow {
    /// The parts of the panel under its top, in the order they are read:
    /// what is still wrong with a report that ran out of rounds, what the
    /// work came to, what the user is asked, what was and was not verified,
    /// and what was made.
    ///
    /// Each part comes with the space above it. DECIDE is its heading,
    /// a part for each question, and the send button, so that the cursor
    /// can scroll to a question.
    fn report_body(
        &self,
        open: &OpenPanel,
        checked: &CheckedReport,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<(f32, AnyElement)> {
        let colors = &theme.sidebar;
        let report = &checked.report;
        let pane = open.pane;
        let mut parts = Vec::new();
        if !checked.passed() {
            let waiting = hsla(colors.session_waiting);
            let problems = div()
                .debug_selector(|| "report-panel-problems".into())
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(10.))
                .rounded(px(RADIUS_CONTROL))
                .border_1()
                .border_color(waiting)
                .child(
                    div()
                        .text_color(waiting)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Stopped with problems left"),
                )
                .child(
                    div()
                        .text_color(hsla(colors.item_secondary_text))
                        .child("The agent was sent back as often as allowed. The check found:"),
                )
                .children(list(&checked.problems, theme));
            parts.push((GAP, problems.into_any_element()));
        }
        let summary = shown_text(&report.summary);
        if !summary.is_empty() {
            parts.push((
                GAP,
                section("CONCLUSION", theme)
                    .child(summary)
                    .into_any_element(),
            ));
        }
        if !report.decisions.is_empty() {
            parts.push((GAP, section("DECIDE", theme).into_any_element()));
            debug_assert_eq!(parts.len(), first_decision_child(checked));
            for (at, decision) in report.decisions.iter().enumerate() {
                let space = if at == 0 { 6. } else { 10. };
                parts.push((space, self.decision_box(open, at, decision, theme, cx)));
            }
        }
        debug_assert_eq!(parts.len(), reply_child(checked));
        parts.push((GAP, self.reply_part(open, checked, theme, cx)));
        parts.push((
            GAP,
            section("VERIFIED", theme)
                .children(list(&report.verified, theme))
                .into_any_element(),
        ));
        parts.push((
            GAP,
            section("NOT VERIFIED", theme)
                .children(list(&report.unverified, theme))
                .into_any_element(),
        ));
        if !report.deliverables.is_empty() {
            let deliverables = report
                .deliverables
                .iter()
                .enumerate()
                .map(|(idx, deliverable)| {
                    let changes = match deliverable.changes.len() {
                        0 => None,
                        1 => Some("1 change".to_owned()),
                        count => Some(format!("{count} changes")),
                    };
                    let raw_path = deliverable.path.trim().to_owned();
                    let display_path = shown_line(&deliverable.path);
                    let clickable = !raw_path.is_empty();
                    div()
                        .id(("report-deliverable", idx))
                        .flex()
                        .flex_col()
                        .px(px(8.))
                        .py(px(5.))
                        .rounded(px(RADIUS_CONTROL))
                        .border_1()
                        .border_color(crate::design::subtle_border(
                            colors.border,
                            colors.field_background,
                        ))
                        .bg(hsla(colors.field_background))
                        .when(clickable, |row| {
                            row.cursor_pointer()
                                .hover(|r| r.border_color(hsla(colors.item_active_indicator)))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        let path = std::path::PathBuf::from(&raw_path);
                                        this.close_report(window, cx);
                                        this.open_path_in_file_browser(pane, path, window, cx);
                                    }),
                                )
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(div().flex_1().min_w_0().truncate().child(display_path))
                                .children(changes.map(|changes| {
                                    div()
                                        .flex_none()
                                        .text_color(hsla(colors.item_secondary_text))
                                        .child(changes)
                                }))
                                .when(clickable, |line| {
                                    line.child(
                                        div()
                                            .flex_none()
                                            .text_size(px(small_text(colors.font_size)))
                                            .text_color(hsla(colors.item_active_indicator))
                                            .child("Open →"),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_color(hsla(colors.item_secondary_text))
                                .child(shown_text(&deliverable.summary)),
                        )
                });
            parts.push((
                GAP,
                section("DELIVERABLES", theme)
                    .gap(px(6.))
                    .children(deliverables)
                    .into_any_element(),
            ));
        }
        parts
    }

    /// One thing the user is asked to decide: the question, the choices
    /// with what each leads to, the recommended one marked, and why. The
    /// choice at `cursor` has a frame.
    fn decision_box(
        &self,
        open: &OpenPanel,
        at: usize,
        decision: &benterm_report::Decision,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = open.choices.get(&at).map(String::as_str);
        let cursor = open
            .cursor
            .and_then(|(on, option)| (on == at).then_some(option));
        let colors = &theme.sidebar;
        let accent = colors.item_active_indicator;
        let recommend = decision.recommend.trim();
        let options = decision
            .options
            .iter()
            .enumerate()
            .map(|(opt_idx, choice)| {
                let label = choice.label.trim().to_owned();
                let recommended = label == recommend;
                let chosen = selected == Some(label.as_str()) && !label.is_empty();
                let click_label = label.clone();
                div()
                    .id(("report-decision-opt", at * 100 + opt_idx))
                    .debug_selector(move || format!("report-panel-option-{at}-{opt_idx}"))
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(RADIUS_CONTROL))
                    .border_1()
                    .border_color(if chosen {
                        hsla(accent)
                    } else {
                        crate::design::subtle_border(colors.border, colors.field_background)
                    })
                    .when(chosen, |card| {
                        card.bg(crate::design::with_alpha(accent, 0.11))
                    })
                    .cursor_pointer()
                    .hover(|card| card.border_color(hsla(accent)))
                    .when(cursor == Some(opt_idx), |card| {
                        // Over the card's own border, so that the card
                        // keeps its size.
                        card.child(
                            div()
                                .debug_selector(|| "report-panel-cursor".into())
                                .absolute()
                                .top(px(-1.))
                                .left(px(-1.))
                                .right(px(-1.))
                                .bottom(px(-1.))
                                .rounded(px(RADIUS_CONTROL))
                                .border_2()
                                .border_color(hsla(colors.item_text)),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(open) = &mut this.report_panel {
                                open.cursor = Some((at, opt_idx));
                            }
                            // A choice without a label is no answer.
                            if click_label.is_empty() {
                                cx.notify();
                            } else {
                                this.select_report_choice(at, click_label.clone(), cx);
                            }
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(10.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(if chosen {
                                        hsla(accent)
                                    } else {
                                        hsla(colors.item_secondary_text)
                                    })
                                    .when(chosen, |dot| dot.bg(hsla(accent))),
                            )
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(shown_line(&choice.label)),
                            )
                            .when(recommended, |line| {
                                line.child(crate::design::pill(
                                    "Recommended",
                                    accent,
                                    colors.font_size,
                                    false,
                                ))
                            }),
                    )
                    .child(
                        div()
                            .pl(px(16.))
                            .text_color(hsla(colors.item_secondary_text))
                            .child(shown_text(&choice.effect)),
                    )
            });
        let reason = shown_text(&decision.reason);
        let reason = (!reason.is_empty()).then(|| {
            div()
                .text_color(hsla(colors.item_secondary_text))
                .child(format!("Why: {reason}"))
        });
        div()
            .id(("report-decision", at))
            .debug_selector(move || format!("report-panel-decision-{at}"))
            .when_some(open.questions.get(at), |question, handle| {
                // Only to know where the choices are, which are its
                // children after the question; it does not scroll.
                question.track_scroll(handle)
            })
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(10.))
            .rounded(px(RADIUS_CONTROL))
            .bg(hsla(colors.field_background))
            .border_1()
            .border_color(hsla(colors.border))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(shown_text(&decision.question)),
            )
            .children(options)
            .children(reason)
            .into_any_element()
    }

    /// The field for a reply, with what it is for when there are
    /// questions, and under it the send button.
    fn reply_part(
        &self,
        open: &OpenPanel,
        checked: &CheckedReport,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = &theme.sidebar;
        let questions = !checked.report.decisions.is_empty();
        let written = !open.reply.read(cx).text().trim().is_empty();
        let focus = open.reply.read(cx).focus_handle().clone();
        let field = div()
            .id("report-panel-reply")
            .debug_selector(|| "report-panel-reply".into())
            .flex()
            .px(px(8.))
            .py(px(5.))
            .rounded(px(RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(colors.border))
            .bg(hsla(colors.field_background))
            .cursor_text()
            .child(open.reply.clone())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |_, _, window, cx| {
                    cx.stop_propagation();
                    window.focus(&focus, cx);
                }),
            );
        let what = questions.then(|| {
            div()
                .text_size(px(small_text(colors.font_size)))
                .text_color(hsla(colors.item_secondary_text))
                .child("ここに書いた返事は、選んだ答えの代わりに送ります。")
        });
        let label = if questions && !written {
            "Send answers to agent  ⌘↩"
        } else {
            "Send reply  ⌘↩"
        };
        section("REPLY", theme)
            .child(field)
            .children(what)
            .child(
                div()
                    .pt(px(4.))
                    .child(self.send_row(open.note.clone(), label, theme, cx)),
            )
            .into_any_element()
    }

    /// Why the answers did not go, if they did not, and the one button
    /// that sends them all, or the reply.
    fn send_row(
        &self,
        note: Option<String>,
        label: &'static str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = &theme.sidebar;
        let note = note.map(|note| {
            div()
                .debug_selector(|| "report-panel-note".into())
                .flex_1()
                .min_w_0()
                .text_color(hsla(colors.session_waiting))
                .child(note)
        });
        let send = div()
            .id("report-panel-send")
            .debug_selector(|| "report-panel-send".into())
            .flex_none()
            .px(px(10.))
            .py(px(3.))
            .rounded(px(RADIUS_CONTROL))
            .bg(hsla(colors.item_active_indicator))
            .text_color(hsla(colors.workspace_icon_text))
            .text_size(px(small_text(colors.font_size)))
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .child(label)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.send_report_answers(window, cx);
                }),
            );
        div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(10.))
            .children(note)
            .child(send)
            .into_any_element()
    }
}
