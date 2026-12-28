//! The line that writes a local issue down from anywhere in the window:
//! Capture Issue opens it over the window, as the command palette is.
//! Enter saves the title as an issue without a priority, which waits
//! under Inbox, and the line stays open for the next one.
//!
//! The repository is that of the focused pane, and Up and Down choose
//! another of those the list of local issues has together: those of
//! `[auto_issues]` and of the open workspaces. Without one nothing is
//! saved until one is chosen. What a title may be is decided in
//! `benterm_task`'s `issue_capture`.

use std::path::{Path, PathBuf};

use benterm_task::{LocalIssueChange, captured_issue, change_local_issues, issue_repositories};
use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, KeyBinding, MouseButton, ParentElement, Render, Styled, Subscription, Window,
    actions, div, px,
};

use crate::BentermWindow;
use crate::issue_graph_view::EpicReader;
use crate::local_issues::{LocalEpicReader, local_root};
use crate::name_editor::{NameEditor, NameEditorEvent};
use crate::sidebar;
use crate::sidebar_rows::repository_name;
use crate::terminal_view::hsla;
use crate::theme::CommandPaletteTheme;

actions!(
    main_view,
    [
        /// Opens a line over the window to write a local issue down.
        CaptureIssue,
    ]
);

actions!(issue_capture, [NextRepository, PreviousRepository]);

const KEY_CONTEXT: &str = "IssueCapture";
const WIDTH: f32 = 520.;
/// How far below the top of the window the line floats, as the palette.
const TOP: f32 = 48.;

/// Binds Cmd-Alt-I, which works anywhere in the window, and the arrows
/// that choose the repository while the line has the keyboard.
pub fn bind_keys(cx: &mut App) {
    // Over the arrows of the field, which has one line only.
    let arrows = Some("IssueCapture > NameEditor");
    cx.bind_keys([
        KeyBinding::new("cmd-alt-i", CaptureIssue, Some(sidebar::KEY_CONTEXT)),
        KeyBinding::new("down", NextRepository, arrows),
        KeyBinding::new("up", PreviousRepository, arrows),
    ]);
}

/// What the line tells the window.
pub enum IssueCaptureEvent {
    /// An issue was saved in the repository whose main checkout this is.
    Saved(PathBuf),
    Dismissed,
}

/// The line, as a view.
pub struct IssueCapture {
    editor: Entity<NameEditor>,
    /// The main checkouts to choose from, in the order of the list.
    repositories: Vec<PathBuf>,
    /// Counted in `repositories`.
    selected: Option<usize>,
    /// Whether the repositories are still being found.
    finding: bool,
    /// What the last save made.
    notice: Option<String>,
    error: Option<String>,
    saving: bool,
    theme: CommandPaletteTheme,
    _events: Subscription,
}

/// What was found of the repositories when the line opened.
pub(crate) struct FoundRepositories {
    pub(crate) repositories: Vec<PathBuf>,
    /// The main checkout of the repository of the focused pane.
    pub(crate) current: Option<PathBuf>,
}

fn main_checkout(reader: &LocalEpicReader, directory: &Path) -> Result<PathBuf, String> {
    let repository = reader
        .repository_from_dir(directory)
        .map_err(|error| error.to_string())?;
    local_root(&repository)
        .map(Path::to_path_buf)
        .ok_or_else(|| format!("{repository} is not a local directory"))
}

/// The repositories of `listed` and `workspaces` as the list of local
/// issues has them together, and that of `current`, the directory of
/// the focused pane. It runs git, so it is not for the main thread.
pub(crate) fn find_repositories(
    listed: &[PathBuf],
    workspaces: &[PathBuf],
    current: Option<&Path>,
) -> FoundRepositories {
    let reader = LocalEpicReader::default();
    let found = issue_repositories(listed, workspaces, |directory| {
        main_checkout(&reader, directory)
    });
    let current = current
        .and_then(|directory| main_checkout(&reader, directory).ok())
        .map(|root| root.canonicalize().unwrap_or(root));
    FoundRepositories {
        repositories: found
            .repositories
            .into_iter()
            .map(|repository| repository.root)
            .collect(),
        current,
    }
}

impl IssueCapture {
    fn new(theme: CommandPaletteTheme, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| NameEditor::new("", theme.clone(), cx));
        let events = cx.subscribe(&editor, |this, _, event, cx| match event {
            NameEditorEvent::Confirmed(text) => this.save(text.clone(), cx),
            NameEditorEvent::Cancelled => cx.emit(IssueCaptureEvent::Dismissed),
        });
        Self {
            editor,
            repositories: Vec::new(),
            selected: None,
            finding: true,
            notice: None,
            error: None,
            saving: false,
            theme,
            _events: events,
        }
    }

    fn take_found(&mut self, found: FoundRepositories, cx: &mut Context<Self>) {
        self.finding = false;
        self.repositories = found.repositories;
        self.selected = found
            .current
            .and_then(|current| self.repositories.iter().position(|root| *root == current));
        cx.notify();
    }

    /// The text of the field.
    pub fn text(&self, cx: &App) -> String {
        self.editor.read(cx).text().to_owned()
    }

    /// The main checkout of the repository an issue is saved in, once
    /// one is chosen.
    pub fn repository(&self) -> Option<&Path> {
        self.repositories.get(self.selected?).map(PathBuf::as_path)
    }

    /// The main checkouts to choose from.
    pub fn repositories(&self) -> &[PathBuf] {
        &self.repositories
    }

    /// What the last save made.
    pub fn notice(&self) -> Option<String> {
        self.notice.clone()
    }

    pub fn error(&self) -> Option<String> {
        self.error.clone()
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus_handle().clone()
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.repositories.len() {
            self.selected = Some(index);
            self.error = None;
            cx.notify();
        }
    }

    fn next(&mut self, _: &NextRepository, _: &mut Window, cx: &mut Context<Self>) {
        let count = self.repositories.len();
        if count > 0 {
            self.choose(self.selected.map_or(0, |at| (at + 1) % count), cx);
        }
    }

    fn previous(&mut self, _: &PreviousRepository, _: &mut Window, cx: &mut Context<Self>) {
        let count = self.repositories.len();
        if count > 0 {
            self.choose(
                self.selected
                    .map_or(count - 1, |at| (at + count - 1) % count),
                cx,
            );
        }
    }

    fn save(&mut self, text: String, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let issue = match captured_issue(&text, None) {
            Ok(issue) => issue,
            Err(problem) => {
                self.error = Some(problem.japanese());
                return cx.notify();
            }
        };
        let Some(root) = self.repository().map(Path::to_path_buf) else {
            self.error = Some(if self.finding {
                "リポジトリを探しています。見つかるまで待ってから保存してください。".to_owned()
            } else {
                "保存するリポジトリを ↑ ↓ で選んでください。".to_owned()
            });
            return cx.notify();
        };
        self.saving = true;
        self.error = None;
        cx.notify();
        let into = root.clone();
        let made = cx.background_spawn(async move {
            change_local_issues(&into, LocalIssueChange::Create(issue))
        });
        cx.spawn(async move |this, cx| {
            let made = made.await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match made {
                    Ok(made) => {
                        this.notice = Some(format!(
                            "#{} を {} に保存しました。続けて書けます。",
                            made.number,
                            repository_name(&root)
                        ));
                        // What was typed since stays.
                        if this.editor.read(cx).text() == text {
                            this.editor.update(cx, |editor, cx| editor.clear(cx));
                        }
                        cx.emit(IssueCaptureEvent::Saved(root));
                    }
                    Err(error) => {
                        this.error = Some(format!("保存できませんでした。{error}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn repository_row(
        &self,
        index: usize,
        root: &Path,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = &self.theme;
        let selected = self.selected == Some(index);
        div()
            .id(("issue-capture-repository", index))
            .debug_selector(|| format!("issue-capture-repository-{index}"))
            .flex()
            .items_center()
            .gap_2()
            .mx_1()
            .px(px(10.))
            .py(px(4.))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .cursor_pointer()
            .when(selected, |row| {
                row.bg(hsla(theme.selected_background))
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .when(!selected, |row| {
                row.hover(|row| row.bg(hsla(theme.selected_background)))
            })
            .child(if selected { "●" } else { "○" })
            .child(div().truncate().child(repository_name(root)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.choose(index, cx)),
            )
    }
}

impl EventEmitter<IssueCaptureEvent> for IssueCapture {}

impl Render for IssueCapture {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme.clone();
        let small = crate::theme::small_text(theme.font_size);
        let label = |text: &'static str| {
            div()
                .px_3()
                .pt(px(8.))
                .pb(px(2.))
                .text_size(px(small))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(theme.secondary_text))
                .child(text)
        };
        let repositories: Vec<_> = self
            .repositories
            .clone()
            .iter()
            .enumerate()
            .map(|(index, root)| self.repository_row(index, root, cx).into_any_element())
            .collect();
        let none = (repositories.is_empty()).then(|| {
            div()
                .px_3()
                .py(px(4.))
                .text_color(hsla(theme.secondary_text))
                .child(if self.finding {
                    "リポジトリを探しています…"
                } else {
                    "選べるリポジトリがありません。git リポジトリのワークスペースを開くか、[auto_issues] に足してください。"
                })
        });
        let status = match (&self.error, &self.notice, self.saving) {
            (Some(error), _, _) => Some((error.clone(), theme.error)),
            (None, _, true) => Some(("保存しています…".to_owned(), theme.secondary_text)),
            (None, Some(notice), false) => Some((notice.clone(), theme.secondary_text)),
            (None, None, false) => None,
        };
        div()
            .id("issue-capture")
            .debug_selector(|| "issue-capture".into())
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::next))
            .on_action(cx.listener(Self::previous))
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
            .child(label("Issue を書き留める（タイトル）"))
            .child(
                div()
                    .flex()
                    .mx_3()
                    .px_2()
                    .py(px(6.))
                    .bg(hsla(theme.input_background))
                    .border_1()
                    .border_color(hsla(theme.input_border))
                    .rounded(px(crate::theme::RADIUS_CONTROL))
                    .child(self.editor.clone()),
            )
            .children(status.map(|(text, color)| {
                div()
                    .id("issue-capture-status")
                    .debug_selector(|| "issue-capture-status".into())
                    .px_3()
                    .pt(px(4.))
                    .text_size(px(small))
                    .text_color(hsla(color))
                    .child(text)
            }))
            .child(label("リポジトリ（↑ ↓ で選ぶ）"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .pb_1()
                    .children(repositories)
                    .children(none),
            )
            .child(
                div()
                    .px_3()
                    .py(px(6.))
                    .bg(hsla(theme.input_background))
                    .border_t_1()
                    .border_color(crate::design::subtle_border(
                        theme.border,
                        theme.input_background,
                    ))
                    .text_size(px(small))
                    .text_color(hsla(theme.secondary_text))
                    .child("↩ で保存して続けて書く · Esc で閉じる"),
            )
    }
}

/// The line while it is open in a window.
pub(crate) struct OpenCapture {
    view: Entity<IssueCapture>,
    /// What had the keyboard before, which gets it back.
    before: Option<FocusHandle>,
    _subscriptions: [Subscription; 2],
}

impl BentermWindow {
    /// The line that writes an issue down, while it is open.
    pub fn issue_capture(&self) -> Option<Entity<IssueCapture>> {
        self.capture.as_ref().map(|open| open.view.clone())
    }

    /// Opens the line and gives it the keyboard; an open one gets the
    /// keyboard again.
    pub fn open_issue_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = &self.capture {
            let focus = open.view.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            return;
        }
        if self.palette.is_some() {
            self.close_command_palette(None, window, cx);
        }
        let before = window.focused(cx);
        let theme = self.settings.theme().command_palette.clone();
        let view = cx.new(|cx| IssueCapture::new(theme, cx));
        let (listed, workspaces) = self.local_issue_folders(cx);
        let current = self.workspace_directory(self.selected_workspace(), cx);
        let found = cx.background_spawn(async move {
            find_repositories(&listed, &workspaces, current.as_deref())
        });
        let weak = view.downgrade();
        cx.spawn(async move |_, cx| {
            let found = found.await;
            let _ = weak.update(cx, |view, cx| view.take_found(found, cx));
        })
        .detach();
        let events = cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
            IssueCaptureEvent::Saved(_) => this.local_issues_changed(cx),
            IssueCaptureEvent::Dismissed => this.close_issue_capture(window, cx),
        });
        let focus = view.read(cx).focus_handle(cx);
        let id = view.entity_id();
        // The keyboard went somewhere else, such as a pane that was
        // clicked; the line goes away, and what was typed with it.
        let blur = cx.on_blur(&focus, window, move |this, _, cx| {
            if this
                .capture
                .as_ref()
                .is_some_and(|open| open.view.entity_id() == id)
            {
                this.capture = None;
                cx.notify();
            }
        });
        self.capture = Some(OpenCapture {
            view,
            before,
            _subscriptions: [events, blur],
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Closes the line and gives the keyboard back to what had it.
    pub(crate) fn close_issue_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.capture.take() else {
            return;
        };
        match open.before {
            Some(before) => window.focus(&before, cx),
            None => {
                if !self.focus_peek(window, cx) {
                    self.focus_selected(window, cx);
                }
            }
        }
        cx.notify();
    }

    /// The line floating over the top of the window, while it is open.
    pub(crate) fn issue_capture_overlay(&self) -> Option<impl IntoElement> {
        let terminal_bg = self.settings.theme().terminal.background;
        self.capture.as_ref().map(|open| {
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
