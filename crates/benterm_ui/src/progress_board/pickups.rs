//! The marked issues of the board, between the timeline or the graph and
//! the kanban: what Benterm may take up, those marked first at the top,
//! and what it may not, with the reason. A row opens its issue.

use std::path::Path;

use benterm_task::PickupMode;
use gpui::prelude::FluentBuilder;
use gpui::{
    ClickEvent, Context, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};

use super::{BoardEvent, ProgressBoard};
use crate::pickup_list::{PickupBot, PickupList, PickupRow};
use crate::sidebar_rows::repository_name;
use crate::terminal_view::hsla;

/// The most height the rows take, beyond which they scroll.
const MOST_HEIGHT: f32 = 150.;
const REPOSITORY_WIDTH: f32 = 130.;
const NUMBER_WIDTH: f32 = 52.;
const MODE_WIDTH: f32 = 80.;

/// What becomes of the issues that are taken up.
const TO_BOTS: &str = "Ready の Issue は、そのリポジトリを受け持つ Bot に渡します。\
                       受け持つ Bot のないリポジトリでは、一覧に出すだけで始まりません。";

/// Which bot the issue `row` goes to, for one that goes to a bot or is
/// taken up.
fn bot_note(row: &PickupRow) -> Option<String> {
    match &row.bot {
        PickupBot::Handed(bot) => Some(format!("Bot「{bot}」に渡しました")),
        _ if !row.reasons.is_empty() => None,
        PickupBot::Keeper(bot) => Some(format!("Bot「{bot}」に渡します")),
        PickupBot::NoBot => Some("受け持つ Bot がないので、一覧に出すだけです".to_owned()),
        PickupBot::Stopped(bot) => {
            Some(format!("Bot「{bot}」は止めてあるので、一覧に出すだけです"))
        }
    }
}

fn mode_label(mode: Option<PickupMode>) -> &'static str {
    match mode {
        Some(PickupMode::PlanOnly) => "調査だけ",
        Some(PickupMode::WithApproval) => "承認あり",
        Some(PickupMode::WithoutApproval) => "承認なし",
        None => "—",
    }
}

impl ProgressBoard {
    /// Takes the marked issues as they are now, or nothing when no
    /// repository is listed for them.
    pub(crate) fn set_pickups(&mut self, list: Option<PickupList>, cx: &mut Context<Self>) {
        if self.pickups == list {
            return;
        }
        self.pickups = list;
        if self.selected_pickup_position().is_none() {
            self.selected_pickup = None;
        }
        cx.notify();
    }

    fn pickup_rows(&self) -> &[PickupRow] {
        self.pickups.as_ref().map_or(&[], |list| &list.rows)
    }

    /// The repository and the number of the issue the keyboard is on.
    pub fn selected_pickup(&self) -> Option<(&Path, u64)> {
        let (repository, number) = self.selected_pickup.as_ref()?;
        Some((repository, *number))
    }

    fn selected_pickup_position(&self) -> Option<usize> {
        let (repository, number) = self.selected_pickup()?;
        self.pickup_rows()
            .iter()
            .position(|row| row.repository == repository && row.number == number)
    }

    pub(super) fn select_pickup_by(&mut self, step: isize, cx: &mut Context<Self>) {
        let count = self.pickup_rows().len();
        if count == 0 {
            return;
        }
        let next = match self.selected_pickup_position() {
            None if step > 0 => 0,
            None => count - 1,
            Some(position) => position.saturating_add_signed(step).min(count - 1),
        };
        self.selected_card = None;
        let row = &self.pickup_rows()[next];
        self.selected_pickup = Some((row.repository.clone(), row.number));
        // The repositories that could not be read are above the rows.
        let above = self.pickups.as_ref().map_or(0, |l| l.unreadable.len());
        self.pickup_scroll.scroll_to_item(above + next);
        cx.notify();
    }

    pub(super) fn open_selected_pickup(&mut self, cx: &mut Context<Self>) {
        if let Some((repository, number)) = self.selected_pickup.clone() {
            cx.emit(BoardEvent::OpenIssue(repository, number));
        }
    }

    fn pickup_row(
        &self,
        position: usize,
        row: &PickupRow,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = &self.theme;
        let selected = self.selected_pickup_position() == Some(position);
        let taken = row.reasons.is_empty();
        let text = if taken {
            theme.title_text
        } else {
            theme.label_text
        };
        let issue = (row.repository.clone(), row.number);
        div()
            .id(ElementId::Name(format!("pickup-{position}").into()))
            .debug_selector(move || format!("pickup-{position}"))
            .flex_none()
            .flex()
            .items_start()
            .gap(px(8.))
            .px(px(4.))
            .py(px(3.))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .cursor_pointer()
            .hover(|row| row.bg(hsla(theme.row_hover_background)))
            .when(selected, |row| row.bg(hsla(theme.row_hover_background)))
            .child(
                div()
                    .flex_none()
                    .w(px(REPOSITORY_WIDTH))
                    .truncate()
                    .text_color(hsla(theme.label_text))
                    .child(repository_name(&row.repository)),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(NUMBER_WIDTH))
                    .text_color(hsla(theme.label_text))
                    .child(format!("#{}", row.number)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_color(hsla(text))
                            .child(row.title.clone()),
                    )
                    .children(bot_note(row).map(|note| {
                        div()
                            .debug_selector(move || format!("pickup-bot-{position}"))
                            .text_size(px(crate::theme::small_text(theme.font_size)))
                            .text_color(hsla(theme.label_text))
                            .child(note)
                    }))
                    .children(row.not_ready().map(|not_ready| {
                        div()
                            .debug_selector(move || format!("pickup-reason-{position}"))
                            .text_size(px(crate::theme::small_text(theme.font_size)))
                            .text_color(hsla(theme.waiting))
                            .child(not_ready)
                    })),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(MODE_WIDTH))
                    .text_color(hsla(text))
                    .child(mode_label(row.mode)),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.selected_card = None;
                this.selected_pickup = Some(issue.clone());
                this.open_selected_pickup(cx);
            }))
    }

    /// The panel of the marked issues; none without a repository for them.
    pub(super) fn pickups(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let list = self.pickups.as_ref()?;
        let theme = &self.theme;
        let small = px(crate::theme::small_text(theme.font_size));
        let count = list.counts();
        let unreadable = list.unreadable.iter().enumerate();
        let unreadable = unreadable.map(|(position, (repository, why))| {
            div()
                .debug_selector(move || format!("pickup-unreadable-{position}"))
                .flex_none()
                .px(px(4.))
                .text_size(small)
                .text_color(hsla(theme.error))
                .child(format!(
                    "{} の Issue を読めませんでした: {why}",
                    repository_name(repository)
                ))
        });
        let rows = list.rows.iter().enumerate();
        let rows: Vec<_> = rows
            .map(|(position, row)| self.pickup_row(position, row, cx))
            .collect();
        let empty = rows.is_empty() && list.unreadable.is_empty();
        Some(
            div()
                .id("pickups")
                .debug_selector(|| "pickups".into())
                .relative()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(4.))
                .px(px(12.))
                .py(px(10.))
                .bg(hsla(theme.panel))
                .border_1()
                .border_color(hsla(theme.border))
                .rounded(px(crate::theme::RADIUS_PANEL))
                .child(crate::design::top_highlight_bar(theme.panel))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .text_color(hsla(theme.label_text))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hsla(theme.title_text))
                                .child("自動で着手する Issue"),
                        )
                        .child(div().text_size(small).child(count))
                        .child(
                            div()
                                .ml_auto()
                                .text_size(small)
                                .child("i / ⇧i で選ぶ · ↵ で開く"),
                        ),
                )
                .child(
                    div()
                        .debug_selector(|| "pickups-bots".into())
                        .px(px(4.))
                        .text_size(small)
                        .text_color(hsla(theme.label_text))
                        .child(TO_BOTS),
                )
                .when(empty, |panel| {
                    panel.child(
                        div()
                            .px(px(4.))
                            .text_color(hsla(theme.label_text))
                            .child("ラベルの付いた Issue はありません"),
                    )
                })
                .child(
                    div()
                        .id("pickup-rows")
                        .flex()
                        .flex_col()
                        .max_h(px(MOST_HEIGHT))
                        .overflow_y_scroll()
                        .track_scroll(&self.pickup_scroll)
                        .children(unreadable)
                        .children(rows),
                ),
        )
    }
}
