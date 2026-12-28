//! The search of all panes: Cmd-Shift-F looks for text in the terminals
//! of every pane of every tab and workspace of the window, their
//! scrollback too, and lists the lines found. Choosing a line goes to its
//! pane and shows the line there.
//!
//! The terminals behind the window, in no pane, are not searched. The
//! search runs on a thread of the background executor, which reads each
//! terminal a few hundred rows at a time (see
//! [`TerminalReader::find_lines`]), so typing never waits for it; what is
//! typed next stops the search still running.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use benterm_layout::PaneId;
use benterm_terminal::TerminalReader;
use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FontWeight, InteractiveElement, IntoElement,
    KeyBinding, MouseButton, ParentElement, Render, ScrollHandle, StatefulInteractiveElement,
    Styled, Subscription, Task, Window, actions, div, px,
};

use crate::BentermWindow;
use crate::name_editor::{NameEditor, NameEditorEvent};
use crate::sidebar;
use crate::terminal_view::hsla;
use crate::theme::CommandPaletteTheme;

actions!(
    pane_search,
    [
        /// Opens the search of all panes, or closes it if it is open.
        SearchAllPanes,
        SelectNextResult,
        SelectPreviousResult,
    ]
);

/// The key context of the search, which its bindings are limited to.
const KEY_CONTEXT: &str = "PaneSearch";

const WIDTH: f32 = 640.;
/// How far below the top of the window the search floats.
const TOP: f32 = 48.;
/// The most rows shown before the list scrolls.
const MAX_LIST_HEIGHT: f32 = 380.;

/// The most lines listed. More are counted, not listed.
const MOST_RESULTS: usize = 500;

/// How many characters before the first match a long line keeps.
const CONTEXT_BEFORE: usize = 24;

/// Binds Cmd-Shift-F, which works anywhere in the window, and the arrows
/// that move the selection while the search has the keyboard.
pub fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("cmd-shift-f", SearchAllPanes, Some(sidebar::KEY_CONTEXT)),
        KeyBinding::new("down", SelectNextResult, context),
        KeyBinding::new("up", SelectPreviousResult, context),
    ]);
}

/// A line found, as the list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneSearchResult {
    pub pane: PaneId,
    /// What the workspace, the tab and the pane are shown by.
    pub workspace: String,
    pub tab: String,
    pub pane_name: String,
    /// The line, counted as [`benterm_core::LineHit::line`] counts it.
    pub line: u64,
    /// What the line says, and where the matches are in it, in bytes.
    pub text: String,
    pub ranges: Vec<Range<usize>>,
}

/// A terminal to search, with the names its lines are listed under.
#[derive(Clone)]
pub(crate) struct SearchTarget {
    pub(crate) pane: PaneId,
    pub(crate) workspace: String,
    pub(crate) tab: String,
    pub(crate) pane_name: String,
    pub(crate) reader: TerminalReader,
}

/// Searches `targets` in their order, keeping the first
/// [`MOST_RESULTS`] lines and counting all. `None` once `stop` is set.
fn search_targets(
    targets: &[SearchTarget],
    query: &str,
    stop: &AtomicBool,
) -> Option<(Vec<PaneSearchResult>, usize)> {
    let mut results = Vec::new();
    let mut total = 0;
    let stopped = || stop.load(Ordering::Relaxed);
    for target in targets {
        let left = MOST_RESULTS - results.len().min(MOST_RESULTS);
        let found = target.reader.find_lines(query, false, left, &stopped);
        if stopped() {
            return None;
        }
        total += found.total;
        results.extend(found.hits.into_iter().map(|hit| PaneSearchResult {
            pane: target.pane,
            workspace: target.workspace.clone(),
            tab: target.tab.clone(),
            pane_name: target.pane_name.clone(),
            line: hit.line,
            text: hit.text,
            ranges: hit.ranges,
        }));
    }
    Some((results, total))
}

/// What a row shows of a line: a line whose first match is far from its
/// start is cut before the match, with `…` in place of what is cut. The
/// ranges move with the text.
pub fn shown_line(text: &str, ranges: &[Range<usize>]) -> (String, Vec<Range<usize>>) {
    let Some(first) = ranges.first() else {
        return (text.to_owned(), Vec::new());
    };
    let before = text[..first.start].char_indices().rev().nth(CONTEXT_BEFORE);
    let Some((cut, _)) = before else {
        return (text.to_owned(), ranges.to_vec());
    };
    // From the character after the one found, which leaves
    // `CONTEXT_BEFORE` characters before the match.
    let cut = cut + text[cut..].chars().next().map_or(0, char::len_utf8);
    const ELLIPSIS: &str = "…";
    let shown = format!("{ELLIPSIS}{}", &text[cut..]);
    let moved = ranges
        .iter()
        .map(|range| range.start - cut + ELLIPSIS.len()..range.end - cut + ELLIPSIS.len())
        .collect();
    (shown, moved)
}

/// What the search tells the window.
pub enum PaneSearchEvent {
    /// A line was chosen.
    Go { pane: PaneId, line: u64 },
    /// The search was closed without choosing.
    Dismissed,
}

/// The search as a view.
pub struct PaneSearch {
    targets: Arc<[SearchTarget]>,
    editor: Entity<NameEditor>,
    /// What the results are for, or are being looked for.
    query: String,
    results: Vec<PaneSearchResult>,
    /// How many lines were found in all, the ones not listed too.
    total: usize,
    searching: bool,
    /// Counted in the results.
    selected: usize,
    /// Set to stop the search that runs now.
    stop: Arc<AtomicBool>,
    search: Option<Task<()>>,
    theme: CommandPaletteTheme,
    scroll: ScrollHandle,
    _subscriptions: [Subscription; 2],
}

impl PaneSearch {
    fn new(targets: Vec<SearchTarget>, theme: CommandPaletteTheme, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            NameEditor::new("", theme.clone(), cx).with_placeholder("全部のペインの中身から探す")
        });
        let typed = cx.observe(&editor, |this, editor, cx| {
            let query = editor.read(cx).text().to_owned();
            if query != this.query {
                this.start(query, cx);
            }
        });
        let events = cx.subscribe(&editor, |this, _, event, cx| match event {
            NameEditorEvent::Confirmed(_) => this.go(this.selected, cx),
            NameEditorEvent::Cancelled => cx.emit(PaneSearchEvent::Dismissed),
        });
        Self {
            targets: targets.into(),
            editor,
            query: String::new(),
            results: Vec::new(),
            total: 0,
            searching: false,
            selected: 0,
            stop: Arc::new(AtomicBool::new(false)),
            search: None,
            theme,
            scroll: ScrollHandle::new(),
            _subscriptions: [typed, events],
        }
    }

    /// Stops the search that runs, and starts one for `query`.
    fn start(&mut self, query: String, cx: &mut Context<Self>) {
        self.stop.store(true, Ordering::Relaxed);
        self.query = query.clone();
        self.selected = 0;
        self.scroll.scroll_to_item(0);
        if query.is_empty() {
            self.results.clear();
            self.total = 0;
            self.searching = false;
            self.search = None;
            cx.notify();
            return;
        }
        self.searching = true;
        let stop = Arc::new(AtomicBool::new(false));
        self.stop = Arc::clone(&stop);
        let targets = Arc::clone(&self.targets);
        self.search = Some(cx.spawn(async move |this, cx| {
            let looked_for = query.clone();
            let found = cx
                .background_spawn(async move { search_targets(&targets, &looked_for, &stop) })
                .await;
            let Some((results, total)) = found else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.query != query {
                    return;
                }
                this.results = results;
                this.total = total;
                this.searching = false;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The lines found for what is typed now, in the order of the
    /// workspaces, the tabs and the panes, and of the lines in each.
    pub fn results(&self) -> &[PaneSearchResult] {
        &self.results
    }

    /// What was typed.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Whether the panes are being searched for what is typed now.
    pub fn is_searching(&self) -> bool {
        self.searching
    }

    /// Which of the lines Enter goes to, if any is listed.
    pub fn selected(&self) -> Option<usize> {
        let count = self.results.len();
        (count > 0).then(|| self.selected.min(count - 1))
    }

    /// The sentence under the field, if any.
    pub fn message(&self) -> Option<String> {
        if self.query.is_empty() {
            return None;
        }
        if self.searching {
            return Some("探しています…".to_owned());
        }
        if self.results.is_empty() {
            return Some("見つかりません".to_owned());
        }
        (self.total > self.results.len()).then(|| {
            format!(
                "{} 行のうち、最初の {} 行を出しています",
                self.total,
                self.results.len()
            )
        })
    }

    /// The field for what is typed.
    pub fn editor(&self) -> &Entity<NameEditor> {
        &self.editor
    }

    /// Goes to the line at `index`, if it is listed.
    fn go(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.searching {
            return;
        }
        if let Some(result) = self.results.get(index) {
            cx.emit(PaneSearchEvent::Go {
                pane: result.pane,
                line: result.line,
            });
        }
    }

    fn select_next(&mut self, _: &SelectNextResult, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(selected) = self.selected() {
            self.select((selected + 1).min(self.results.len() - 1), cx);
        }
    }

    fn select_previous(
        &mut self,
        _: &SelectPreviousResult,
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

    fn line(&self, result: &PaneSearchResult) -> gpui::Div {
        let theme = &self.theme;
        let (text, ranges) = shown_line(&result.text, &result.ranges);
        let mut line = div().flex().truncate();
        let mut cursor = 0;
        for range in ranges {
            if range.start > cursor {
                line = line.child(text[cursor..range.start].to_owned());
            }
            line = line.child(
                div()
                    .text_color(hsla(theme.accent))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text[range.clone()].to_owned()),
            );
            cursor = range.end;
        }
        if cursor < text.len() {
            line = line.child(text[cursor..].to_owned());
        }
        line
    }

    fn row(
        &self,
        index: usize,
        result: &PaneSearchResult,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = &self.theme;
        let place = format!(
            "{} › {} › {}",
            result.workspace, result.tab, result.pane_name
        );
        div()
            .id(("pane-search-result", index))
            .debug_selector(|| format!("pane-search-result-{index}"))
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
            .child(self.line(result))
            .child(
                div()
                    .truncate()
                    .text_size(px(crate::theme::small_text(theme.font_size)))
                    .text_color(hsla(theme.secondary_text))
                    .child(place),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.go(index, cx)),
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
            .child(hint("↩", "Go"))
            .child(hint("Esc", "Close"))
    }
}

impl EventEmitter<PaneSearchEvent> for PaneSearch {}

impl Render for PaneSearch {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.selected();
        let theme = self.theme.clone();
        let results = self.results.clone();
        let rows: Vec<_> = results
            .iter()
            .enumerate()
            .map(|(index, result)| {
                self.row(index, result, selected == Some(index), cx)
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
            .id("pane-search")
            .debug_selector(|| "pane-search".into())
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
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
                    .flex()
                    .px_3()
                    .py_2()
                    .bg(hsla(theme.input_background))
                    .border_b_1()
                    .border_color(hsla(theme.input_border))
                    .child(self.editor.clone()),
            )
            .children(message)
            .when(!rows.is_empty(), |search| {
                search.child(
                    div()
                        .id("pane-search-results")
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

/// The search while it is open in a window.
pub(crate) struct OpenPaneSearch {
    view: Entity<PaneSearch>,
    _subscriptions: [Subscription; 2],
}

impl BentermWindow {
    /// The search of all panes, while it is open.
    pub fn pane_search(&self) -> Option<Entity<PaneSearch>> {
        self.pane_search.as_ref().map(|open| open.view.clone())
    }

    /// The terminals of every pane of every tab of every workspace, in
    /// the order of the workspaces, the tabs and the panes.
    fn search_targets(&self, cx: &App) -> Vec<SearchTarget> {
        let mut targets = Vec::new();
        for workspace in self.workspaces.iter() {
            let workspace_name = self.workspace_label(workspace.id(), cx).unwrap_or_default();
            let tabs = workspace.content().tabs.read(cx);
            for tab in tabs.tabs() {
                let Some(grid) = tabs.grid(tab) else {
                    continue;
                };
                let tab_name = tabs.label(tab, cx);
                let grid = grid.read(cx);
                for pane in grid.panes() {
                    let Some(terminal) = grid.terminal(pane) else {
                        continue;
                    };
                    targets.push(SearchTarget {
                        pane,
                        workspace: workspace_name.clone(),
                        tab: tab_name.clone(),
                        pane_name: grid
                            .short_name(pane, cx)
                            .unwrap_or_else(|| crate::tab_group::UNTITLED.to_owned()),
                        reader: terminal.read(cx).terminal_reader(),
                    });
                }
            }
        }
        targets
    }

    /// Opens the search and gives it the keyboard, or closes it if it is
    /// open.
    pub(crate) fn toggle_pane_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane_search.is_some() {
            self.close_pane_search(window, cx);
            return;
        }
        self.close_command_palette(None, window, cx);
        let targets = self.search_targets(cx);
        let theme = self.settings.theme().command_palette.clone();
        let view = cx.new(|cx| PaneSearch::new(targets, theme, cx));
        let events = cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
            PaneSearchEvent::Go { pane, line } => {
                let (pane, line) = (*pane, *line);
                this.close_pane_search(window, cx);
                this.show_line_of_pane(pane, line, window, cx);
            }
            PaneSearchEvent::Dismissed => this.close_pane_search(window, cx),
        });
        let focus = view.read(cx).editor.read(cx).focus_handle().clone();
        let search = view.entity_id();
        // The keyboard went somewhere else, such as a pane that was
        // clicked; the search goes away.
        let blur = cx.on_blur(&focus, window, move |this, _, cx| {
            if this
                .pane_search
                .as_ref()
                .is_some_and(|open| open.view.entity_id() == search)
            {
                this.pane_search = None;
                cx.notify();
            }
        });
        self.pane_search = Some(OpenPaneSearch {
            view,
            _subscriptions: [events, blur],
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Closes the search and gives the keyboard back to the focused pane
    /// of the selected tab, or to the peek it was opened over.
    pub(crate) fn close_pane_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.pane_search.take() else {
            return;
        };
        // What runs now is stopped.
        open.view.update(cx, |search, _| {
            search.stop.store(true, Ordering::Relaxed);
        });
        if !self.focus_peek(window, cx) {
            self.focus_selected(window, cx);
        }
        cx.notify();
    }

    /// Goes to `pane` and shows its `line`, if the pane is still open.
    fn show_line_of_pane(
        &mut self,
        pane: PaneId,
        line: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.show_pane(pane, window, cx) {
            return;
        }
        let terminal = self.place_of(pane, cx).and_then(|(workspace, tab)| {
            let tabs = self.workspace_tabs(workspace)?;
            let grid = tabs.read(cx).grid(tab)?.clone();
            grid.read(cx).terminal(pane).cloned()
        });
        if let Some(terminal) = terminal {
            terminal.update(cx, |view, cx| view.show_line(line, cx));
        }
    }

    /// The search floating over the top of the window, while it is open.
    pub(crate) fn pane_search_overlay(&self) -> Option<impl IntoElement + use<>> {
        let terminal_bg = self.settings.theme().terminal.background;
        self.pane_search.as_ref().map(|open| {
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
