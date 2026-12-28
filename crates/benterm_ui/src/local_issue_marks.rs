//! What the user confirms before a local issue is marked for Benterm to
//! take up: the marks and what they do, and the title, the description
//! and the blockers of the issue, all of it and as they were read.
//!
//! The file of the issues is in the repository, where an agent can write
//! it. So what was shown here is what is kept with the marks, and not
//! what the file says by the time the user confirms.
//!
//! This view and the buttons of the Issues tab are the only way to a
//! mark: the socket API and the command line have none.

use std::path::Path;

use benterm_core::Rgb;
use benterm_task::{InGit, LocalIssue, Mark, MarkedIssue, MarkedPart};
use gpui::prelude::FluentBuilder;
use gpui::{
    App, ClickEvent, Context, EventEmitter, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, KeyBinding, ParentElement, Render, ScrollHandle, StatefulInteractiveElement,
    Styled, Window, actions, div, px,
};

use crate::terminal_view::hsla;
use crate::theme::CommandPaletteTheme;

actions!(
    local_issue_marks,
    [
        ConfirmMarks,
        CancelMarks,
        /// Presses the button that has the keyboard.
        PressMarkButton,
        NextMarkButton,
        ScrollMarksUp,
        ScrollMarksDown,
        ScrollMarksPageUp,
        ScrollMarksPageDown,
    ]
);

const KEY_CONTEXT: &str = "LocalIssueMarks";
const WIDTH: f32 = 520.;
/// How far an arrow key scrolls.
const LINE: f32 = 40.;

pub fn bind_keys(cx: &mut App) {
    let form = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("cmd-enter", ConfirmMarks, form),
        KeyBinding::new("escape", CancelMarks, form),
        KeyBinding::new("enter", PressMarkButton, form),
        KeyBinding::new("tab", NextMarkButton, form),
        // There are two buttons, so the one before is the next one.
        KeyBinding::new("shift-tab", NextMarkButton, form),
        KeyBinding::new("up", ScrollMarksUp, form),
        KeyBinding::new("down", ScrollMarksDown, form),
        KeyBinding::new("pageup", ScrollMarksPageUp, form),
        KeyBinding::new("pagedown", ScrollMarksPageDown, form),
    ]);
}

/// The name of a mark without the `benterm:` that all of them have.
pub(crate) fn short_name(mark: Mark) -> &'static str {
    let name = mark.name();
    name.strip_prefix("benterm:").unwrap_or(name)
}

pub(crate) fn names(marks: &[Mark]) -> String {
    let names: Vec<&str> = marks.iter().copied().map(short_name).collect();
    names.join("、")
}

pub(crate) fn part_name(part: MarkedPart) -> &'static str {
    match part {
        MarkedPart::Title => "タイトル",
        MarkedPart::Description => "説明",
        MarkedPart::BlockedBy => "先に終える Issue",
    }
}

fn what_it_does(mark: Mark) -> &'static str {
    match mark {
        Mark::Plan => "調査だけをして、結果と直し方の案を残します。コードは変えません。",
        Mark::Implement => "計画を出し、承認を得てから実装します。",
        Mark::Auto => "計画のあと、承認を待たずに実装します。",
        Mark::Heavy => "重い作業用のロールを使います。",
        Mark::Proposal => "Benterm の提案であることを示します。付いている間は着手しません。",
    }
}

/// The line to add to `repositories` of `[auto_issues]` for the
/// repository whose main checkout is `root`.
pub fn line_to_list(root: &Path) -> String {
    format!(
        "{{ path = {:?}, role = \"ロールの名前\" }}",
        root.display().to_string()
    )
}

/// What the Issues tab says of a repository that is not in
/// `[auto_issues]`, in place of the buttons of the marks.
pub(crate) const NOT_LISTED: &str = "このリポジトリは自動で着手する対象ではないので、\
    ラベルを付けても効きません。対象にするには、設定ファイルの [auto_issues] の \
    repositories に次の行を足してください。";

/// What it says after the line.
pub(crate) const LEFT_OUT: &str =
    "設定に書いたのに対象にならないときは、ウィンドウの下の Config file の帯に理由が出ます。";

/// Why an issue that had the tasks `ids` is not taken up.
pub(crate) fn had_tasks(ids: &[u64]) -> String {
    let ids: Vec<String> = ids.iter().map(u64::to_string).collect();
    format!(
        "この Issue からは一度タスクを作ったので（タスク {}）、ラベルを付けても着手しません。\
         やり直すときは、新しい Issue を作ってください。",
        ids.join(", ")
    )
}

/// `text` with the characters that do not show, or that turn the text
/// around them, written as their number: what is confirmed is what is
/// seen.
pub fn shown_whole(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for ch in text.replace("\r\n", "\n").chars() {
        let hidden = (ch.is_control() && !matches!(ch, '\n' | '\t'))
            || crate::agents::changes_direction(ch)
            || matches!(
                ch,
                '\u{200b}' | '\u{2028}' | '\u{2029}' | '\u{2060}' | '\u{feff}' | '\u{e0000}'
                    ..='\u{e007f}'
            );
        if hidden {
            shown.push_str(&format!("⟨U+{:04X}⟩", u32::from(ch)));
        } else {
            shown.push(ch);
        }
    }
    shown
}

/// What the user is asked to confirm.
pub(crate) struct MarksToConfirm {
    /// The issue as it was read when the question was asked.
    pub(crate) issue: LocalIssue,
    /// Every mark the issue is to have, also those it has already.
    pub(crate) marks: Vec<Mark>,
    /// Its blockers, each as a line.
    pub(crate) blockers: Vec<String>,
    /// The marks it had, when it has changed since.
    pub(crate) before: Option<MarkedIssue>,
    /// The ids of the tasks it had.
    pub(crate) tasks: Vec<u64>,
}

pub enum MarkFormEvent {
    Confirmed,
    Cancelled,
}

pub struct LocalIssueMarkForm {
    asked: MarksToConfirm,
    /// What git does with the issues file, or why that is not known.
    /// Nothing is confirmed before it is there.
    in_git: Option<Result<InGit, String>>,
    error: Option<String>,
    busy: bool,
    theme: CommandPaletteTheme,
    warning: Rgb,
    scroll: ScrollHandle,
    /// The view itself, where the keyboard is first: Enter held down on
    /// the button that opened it confirms nothing.
    focus: FocusHandle,
    cancel: FocusHandle,
    confirm: FocusHandle,
}

impl EventEmitter<MarkFormEvent> for LocalIssueMarkForm {}

impl LocalIssueMarkForm {
    pub(crate) fn new(
        asked: MarksToConfirm,
        theme: CommandPaletteTheme,
        warning: Rgb,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            asked,
            in_git: None,
            error: None,
            busy: false,
            theme,
            warning,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            cancel: cx.focus_handle(),
            confirm: cx.focus_handle(),
        }
    }

    pub fn issue(&self) -> &LocalIssue {
        &self.asked.issue
    }

    pub fn marks(&self) -> &[Mark] {
        &self.asked.marks
    }

    /// What git does with the issues file, once that has been looked up.
    pub fn in_git(&self) -> Option<&Result<InGit, String>> {
        self.in_git.as_ref()
    }

    pub(crate) fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    pub(crate) fn set_in_git(&mut self, found: Result<InGit, String>, cx: &mut Context<Self>) {
        self.in_git = Some(found);
        cx.notify();
    }

    pub(crate) fn failed(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error);
        self.busy = false;
        cx.notify();
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.in_git.is_none() {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.emit(MarkFormEvent::Confirmed);
        cx.notify();
    }

    fn press(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.confirm.is_focused(window) {
            self.confirm(cx);
        } else if self.cancel.is_focused(window) {
            cx.emit(MarkFormEvent::Cancelled);
        }
    }

    fn step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = if self.cancel.is_focused(window) {
            &self.confirm
        } else {
            &self.cancel
        };
        window.focus(next, cx);
        cx.notify();
    }

    /// Scrolls by `pixels`, down when they are more than none.
    fn scroll_by(&mut self, pixels: f32, cx: &mut Context<Self>) {
        let mut offset = self.scroll.offset();
        offset.y = (offset.y - px(pixels)).clamp(-self.scroll.max_offset().y, px(0.));
        self.scroll.set_offset(offset);
        cx.notify();
    }

    fn page(&self) -> f32 {
        (f32::from(self.scroll.bounds().size.height) - LINE).max(LINE)
    }

    /// A part of the issue under its name, with what it was before when
    /// it has changed since the issue was marked.
    fn part(&self, part: MarkedPart, text: String, before: Option<String>) -> impl IntoElement {
        let theme = &self.theme;
        let name = match part {
            MarkedPart::Title => "mark-form-title",
            MarkedPart::Description => "mark-form-description",
            MarkedPart::BlockedBy => "mark-form-blocked-by",
        };
        let heading = |text: String| {
            div()
                .text_size(px(crate::theme::small_text(theme.font_size)))
                .text_color(hsla(theme.secondary_text))
                .child(text)
        };
        let text_box = |text: String| {
            div()
                .px(px(8.))
                .py(px(4.))
                .rounded(px(crate::theme::RADIUS_CONTROL))
                .bg(hsla(theme.input_background))
                .border_1()
                .border_color(hsla(theme.input_border))
                .child(text)
        };
        div()
            .debug_selector(move || name.into())
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(heading(part_name(part).to_owned()))
            .child(text_box(text).when(before.is_some(), |el| el.border_color(hsla(self.warning))))
            .children(before.map(|before| {
                div()
                    .debug_selector(move || format!("{name}-before"))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(heading(format!("{}（前に確かめたもの）", part_name(part))))
                    .child(text_box(before).text_color(hsla(theme.secondary_text)))
            }))
    }

    fn warning(
        &self,
        name: &'static str,
        heading: &'static str,
        text: String,
    ) -> impl IntoElement + use<> {
        div()
            .debug_selector(move || name.into())
            .flex_none()
            .px(px(8.))
            .py(px(6.))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(self.warning))
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(self.warning))
                    .child(heading),
            )
            .child(text)
    }

    /// What is to be known before the issue is marked, of the file it is
    /// in.
    fn git_warning(&self) -> Option<impl IntoElement + use<>> {
        const EXCLUDE: &str = ".git/info/exclude に /.benterm/issues.json の行を足すと、\
                               .gitignore を変えずに無視できます。";
        let (heading, text) = match self.in_git.as_ref()? {
            Ok(InGit::Ignored) => return None,
            Ok(InGit::Tracked) => (
                "Issue のファイルが git で管理されています",
                format!(
                    "Issue の内容がコミットに入り、リポジトリを読める人に見えます。\
                     git rm --cached .benterm/issues.json で管理から外してください。{EXCLUDE}"
                ),
            ),
            Ok(InGit::NotIgnored) => (
                "Issue のファイルが git で無視されていません",
                format!("誤ってコミットされることがあります。{EXCLUDE}"),
            ),
            Err(why) => (
                "Issue のファイルが git で無視されているかを確かめられませんでした",
                why.clone(),
            ),
        };
        Some(self.warning("mark-form-git", heading, text))
    }

    fn button(
        &self,
        name: &'static str,
        label: &'static str,
        focus: &FocusHandle,
        filled: bool,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = &self.theme;
        div()
            .id(name)
            .debug_selector(move || name.into())
            .track_focus(focus)
            .flex_none()
            .px(px(12.))
            .py(px(3.))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .border_1()
            .cursor_pointer()
            .map(|button| {
                if filled {
                    button
                        .bg(hsla(theme.accent))
                        .border_color(hsla(theme.accent))
                        .text_color(hsla(theme.input_background))
                        .font_weight(FontWeight::SEMIBOLD)
                        .focus(|button| button.border_color(hsla(theme.text)))
                } else {
                    button
                        .bg(hsla(theme.input_background))
                        .border_color(hsla(theme.input_border))
                        .hover(|button| button.bg(hsla(theme.selected_background)))
                        .focus(|button| button.border_color(hsla(theme.accent)))
                }
            })
            .child(label)
    }

    fn body(&self) -> impl IntoElement + use<> {
        let theme = &self.theme;
        let MarksToConfirm {
            issue,
            marks,
            blockers,
            before,
            tasks,
        } = &self.asked;
        let changed = before
            .as_ref()
            .map(|before| before.changed(issue))
            .unwrap_or_default();
        let before = |part: MarkedPart| {
            let before = before.as_ref().filter(|_| changed.contains(&part))?;
            Some(match part {
                MarkedPart::Title => shown_whole(&before.title),
                MarkedPart::Description => description_text(before.description.as_deref()),
                MarkedPart::BlockedBy => {
                    let numbers = before.blocked_by.iter().map(|n| format!("#{n}"));
                    lines_or_none(numbers.collect())
                }
            })
        };
        div()
            .id("mark-form-body")
            .debug_selector(|| "mark-form-body".into())
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(16.))
            .py(px(12.))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("#{} にラベルを付ける", issue.number)),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .children(marks.iter().map(|mark| {
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(84.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(short_name(*mark)),
                            )
                            .child(div().flex_1().min_w_0().child(what_it_does(*mark)))
                    })),
            )
            .when(marks.contains(&Mark::Auto), |el| {
                el.child(
                    self.warning(
                        "mark-form-auto",
                        "承認を待たずに実装します",
                        "設定で承認なしを許したリポジトリでは、計画のあと、承認を待たずに\
                     コードを変え始めます。許していないリポジトリでは implement と同じ扱いです。\
                     plan か implement も付いているときは、そちらに合わせます。"
                            .to_owned(),
                    ),
                )
            })
            .child(self.warning(
                "mark-form-bots",
                "受け持つ Bot に渡します",
                "Ready になると、このリポジトリを受け持つ Bot に渡します。plan では Bot が調べて\
                 結果と直し方の案を判断待ちの一覧に残し、作業者は起動しません。implement では、\
                 Bot の計画を判断待ちの一覧で承認してから作業者が起動します。\
                 受け持つ Bot がないときは、Progress の一覧に出すだけです。"
                    .to_owned(),
            ))
            .when(!tasks.is_empty(), |el| {
                el.child(self.warning(
                    "mark-form-had-tasks",
                    "ラベルを付けても着手しません",
                    had_tasks(tasks),
                ))
            })
            .children(self.git_warning())
            .child(
                div()
                    .flex_none()
                    .text_color(hsla(theme.secondary_text))
                    .child("次の内容でラベルを付けます。あとでどれかが変わると、ラベルは無効になります。"),
            )
            .child(self.part(
                MarkedPart::Title,
                shown_whole(&issue.title),
                before(MarkedPart::Title),
            ))
            .child(self.part(
                MarkedPart::Description,
                description_text(issue.description.as_deref()),
                before(MarkedPart::Description),
            ))
            .child(self.part(
                MarkedPart::BlockedBy,
                lines_or_none(blockers.clone()),
                before(MarkedPart::BlockedBy),
            ))
    }
}

fn description_text(description: Option<&str>) -> String {
    description.map_or_else(|| "なし".to_owned(), shown_whole)
}

fn lines_or_none(lines: Vec<String>) -> String {
    if lines.is_empty() {
        "なし".to_owned()
    } else {
        lines.join("\n")
    }
}

impl Render for LocalIssueMarkForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        let ready = self.in_git.is_some() && !self.busy;
        let hint = if self.in_git.is_none() {
            "git の状態を確かめています…"
        } else if self.busy {
            "記録しています…"
        } else {
            "↑↓ でスクロール · Esc で閉じる"
        };
        let cancel = self
            .button("mark-form-cancel", "キャンセル", &self.cancel, false)
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(MarkFormEvent::Cancelled)));
        let confirm = self
            .button(
                "mark-form-confirm",
                "ラベルを付ける  ⌘↵",
                &self.confirm,
                true,
            )
            .when(!ready, |button| button.opacity(0.5))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.confirm(cx)));
        div()
            .id("mark-form")
            .debug_selector(|| "mark-form".into())
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ConfirmMarks, _, cx| this.confirm(cx)))
            .on_action(cx.listener(|_, _: &CancelMarks, _, cx| cx.emit(MarkFormEvent::Cancelled)))
            .on_action(cx.listener(|this, _: &PressMarkButton, window, cx| this.press(window, cx)))
            .on_action(cx.listener(|this, _: &NextMarkButton, window, cx| this.step(window, cx)))
            .on_action(cx.listener(|this, _: &ScrollMarksUp, _, cx| this.scroll_by(-LINE, cx)))
            .on_action(cx.listener(|this, _: &ScrollMarksDown, _, cx| this.scroll_by(LINE, cx)))
            .on_action(
                cx.listener(|this, _: &ScrollMarksPageUp, _, cx| this.scroll_by(-this.page(), cx)),
            )
            .on_action(
                cx.listener(|this, _: &ScrollMarksPageDown, _, cx| this.scroll_by(this.page(), cx)),
            )
            .occlude()
            .w(px(WIDTH))
            .max_h_full()
            .flex()
            .flex_col()
            .bg(hsla(theme.background))
            .border_1()
            .border_color(hsla(theme.border))
            .rounded(px(crate::theme::RADIUS_CARD))
            .shadow_lg()
            .font_family(theme.font_family.clone())
            .text_size(px(theme.font_size))
            .text_color(hsla(theme.text))
            .child(self.body())
            .children(self.error.clone().map(|error| {
                div()
                    .debug_selector(|| "mark-form-error".into())
                    .flex_none()
                    .px(px(16.))
                    .py(px(6.))
                    .text_color(hsla(theme.error))
                    .child(error)
            }))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(16.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(crate::design::subtle_border(theme.border, theme.background))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(crate::theme::small_text(theme.font_size)))
                            .text_color(hsla(theme.secondary_text))
                            .child(hint),
                    )
                    .child(cancel)
                    .child(confirm),
            )
    }
}
