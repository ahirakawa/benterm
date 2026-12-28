//! The kanban of the board, under the timeline or the graph: a column
//! for each step of a task, as in the mock's progress board.
//!
//! Which column a task is in comes from [`crate::kanban`]. A card that
//! changed its column since the board last dealt the cards pulses
//! twice, as a band that begins does.
//!
//! The whole card of a task that a workspace shows is pressed to go to
//! its terminal, and has a mark at its right end that says so. The card
//! of a task without a workspace goes nowhere, and has none.

use std::f32::consts::TAU;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use benterm_github::{ChecksSummary, Github, PullRequestState};
use benterm_task::{PullRequestLink, TaskStore};
use gpui::prelude::FluentBuilder;

use gpui::{
    Animation, AnimationExt, AppContext, ClickEvent, Context, ElementId, InteractiveElement,
    IntoElement, ParentElement, SharedString, StatefulInteractiveElement, Styled, StyledText, div,
    px,
};

use super::{BoardEvent, PULSE, ProgressBoard, now_ms};
use crate::kanban::{Card, Column};
use crate::session_list::STATE_MARK;
use crate::terminal_view::hsla;
use crate::work_state::WorkState;

/// The least height of the kanban, so that a tall timeline leaves room
/// for a card or two.
const LEAST_HEIGHT: f32 = 140.;

impl ProgressBoard {
    pub(crate) fn sync_pull_requests(
        &mut self,
        repository: Option<PathBuf>,
        branches: Vec<(u64, String, String)>,
        store: Arc<TaskStore>,
        github: Github,
        cx: &mut Context<Self>,
    ) {
        if self.repository != repository {
            self.repository = repository;
            self.last_pr_refresh = None;
            self.pr_refresh = None;
            cx.notify();
        }
        self.pr_store = Some(store);
        self.pr_github = github;
        self.pr_branches = branches;
        self.refresh_pull_requests(cx);
    }

    pub(super) fn refresh_pull_requests(&mut self, cx: &mut Context<Self>) {
        let (Some(directory), Some(store)) = (self.repository.clone(), self.pr_store.clone())
        else {
            return;
        };
        if self.pr_branches.is_empty()
            || self.pr_refresh.is_some()
            || self
                .last_pr_refresh
                .is_some_and(|last| last.elapsed() < Duration::from_secs(60))
        {
            return;
        }
        let branches: Vec<_> = self
            .pr_branches
            .iter()
            .cloned()
            .filter_map(|(id, branch, base)| {
                let existing = self.pull_requests.get(&id);
                if existing.is_some_and(|pr| pr.state == PullRequestState::Merged) {
                    return None;
                }
                Some((id, branch, base))
            })
            .collect();
        if branches.is_empty() {
            return;
        }

        self.last_pr_refresh = Some(Instant::now());
        let github = self.pr_github.clone();
        let fetch = cx.background_spawn(async move {
            let Ok(repository) = github.repository_from_dir(&directory) else {
                return Vec::new();
            };
            let Ok(stored) = store.tasks() else {
                return Vec::new();
            };
            let slug = repository.to_string();
            let mut updates = Vec::new();
            for (id, branch, base) in branches {
                let Some(task) = stored.iter().find(|task| task.id == id) else {
                    continue;
                };
                let number = task
                    .pull_request
                    .as_ref()
                    .filter(|link| link.repository == slug)
                    .map(|link| link.number);
                match github.task_pull_request(&repository, &branch, &base, number) {
                    Ok(Some(pr)) => {
                        if number.is_none() {
                            let link = PullRequestLink {
                                repository: slug.clone(),
                                number: pr.number,
                            };
                            if !store
                                .link_pull_request(id, link)
                                .is_ok_and(|saved| saved.number == pr.number)
                            {
                                continue;
                            }
                        }
                        updates.push((id, pr));
                    }
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
            updates
        });
        self.pr_refresh = Some(cx.spawn(async move |this, cx| {
            let updates = fetch.await;
            let _ = this.update(cx, |this, cx| {
                this.pr_refresh = None;
                this.pull_requests.extend(updates);
                if this.deal() {
                    cx.notify();
                }
            });
        }));
    }

    /// Takes the tasks whose worktree can be cleaned up.
    pub(crate) fn set_cleanable(
        &mut self,
        cleanable: std::collections::BTreeSet<u64>,
        cx: &mut Context<Self>,
    ) {
        if cleanable != self.cleanable {
            self.cleanable = cleanable;
            self.deal();
            cx.notify();
        }
    }

    /// The cards again, from the tasks and the records the board has.
    /// A card in another column than before is marked as moved now.
    /// Returns whether a card changed.
    pub(super) fn deal(&mut self) -> bool {
        // Not the present of the timeline, which stands still while the
        // graph is shown.
        let now = now_ms();
        let cards: Vec<Card> = self
            .tasks
            .iter()
            .map(|task| {
                let mut card = crate::kanban::card(task, &self.records, now);
                if let Some(pr) = self.pull_requests.get(&task.id) {
                    crate::kanban::with_pull_request(&mut card, pr);
                }
                if self.cleanable.contains(&task.id) {
                    crate::kanban::as_cleanable(&mut card);
                }
                card
            })
            .collect();
        for card in &cards {
            let before = self.cards.iter().find(|old| old.task == card.task);
            if before.is_some_and(|old| old.column != card.column) {
                self.moved.insert(card.task, now);
            }
        }
        self.moved
            .retain(|task, _| cards.iter().any(|card| card.task == *task));
        let changed = cards != self.cards;
        self.cards = cards;
        changed
    }

    /// The cards that can be opened, as they are drawn: column by column,
    /// each with its column and its place in it.
    fn cards_to_open(&self) -> Vec<(u64, usize, usize)> {
        let mut cards = Vec::new();
        for (index, column) in Column::ALL.into_iter().enumerate() {
            if column == Column::Done && !self.show_completed {
                continue;
            }
            let of_column = self.cards.iter().filter(|card| card.column == column);
            for (position, card) in of_column.enumerate() {
                if card.in_workspace {
                    cards.push((card.task, index, position));
                }
            }
        }
        cards
    }

    /// The task of the card the keyboard is on, if the card is on view.
    pub fn selected_card(&self) -> Option<u64> {
        self.selected_card
            .filter(|_| self.selected_card_position().is_some())
    }

    pub(super) fn selected_card_position(&self) -> Option<usize> {
        let selected = self.selected_card?;
        self.cards_to_open()
            .iter()
            .position(|(task, ..)| *task == selected)
    }

    /// Selects the card after or before the selected one, or the first
    /// without one. Returns whether there is one: before the first come
    /// the rows of the panel.
    pub(super) fn select_card_by(&mut self, step: isize, cx: &mut Context<Self>) -> bool {
        let cards = self.cards_to_open();
        let next = match self.selected_card_position() {
            None => Some(0),
            Some(position) => position.checked_add_signed(step),
        };
        let Some((task, column, position)) =
            next.and_then(|next| cards.get(next.min(cards.len().saturating_sub(1))))
        else {
            return false;
        };
        self.selected_card = Some(*task);
        // Only one of the rows, the nodes and the cards is selected.
        self.selected = None;
        self.selected_node = None;
        self.card_scrolls[*column].scroll_to_item(*position);
        cx.notify();
        true
    }

    pub(super) fn open_selected_card(&mut self, cx: &mut Context<Self>) {
        let Some(task) = self.selected_card() else {
            return;
        };
        let card = self.cards.iter().find(|card| card.task == task);
        let place = card
            .and_then(|card| card.pane.as_ref())
            .and_then(|key| self.places.get(key));
        cx.emit(BoardEvent::OpenTask(task, place.map(|place| place.pane)));
    }

    fn card_element(
        &self,
        card: &Card,
        place: (usize, usize),
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = &self.theme;
        let task = card.task;
        let selected = self.selected_card == Some(task) && card.in_workspace;
        let selector = format!("kanban-card-{}-{}", place.0, place.1);
        let state = card.state;
        let state_color = hsla(state.board_color(theme));
        // The word of the state is in its color. No state has none.
        let word = card.state_label();
        let line = match card.meta.as_str() {
            "" => word.to_owned(),
            meta => format!("{word} · {meta}"),
        };
        let mut highlights: Vec<_> = (state != WorkState::Idle)
            .then(|| (0..word.len(), state_color.into()))
            .into_iter()
            .collect();
        // The words of the checks are in the color of how they came out.
        let checks = match card.checks {
            ChecksSummary::None => None,
            ChecksSummary::Passing => Some(theme.done),
            ChecksSummary::Pending => Some(theme.working),
            ChecksSummary::Failing(_) => Some(theme.error),
        };
        if let Some(color) = checks
            && let Some(label) = line
                .find(" · 検査 ")
                .map(|at| at + " · ".len())
                .map(|start| {
                    let end = line[start..]
                        .find(" · ")
                        .map_or(line.len(), |at| start + at);
                    start..end
                })
        {
            highlights.push((label, hsla(color).into()));
        }
        let element = div()
            .id(ElementId::Name(format!("kanban-card-{}", card.task).into()))
            .debug_selector(move || selector)
            .flex_none()
            .px(px(8.))
            .py(px(7.))
            .mb(px(6.))
            .bg(hsla(theme.node_background))
            .border_1()
            .border_color(hsla(theme.border))
            .rounded(px(crate::theme::RADIUS_CARD))
            .when(card.in_workspace, |card| {
                card.cursor_pointer()
                    .hover(|card| card.bg(hsla(theme.row_hover_background)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.selected_pickup = None;
                        this.selected = None;
                        this.selected_node = None;
                        this.selected_card = Some(task);
                        this.open_selected_card(cx);
                        cx.notify();
                    }))
            })
            .when(selected, |card| {
                card.bg(hsla(theme.row_hover_background))
                    .border_color(hsla(theme.selected_border))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_color(hsla(theme.title_text))
                    .child(
                        div()
                            .debug_selector(move || {
                                format!("kanban-state-{}-{}:{}", place.0, place.1, state.label())
                            })
                            .flex_none()
                            .child(crate::icons::state(state, state_color, STATE_MARK)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(card.name.clone()),
                    )
                    .when(card.in_workspace, |line| {
                        line.child(
                            div()
                                .debug_selector(move || {
                                    format!("kanban-card-open-{}-{}", place.0, place.1)
                                })
                                .flex_none()
                                .text_color(hsla(theme.label_text))
                                .child("›"),
                        )
                    }),
            )
            .child(
                div()
                    .mt(px(4.))
                    .overflow_hidden()
                    .text_size(px(crate::theme::small_text(theme.font_size)))
                    .text_color(hsla(theme.label_text))
                    .child(StyledText::new(line).with_highlights(highlights)),
            )
            .when(crate::kanban::hands_failures(card), |card| {
                card.child(
                    div().flex().mt(px(6.)).child(
                        div()
                            .id(ElementId::Name(
                                format!("kanban-card-hand-failures-{task}").into(),
                            ))
                            .debug_selector(move || {
                                format!("kanban-card-hand-failures-{}-{}", place.0, place.1)
                            })
                            .min_w_0()
                            .px(px(6.))
                            .rounded(px(crate::theme::RADIUS_CARD))
                            .border_1()
                            .border_color(hsla(theme.border))
                            .cursor_pointer()
                            .hover(|button| button.bg(hsla(theme.row_hover_background)))
                            .text_size(px(crate::theme::small_text(theme.font_size)))
                            .text_color(hsla(theme.label_text))
                            .child(crate::kanban::HAND_FAILURES)
                            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                cx.emit(BoardEvent::HandFailures(task));
                            })),
                    ),
                )
            })
            .when(card.worktree_kept, |card| {
                card.child(
                    div().flex().mt(px(6.)).child(
                        div()
                            .id(ElementId::Name(format!("kanban-card-remove-{task}").into()))
                            .debug_selector(move || {
                                format!("kanban-card-remove-{}-{}", place.0, place.1)
                            })
                            .min_w_0()
                            .px(px(6.))
                            .rounded(px(crate::theme::RADIUS_CARD))
                            .border_1()
                            .border_color(hsla(theme.border))
                            .cursor_pointer()
                            .hover(|button| button.bg(hsla(theme.row_hover_background)))
                            .text_size(px(crate::theme::small_text(theme.font_size)))
                            .text_color(hsla(theme.label_text))
                            .child("Remove Worktree")
                            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                cx.emit(BoardEvent::RemoveWorktree(task));
                            })),
                    ),
                )
            });
        let moved = self.moved.get(&card.task).copied();
        match moved.filter(|_| self.shown_ms.is_some()) {
            Some(at_ms) => {
                let id = SharedString::from(format!("kanban-pulse-{}-{at_ms}", card.task));
                element
                    .with_animation(
                        ElementId::Name(id),
                        Animation::new(PULSE),
                        |element, delta| {
                            // Two pulses down and back, ending as drawn.
                            let dip = 0.5 - 0.5 * (TAU * 2. * delta).cos();
                            element.opacity(1. - 0.6 * dip)
                        },
                    )
                    .into_any_element()
            }
            None => element.into_any_element(),
        }
    }

    /// Shows the cards of the closed tasks, or hides them.
    pub(super) fn toggle_completed(&mut self, cx: &mut Context<Self>) {
        self.show_completed = !self.show_completed;
        cx.notify();
    }

    /// What the kanban says while the repository has no task: that
    /// there is none, and a button that opens the form for one.
    fn new_task_line(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = &self.theme;
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .text_color(hsla(theme.label_text))
            .child("まだタスクがありません。")
            .child(
                div()
                    .id("kanban-new-task")
                    .debug_selector(|| "kanban-new-task".into())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(4.))
                    .rounded(px(crate::theme::RADIUS_CONTROL))
                    .cursor_pointer()
                    .border_1()
                    .border_color(hsla(theme.selected_border))
                    .hover(|button| button.bg(hsla(theme.row_hover_background)))
                    .text_color(hsla(theme.title_text))
                    .child("New Task")
                    .child(
                        div()
                            .text_size(px(crate::theme::small_text(theme.font_size)))
                            .child("⇧⌘N"),
                    )
                    .on_click(cx.listener(|_, _, window, cx| {
                        cx.stop_propagation();
                        window.dispatch_action(Box::new(crate::NewTask), cx);
                    })),
            )
    }

    pub(super) fn kanban(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = &self.theme;
        let repository = self
            .repository
            .as_deref()
            .map(crate::sidebar_rows::repository_name);
        let openable = !self.cards_to_open().is_empty();
        let cleanable = self.cards.iter().filter(|card| card.cleanable).count();
        let columns: Vec<_> = Column::ALL
            .into_iter()
            .enumerate()
            .filter(|(_, column)| self.show_completed || *column != Column::Done)
            .map(|(index, column)| {
                let cards: Vec<&Card> = self
                    .cards
                    .iter()
                    .filter(|card| card.column == column)
                    .collect();
                let selector = format!("kanban-column-{index}");
                div()
                    .id(ElementId::Name(selector.clone().into()))
                    .debug_selector(move || selector)
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .p(px(8.))
                    .bg(hsla(theme.background))
                    .rounded(px(crate::theme::RADIUS_CARD))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .mb(px(6.))
                            .text_size(px(crate::theme::small_text(theme.font_size)))
                            .text_color(hsla(theme.label_text))
                            .child(column.label())
                            .child(cards.len().to_string()),
                    )
                    .child(
                        div()
                            .id(ElementId::Name(format!("kanban-cards-{index}").into()))
                            .flex()
                            .flex_col()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.card_scrolls[index])
                            .children(cards.iter().enumerate().map(|(position, card)| {
                                self.card_element(card, (index, position), cx)
                            })),
                    )
            })
            .collect();
        div()
            .id("kanban")
            .flex()
            .flex_1()
            .min_h(px(LEAST_HEIGHT))
            .flex_col()
            .gap(px(6.))
            .when_some(repository.clone(), |panel, name| {
                panel.child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .gap(px(12.))
                        .text_color(hsla(theme.label_text))
                        // In a narrow window the name gives way to what it
                        // is, the keys and the button.
                        .child(
                            div()
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .items_baseline()
                                .gap(px(8.))
                                .child(div().min_w_0().truncate().child(name))
                                // The rest of the board has every workspace.
                                .child(
                                    div()
                                        .debug_selector(|| "kanban-scope".into())
                                        .flex_none()
                                        .text_size(px(crate::theme::small_text(theme.font_size)))
                                        .text_color(hsla(theme.axis_text))
                                        .child("選んだワークスペースのリポジトリ"),
                                ),
                        )
                        .when(cleanable > 0, |line| {
                            line.child(
                                div()
                                    .id("kanban-clean-up")
                                    .debug_selector(|| "kanban-clean-up".into())
                                    .flex_none()
                                    .px(px(6.))
                                    .rounded(px(crate::theme::RADIUS_CARD))
                                    .border_1()
                                    .border_color(hsla(theme.border))
                                    .cursor_pointer()
                                    .hover(|button| button.bg(hsla(theme.row_hover_background)))
                                    .text_color(hsla(theme.label_text))
                                    .child(format!(
                                        "{} ({cleanable})",
                                        crate::kanban::CLEAN_UP_WORKTREES
                                    ))
                                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        cx.emit(BoardEvent::CleanUpWorktrees);
                                    })),
                            )
                        })
                        .when(openable, |line| {
                            line.child(
                                div()
                                    .flex_none()
                                    .text_size(px(crate::theme::small_text(theme.font_size)))
                                    .child("↑ / ↓ で選ぶ · ↵ でターミナルを開く"),
                            )
                        })
                        .child(
                            div()
                                .id("toggle-completed-tasks")
                                .debug_selector(|| "toggle-completed-tasks".into())
                                .self_end()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .cursor_pointer()
                                .text_color(hsla(theme.label_text))
                                .child(if self.show_completed {
                                    "Hide completed"
                                } else {
                                    "Show completed"
                                })
                                .child(
                                    div()
                                        .text_size(px(crate::theme::small_text(theme.font_size)))
                                        .child("C"),
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_completed(cx))),
                        ),
                )
            })
            .when(repository.is_some() && self.cards.is_empty(), |panel| {
                panel.child(self.new_task_line(cx))
            })
            .when(repository.is_some() || !self.cards.is_empty(), |panel| {
                panel.child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .gap(px(10.))
                        .children(columns),
                )
            })
            .when(repository.is_none() && self.cards.is_empty(), |panel| {
                panel.child(
                    div()
                        .text_color(hsla(theme.label_text))
                        .child("No repository for this workspace"),
                )
            })
    }
}
