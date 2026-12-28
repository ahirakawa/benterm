//! The form for a local issue: its title, its description, the issue it
//! is a part of, the issues to be done before it and its priority. It makes a new
//! issue of the local issues file of a repository, or says an issue of
//! the file anew.
//!
//! Tab and Shift-Tab move between the fields, Enter saves and Escape
//! gives up; on the priority the left and right arrows choose another; in the description Enter starts a line and Cmd-Enter
//! saves. When the issue cannot be saved the form stays and says why.
//!
//! What was written in a form that is closed without saving is kept by
//! the view it is in, and is there when the same form opens again.

use benterm_task::{LocalIssuePriority, NewLocalIssue};
use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, InteractiveElement, IntoElement,
    KeyBinding, MouseButton, ParentElement, Render, Styled, Subscription, Window, actions, div, px,
};

use crate::name_editor::{NameEditor, NameEditorEvent};
use crate::terminal_view::hsla;
use crate::theme::CommandPaletteTheme;

actions!(
    local_issue_form,
    [
        NextIssueField,
        /// Moves the keyboard to the field before.
        PreviousIssueField,
        SubmitIssue,
        /// Chooses the priority on the left or on the right.
        PreviousIssuePriority,
        NextIssuePriority,
    ]
);

const KEY_CONTEXT: &str = "LocalIssueForm";
/// The priority field, which has the keyboard without being a text.
const PRIORITY_CONTEXT: &str = "LocalIssuePriority";
const WIDTH: f32 = 480.;
/// The least height of the field for the description, with its name.
const DESCRIPTION_MIN_HEIGHT: f32 = 84.;

pub fn bind_keys(cx: &mut App) {
    let form = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("tab", NextIssueField, form),
        KeyBinding::new("shift-tab", PreviousIssueField, form),
        // From any field; the field of several lines takes it itself.
        KeyBinding::new("cmd-enter", SubmitIssue, form),
        KeyBinding::new("left", PreviousIssuePriority, Some(PRIORITY_CONTEXT)),
        KeyBinding::new("right", NextIssuePriority, Some(PRIORITY_CONTEXT)),
        KeyBinding::new("enter", SubmitIssue, Some(PRIORITY_CONTEXT)),
    ]);
}

/// What the form is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueFormKind {
    /// A new issue that is a part of no other: an Epic to be.
    NewEpic,
    /// A new issue that is a part of this one.
    NewChild(u64),
    /// The issue of this number, said anew.
    Edit(u64),
}

/// What the form tells the view it is in.
pub enum IssueFormEvent {
    Submitted(NewLocalIssue),
    Cancelled,
}

/// A place the keyboard can be in, in the order Tab goes through them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Title,
    Description,
    Parent,
    BlockedBy,
    Priority,
}

/// The fields that are texts.
const TEXTS: [Field; 4] = [
    Field::Title,
    Field::Description,
    Field::Parent,
    Field::BlockedBy,
];

const ORDER: [Field; 5] = [
    Field::Title,
    Field::Description,
    Field::Parent,
    Field::BlockedBy,
    Field::Priority,
];

/// The priorities to choose from, from the left.
const PRIORITIES: [Option<LocalIssuePriority>; 4] = [
    Some(LocalIssuePriority::High),
    Some(LocalIssuePriority::Normal),
    Some(LocalIssuePriority::Low),
    None,
];

/// The numbers `text` names: `2, #3` and `2 3` are #2 and #3.
pub fn parse_issue_numbers(text: &str) -> Result<Vec<u64>, String> {
    text.split(|ch: char| ch == ',' || ch == '、' || ch.is_whitespace())
        .filter(|part| !part.is_empty())
        .map(|part| {
            let digits = part.strip_prefix('#').unwrap_or(part);
            match digits.parse::<u64>() {
                Ok(number) if number > 0 => Ok(number),
                _ => Err(format!(
                    "「{part}」は Issue の番号ではありません。正の整数をカンマで区切って入力してください。"
                )),
            }
        })
        .collect()
}

fn numbers_text(numbers: &[u64]) -> String {
    let texts: Vec<String> = numbers.iter().map(u64::to_string).collect();
    texts.join(", ")
}

/// What was written in a form that was closed, for the fields in the
/// order of [`TEXTS`]. A field that was left alone has none: the issue
/// may have changed by the time the form opens again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IssueDraft {
    texts: [Option<String>; TEXTS.len()],
    /// The priority, when another was chosen.
    priority: Option<Option<LocalIssuePriority>>,
    /// The field that had the keyboard.
    focused: Option<Field>,
}

impl IssueDraft {
    /// Whether the same was written in both.
    pub(crate) fn says_the_same(&self, other: &Self) -> bool {
        self.texts == other.texts && self.priority == other.priority
    }
}

/// The form as a view.
pub struct LocalIssueForm {
    kind: IssueFormKind,
    /// What the fields hold when nothing is written in them, in the
    /// order of [`TEXTS`].
    defaults: [String; TEXTS.len()],
    /// The priority the form starts with.
    default_priority: Option<LocalIssuePriority>,
    priority: Option<LocalIssuePriority>,
    priority_focus: FocusHandle,
    /// The form holds a draft, which can be cleared.
    from_draft: bool,
    /// Where the keyboard goes when the form opens.
    first: Field,
    title: Entity<NameEditor>,
    description: Entity<NameEditor>,
    parent: Entity<NameEditor>,
    blocked_by: Entity<NameEditor>,
    /// Why the issue was not saved.
    error: Option<String>,
    /// The issue is being saved, and Enter saves no second one.
    busy: bool,
    theme: CommandPaletteTheme,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<IssueFormEvent> for LocalIssueForm {}

impl LocalIssueForm {
    pub(crate) fn new(
        kind: IssueFormKind,
        issue: &NewLocalIssue,
        draft: Option<IssueDraft>,
        theme: CommandPaletteTheme,
        cx: &mut Context<Self>,
    ) -> Self {
        let defaults = [
            issue.title.clone(),
            issue.description.clone().unwrap_or_default(),
            issue.parent.map(|n| n.to_string()).unwrap_or_default(),
            numbers_text(&issue.blocked_by),
        ];
        let from_draft = draft.is_some();
        let (written, chosen, focused) = draft.map_or_else(Default::default, |draft| {
            (draft.texts, draft.priority, draft.focused)
        });
        // A draft is gone on with, so typing does not take the place of
        // its texts.
        let drawn = |editor: NameEditor| {
            let editor = editor.without_underline();
            if from_draft {
                editor.with_caret_at_end()
            } else {
                editor
            }
        };
        let mut texts = defaults.clone();
        for (text, written) in texts.iter_mut().zip(written) {
            if let Some(written) = written {
                *text = written;
            }
        }
        let [title, description, parent, blocked_by] = texts;
        let field = |text: &str, placeholder: &str, cx: &mut Context<Self>| {
            cx.new(|cx| {
                drawn(NameEditor::new(text, theme.clone(), cx)).with_placeholder(placeholder)
            })
        };
        let title = field(&title, "", cx);
        let description = cx.new(|cx| drawn(NameEditor::lines(&description, theme.clone(), cx)));
        let parent = field(
            &parent,
            "なし（番号を入れると、その Issue の子になります）",
            cx,
        );
        let blocked_by = field(&blocked_by, "なし（例: 2, 3）", cx);
        let mut subscriptions = Vec::new();
        for editor in [&title, &description, &parent, &blocked_by] {
            subscriptions.push(cx.subscribe(editor, |this, _, event, cx| match event {
                NameEditorEvent::Confirmed(_) => this.submit(cx),
                NameEditorEvent::Cancelled => cx.emit(IssueFormEvent::Cancelled),
            }));
            subscriptions.push(cx.observe(editor, |_, _, cx| cx.notify()));
        }
        Self {
            kind,
            defaults,
            default_priority: issue.priority,
            priority: chosen.unwrap_or(issue.priority),
            priority_focus: cx.focus_handle(),
            from_draft,
            first: focused.unwrap_or(Field::Title),
            title,
            description,
            parent,
            blocked_by,
            error: None,
            busy: false,
            theme,
            _subscriptions: subscriptions,
        }
    }

    pub fn kind(&self) -> IssueFormKind {
        self.kind
    }

    /// The title as typed.
    pub fn title(&self, cx: &App) -> String {
        self.title.read(cx).text().to_owned()
    }

    /// The description as typed.
    pub fn description(&self, cx: &App) -> String {
        self.description.read(cx).text().to_owned()
    }

    /// The parent as typed.
    pub fn parent(&self, cx: &App) -> String {
        self.parent.read(cx).text().to_owned()
    }

    /// The blockers as typed.
    pub fn blocked_by(&self, cx: &App) -> String {
        self.blocked_by.read(cx).text().to_owned()
    }

    /// The priority chosen.
    pub fn priority(&self) -> Option<LocalIssuePriority> {
        self.priority
    }

    /// Why the issue was not saved, while the form says so.
    pub fn error(&self) -> Option<String> {
        self.error.clone()
    }

    pub(crate) fn failed(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error);
        self.busy = false;
        cx.notify();
    }

    /// The editor of a field of [`TEXTS`].
    fn editor(&self, field: Field) -> &Entity<NameEditor> {
        match field {
            Field::Title => &self.title,
            Field::Description => &self.description,
            Field::Parent => &self.parent,
            Field::BlockedBy | Field::Priority => &self.blocked_by,
        }
    }

    fn focus_of(&self, field: Field, cx: &App) -> FocusHandle {
        match field {
            Field::Priority => self.priority_focus.clone(),
            _ => self.editor(field).read(cx).focus_handle().clone(),
        }
    }

    fn choose(&mut self, priority: Option<LocalIssuePriority>, cx: &mut Context<Self>) {
        self.priority = priority;
        cx.notify();
    }

    /// Chooses the priority `by` steps to the right, round the end.
    fn step_priority(&mut self, by: usize, cx: &mut Context<Self>) {
        let at = PRIORITIES
            .iter()
            .position(|priority| *priority == self.priority)
            .unwrap_or(0);
        self.choose(PRIORITIES[(at + by) % PRIORITIES.len()], cx);
    }

    fn focused(&self, window: &Window, cx: &App) -> Option<Field> {
        ORDER
            .into_iter()
            .find(|field| self.focus_of(*field, cx).is_focused(window))
    }

    /// Where the keyboard goes when the form opens.
    pub(crate) fn first_focus(&self, cx: &App) -> FocusHandle {
        self.focus_of(self.first, cx)
    }

    /// What is written in the form, when it is more than the form wrote
    /// itself. Without a window it is not known where the keyboard is.
    pub(crate) fn draft(&self, window: Option<&Window>, cx: &App) -> Option<IssueDraft> {
        let mut texts = TEXTS.map(|field| Some(self.editor(field).read(cx).text().to_owned()));
        for (text, default) in texts.iter_mut().zip(&self.defaults) {
            text.take_if(|text| text == default);
        }
        let priority = (self.priority != self.default_priority).then_some(self.priority);
        (texts.iter().any(Option::is_some) || priority.is_some()).then(|| IssueDraft {
            texts,
            priority,
            focused: window.and_then(|window| self.focused(window, cx)),
        })
    }

    /// Puts the form back to what it holds when nothing is written in it.
    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.priority = self.default_priority;
        for (field, text) in TEXTS.into_iter().zip(&self.defaults) {
            let editor = self.editor(field).clone();
            editor.update(cx, |editor, cx| editor.replace_all(text, cx));
        }
        self.from_draft = false;
        self.error = None;
        window.focus(&self.focus_of(Field::Title, cx), cx);
        cx.notify();
    }

    fn step(&mut self, by: usize, window: &mut Window, cx: &mut Context<Self>) {
        let at = self
            .focused(window, cx)
            .and_then(|field| ORDER.iter().position(|other| *other == field));
        let next = at.map_or(0, |at| (at + by) % ORDER.len());
        window.focus(&self.focus_of(ORDER[next], cx), cx);
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let title = self.title(cx).trim().to_owned();
        if title.is_empty() {
            return self.failed("タイトルを入力してください。".to_owned(), cx);
        }
        let parent = match parse_issue_numbers(&self.parent(cx)) {
            Ok(numbers) if numbers.len() <= 1 => numbers.first().copied(),
            Ok(_) => return self.failed("親 Issue は 1 件だけ指定できます。".to_owned(), cx),
            Err(error) => return self.failed(error, cx),
        };
        let blocked_by = match parse_issue_numbers(&self.blocked_by(cx)) {
            Ok(numbers) => numbers,
            Err(error) => return self.failed(error, cx),
        };
        let description = Some(self.description(cx).trim().to_owned()).filter(|d| !d.is_empty());
        self.busy = true;
        self.error = None;
        cx.emit(IssueFormEvent::Submitted(NewLocalIssue {
            title,
            description,
            parent,
            blocked_by,
            priority: self.priority,
            // The form says nothing of the link, and an edit keeps it.
            github: None,
            // The user writes it, and an edit keeps the bot's name.
            bot: None,
        }));
        cx.notify();
    }

    /// A field under its name, in a box whose edge is the accent while
    /// the field has the keyboard. A press anywhere in it gives the
    /// field the keyboard.
    fn row(
        &self,
        field: Field,
        name: &'static str,
        label: &'static str,
        focused: Option<Field>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = &self.theme;
        let has_keyboard = focused == Some(field);
        let editor = self.editor(field);
        div()
            .id(name)
            .debug_selector(move || name.into())
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(crate::theme::small_text(theme.font_size)))
                    .text_color(hsla(if has_keyboard {
                        theme.text
                    } else {
                        theme.secondary_text
                    }))
                    .child(label),
            )
            .child(
                div()
                    .flex()
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(crate::theme::RADIUS_CONTROL))
                    .bg(hsla(theme.input_background))
                    .border_1()
                    .border_color(hsla(if has_keyboard {
                        theme.accent
                    } else {
                        theme.input_border
                    }))
                    .cursor_text()
                    .child(editor.clone()),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_of(field, cx), cx);
                    cx.notify();
                }),
            )
    }

    /// The priority under its name: a button for each, the one chosen
    /// filled. The row takes the keyboard as a field does.
    fn priority_row(
        &self,
        focused: Option<Field>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = &self.theme;
        let has_keyboard = focused == Some(Field::Priority);
        let mut buttons = div()
            .flex()
            .gap(px(4.))
            .p(px(2.))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(if has_keyboard {
                theme.accent
            } else {
                theme.input_border
            }));
        for priority in PRIORITIES {
            let label = priority.map_or("なし", LocalIssuePriority::label);
            let id: &'static str = match priority {
                Some(LocalIssuePriority::High) => "issue-form-priority-High",
                Some(LocalIssuePriority::Normal) => "issue-form-priority-Normal",
                Some(LocalIssuePriority::Low) => "issue-form-priority-Low",
                None => "issue-form-priority-none",
            };
            buttons = buttons.child(
                self.button(id, label, self.priority == priority)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            window.focus(&this.priority_focus, cx);
                            this.choose(priority, cx);
                        }),
                    ),
            );
        }
        div()
            .id("issue-field-priority")
            .debug_selector(|| "issue-field-priority".into())
            .key_context(PRIORITY_CONTEXT)
            .track_focus(&self.priority_focus)
            .on_action(cx.listener(|this, _: &PreviousIssuePriority, _, cx| {
                this.step_priority(PRIORITIES.len() - 1, cx)
            }))
            .on_action(cx.listener(|this, _: &NextIssuePriority, _, cx| this.step_priority(1, cx)))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(crate::theme::small_text(theme.font_size)))
                    .text_color(hsla(if has_keyboard {
                        theme.text
                    } else {
                        theme.secondary_text
                    }))
                    .child("優先度（←→ で選ぶ）"),
            )
            .child(div().flex().child(buttons))
    }

    fn button(
        &self,
        name: &'static str,
        label: &'static str,
        filled: bool,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = &self.theme;
        div()
            .id(name)
            .debug_selector(move || name.into())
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
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                } else {
                    button
                        .bg(hsla(theme.input_background))
                        .border_color(hsla(theme.input_border))
                        .hover(|button| button.bg(hsla(theme.selected_background)))
                }
            })
            .child(label)
    }
}

impl Render for LocalIssueForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focused(window, cx);
        let title = self.row(Field::Title, "issue-field-title", "タイトル", focused, cx);
        let description = self
            .row(
                Field::Description,
                "issue-field-description",
                "説明",
                focused,
                cx,
            )
            .min_h(px(DESCRIPTION_MIN_HEIGHT));
        let parent = self
            .row(
                Field::Parent,
                "issue-field-parent",
                "親 Issue の番号",
                focused,
                cx,
            )
            .flex_1()
            .min_w_0();
        let blocked_by = self
            .row(
                Field::BlockedBy,
                "issue-field-blocked-by",
                "先に終える Issue の番号",
                focused,
                cx,
            )
            .flex_1()
            .min_w_0();
        let priority = self.priority_row(focused, cx);
        let theme = &self.theme;
        let (heading, save) = match self.kind {
            IssueFormKind::NewEpic => ("Epic を作る".to_owned(), "作成  ⌘↵"),
            IssueFormKind::NewChild(parent) => (format!("#{parent} の子 Issue を作る"), "作成  ⌘↵"),
            IssueFormKind::Edit(number) => (format!("#{number} を編集"), "保存  ⌘↵"),
        };
        let error = self.error.clone().map(|error| {
            div()
                .debug_selector(|| "issue-form-error".into())
                .text_color(hsla(theme.error))
                .child(error)
        });
        let submit = self.button("issue-form-submit", save, true).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.submit(cx);
            }),
        );
        let cancel = self
            .button("issue-form-cancel", "キャンセル", false)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(IssueFormEvent::Cancelled);
                }),
            );
        // A form being saved is not cleared under it.
        let clear = (self.from_draft && !self.busy).then(|| {
            self.button("issue-form-clear", "Clear", false)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.clear(window, cx);
                    }),
                )
        });
        let draft = self
            .from_draft
            .then(|| crate::design::draft_note("issue-form-draft", theme));
        div()
            .id("issue-form")
            .debug_selector(|| "issue-form".into())
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &NextIssueField, window, cx| this.step(1, window, cx)))
            .on_action(cx.listener(|this, _: &PreviousIssueField, window, cx| {
                this.step(ORDER.len() - 1, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SubmitIssue, _, cx| this.submit(cx)))
            .occlude()
            .w(px(WIDTH))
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
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .px(px(16.))
                    .py(px(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(heading))
                            .children(draft),
                    )
                    .child(title)
                    .child(description)
                    .child(div().flex().gap(px(10.)).child(parent).child(blocked_by))
                    .child(priority)
                    .children(error),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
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
                            .child(if self.busy {
                                "保存しています…"
                            } else {
                                "Tab で次の欄 · Esc で閉じる"
                            }),
                    )
                    .children(clear)
                    .child(cancel)
                    .child(submit),
            )
    }
}
