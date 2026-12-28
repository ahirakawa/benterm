//! The list of past conversations: `Past Conversations: Show Past
//! Conversations` in the command palette lists the conversations Claude Code and Codex
//! kept transcripts of, the newest first, with their folder, agent, time
//! and first prompt. What is typed finds them by title and content, and
//! This Repository keeps those in the repository of the focused pane.
//! Choosing one takes it up again in a new tab, in its folder, with the
//! resume command a restored pane uses.
//!
//! A conversation of Claude Code or Codex can be forked instead: from its
//! row, or from a pane whose agent's hooks named it, by the pane's menu
//! and the command palette. The fork is taken up in a new tab in the same
//! way, with the agent's fork command, and the conversation forked stays
//! as it is. Bots' conversations are not forked.
//!
//! The transcripts are read on a thread of the background executor, as
//! [`benterm_session::past`] reads them: only read, a limited part of a
//! limited number. What they say is shown without control characters.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use benterm_session::past::{self, Found, Limits, MAX_SHOWN, Past, Roots, clean, shown_time};
use benterm_session::{Agent, Conversation};
use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, InteractiveElement, IntoElement, KeyBinding,
    MouseButton, ParentElement, Render, ScrollHandle, StatefulInteractiveElement, Styled,
    Subscription, Task, Window, actions, div, px,
};

use crate::BentermWindow;
use crate::answer_copy::TranscriptRoots;
use crate::name_editor::{NameEditor, NameEditorEvent};
use crate::terminal_view::{TerminalView, hsla};
use crate::theme::CommandPaletteTheme;

actions!(
    past_conversations,
    [
        /// Opens the list of past conversations, or closes it if it is
        /// open.
        ShowPastConversations,
        /// Keeps only the conversations in the repository of the focused
        /// pane, or shows all again.
        ToggleRepositoryFilter,
        /// Takes the conversation of the focused pane, or the one
        /// selected in the list, up in a new tab as a new conversation,
        /// leaving it as it is.
        ForkConversation,
        SelectNextConversation,
        SelectPreviousConversation,
    ]
);

/// The key context of the list, which its bindings are limited to.
const KEY_CONTEXT: &str = "PastConversations";

const WIDTH: f32 = 680.;
/// How far below the top of the window the list floats.
const TOP: f32 = 48.;
const MAX_LIST_HEIGHT: f32 = 420.;

/// Binds the keys that work while the list has the keyboard.
pub fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNextConversation, context),
        KeyBinding::new("up", SelectPreviousConversation, context),
        KeyBinding::new("cmd-r", ToggleRepositoryFilter, context),
        KeyBinding::new("cmd-enter", ForkConversation, context),
    ]);
}

/// A conversation as a row shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownConversation {
    pub id: String,
    /// The agent's product name.
    pub agent: String,
    /// The title the agent gave it, or else the first prompt.
    pub title: String,
    /// The first prompt, when the title is not it.
    pub prompt: Option<String>,
    /// The folder, with the home folder as `~`.
    pub folder: String,
    pub time: String,
    /// Whether the row can fork the conversation.
    pub fork: bool,
}

fn agent_name(agent: Agent) -> &'static str {
    match agent {
        Agent::Claude => "Claude Code",
        Agent::Codex => "Codex",
        Agent::Antigravity => "Antigravity",
    }
}

/// `folder` as a row shows it: under the home folder from `~`.
fn shown_folder(folder: &Path, home: Option<&Path>) -> String {
    let text = match home.and_then(|home| folder.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
        None => folder.display().to_string(),
    };
    clean(&text, MAX_SHOWN)
}

/// The checkout `directory` is in: the nearest folder with a `.git`.
fn checkout_of(directory: &Path) -> Option<PathBuf> {
    directory
        .ancestors()
        .find(|path| path.join(".git").exists())
        .map(Path::to_owned)
}

/// What the list tells the window.
pub enum PastConversationsEvent {
    /// A conversation was chosen, to be taken up in `folder`.
    Resume {
        conversation: Conversation,
        folder: PathBuf,
    },
    /// A conversation was chosen to be forked in `folder`.
    Fork {
        conversation: Conversation,
        folder: PathBuf,
    },
    Dismissed,
}

/// The list as a view.
pub struct PastConversations {
    editor: Entity<NameEditor>,
    query: String,
    /// `None` while the transcripts are read.
    found: Option<Found>,
    /// The checkout of the focused pane, if it is in one.
    checkout: Option<PathBuf>,
    only_repository: bool,
    /// The conversations of the bots' panes, which are not forked.
    bots: Vec<Conversation>,
    /// The places in `found` of the conversations listed.
    listed: Vec<usize>,
    selected: usize,
    /// Why the conversation chosen was not taken up.
    problem: Option<String>,
    utc_offset: i64,
    home: Option<PathBuf>,
    /// Set to stop the reading when the list closes.
    stop: Arc<AtomicBool>,
    _load: Task<()>,
    theme: CommandPaletteTheme,
    scroll: ScrollHandle,
    _subscriptions: [Subscription; 2],
}

impl PastConversations {
    fn new(
        roots: Roots,
        checkout: Option<PathBuf>,
        bots: Vec<Conversation>,
        theme: CommandPaletteTheme,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = cx.new(|cx| {
            NameEditor::new("", theme.clone(), cx).with_placeholder("題名と中身から探す")
        });
        let typed = cx.observe(&editor, |this, editor, cx| {
            let query = editor.read(cx).text().to_owned();
            if query != this.query {
                this.query = query;
                this.refilter(cx);
            }
        });
        let events = cx.subscribe(&editor, |this, _, event, cx| match event {
            NameEditorEvent::Confirmed(_) => this.choose(this.selected, false, cx),
            NameEditorEvent::Cancelled => cx.emit(PastConversationsEvent::Dismissed),
        });
        let stop = Arc::new(AtomicBool::new(false));
        let load = {
            let stop = Arc::clone(&stop);
            cx.spawn(async move |this, cx| {
                let found = cx
                    .background_spawn(async move { past::find(&roots, Limits::default(), &stop) })
                    .await;
                let Some(found) = found else { return };
                let _ = this.update(cx, |this, cx| {
                    this.found = Some(found);
                    this.refilter(cx);
                });
            })
        };
        Self {
            editor,
            query: String::new(),
            found: None,
            checkout,
            only_repository: false,
            bots,
            listed: Vec::new(),
            selected: 0,
            problem: None,
            utc_offset: crate::progress_board::utc_offset(),
            home: std::env::var_os("HOME").map(PathBuf::from),
            stop,
            _load: load,
            theme,
            scroll: ScrollHandle::new(),
            _subscriptions: [typed, events],
        }
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        self.selected = 0;
        self.scroll.scroll_to_item(0);
        let checkout = self.checkout.as_deref().filter(|_| self.only_repository);
        self.listed = self.found.as_ref().map_or_else(Vec::new, |found| {
            found
                .conversations
                .iter()
                .enumerate()
                .filter(|(_, past)| checkout.is_none_or(|checkout| past.is_in(checkout)))
                .filter(|(_, past)| past.matches(&self.query))
                .map(|(index, _)| index)
                .collect()
        });
        cx.notify();
    }

    fn listed_past(&self) -> impl Iterator<Item = &Past> {
        let conversations = self.found.as_ref().map_or(&[][..], |f| &f.conversations);
        self.listed.iter().map(|index| &conversations[*index])
    }

    fn shown_of(&self, past: &Past) -> ShownConversation {
        let prompt = past.first_prompt.clone();
        let (title, prompt) = match (&past.title, prompt) {
            (Some(title), prompt) => (title.clone(), prompt.filter(|prompt| prompt != title)),
            (None, Some(prompt)) => (prompt, None),
            (None, None) => ("最初の依頼はまだありません".to_owned(), None),
        };
        ShownConversation {
            id: past.conversation.id().to_owned(),
            agent: agent_name(past.conversation.agent).to_owned(),
            title,
            prompt,
            folder: past.folder.as_deref().map_or_else(
                || "フォルダーは記録にありません".to_owned(),
                |folder| shown_folder(folder, self.home.as_deref()),
            ),
            time: shown_time(past.last_ms, self.utc_offset),
            fork: self.can_fork(&past.conversation),
        }
    }

    /// Whether `conversation` is one to fork: of an agent that forks, and
    /// not a bot's.
    fn can_fork(&self, conversation: &Conversation) -> bool {
        conversation.fork_command().is_some() && !self.bots.contains(conversation)
    }

    /// The conversations listed for what is typed and the filter, the
    /// newest first.
    pub fn shown(&self) -> Vec<ShownConversation> {
        self.listed_past().map(|past| self.shown_of(past)).collect()
    }

    /// Whether the transcripts are still being read.
    pub fn is_loading(&self) -> bool {
        self.found.is_none()
    }

    /// Whether only the conversations of the focused pane's repository
    /// are listed; `None` when the pane is in no repository.
    pub fn only_this_repository(&self) -> Option<bool> {
        self.checkout.as_ref().map(|_| self.only_repository)
    }

    /// Which row Enter takes up, if any is listed.
    pub fn selected(&self) -> Option<usize> {
        let count = self.listed.len();
        (count > 0).then(|| self.selected.min(count - 1))
    }

    /// The sentence under the field, if any.
    pub fn message(&self) -> Option<String> {
        let Some(found) = &self.found else {
            return Some("会話の記録を読んでいます…".to_owned());
        };
        if let Some(problem) = &self.problem {
            return Some(problem.clone());
        }
        if found.conversations.is_empty() {
            return Some(
                "Claude Code と Codex の会話の記録がありません。\
                 記録は Claude Code の projects フォルダーと Codex の sessions フォルダーから読みます。"
                    .to_owned(),
            );
        }
        if self.listed.is_empty() {
            if self.only_repository && self.query.trim().is_empty() {
                return Some(
                    "このリポジトリの会話はありません。This Repository を外すと、ほかの会話も出ます。"
                        .to_owned(),
                );
            }
            return Some("見つかりません".to_owned());
        }
        (found.left_out > 0).then(|| {
            format!(
                "新しい順に {} 件の記録を読みました。それより古い {} 件は読んでいません。",
                found.conversations.len(),
                found.left_out
            )
        })
    }

    pub fn editor(&self) -> &Entity<NameEditor> {
        &self.editor
    }

    fn toggle_repository(
        &mut self,
        _: &ToggleRepositoryFilter,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.checkout.is_some() {
            self.only_repository = !self.only_repository;
            self.refilter(cx);
        }
    }

    /// Takes up the conversation at `index`, or with `fork` a fork of
    /// it, if its folder is there.
    fn choose(&mut self, index: usize, fork: bool, cx: &mut Context<Self>) {
        let Some(past) = self.listed_past().nth(index).cloned() else {
            return;
        };
        if fork && !self.can_fork(&past.conversation) {
            return;
        }
        let conversation = past.conversation;
        match past.folder {
            Some(folder) if folder.is_dir() => cx.emit(if fork {
                PastConversationsEvent::Fork {
                    conversation,
                    folder,
                }
            } else {
                PastConversationsEvent::Resume {
                    conversation,
                    folder,
                }
            }),
            Some(folder) => {
                self.problem = Some(format!(
                    "この会話のフォルダーがもうありません: {}",
                    shown_folder(&folder, self.home.as_deref())
                ));
                cx.notify();
            }
            None => {
                self.problem = Some(
                    "この会話がどのフォルダーで行われたか、記録に書かれていません。".to_owned(),
                );
                cx.notify();
            }
        }
    }

    fn fork_selected(&mut self, _: &ForkConversation, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(selected) = self.selected() {
            self.choose(selected, true, cx);
        }
    }

    fn select_next(&mut self, _: &SelectNextConversation, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(selected) = self.selected() {
            self.select((selected + 1).min(self.listed.len() - 1), cx);
        }
    }

    fn select_previous(
        &mut self,
        _: &SelectPreviousConversation,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(selected) = self.selected() {
            self.select(selected.saturating_sub(1), cx);
        }
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = index;
        self.problem = None;
        self.scroll.scroll_to_item(index);
        cx.notify();
    }

    fn row(
        &self,
        index: usize,
        shown: ShownConversation,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = &self.theme;
        let small = px(crate::theme::small_text(theme.font_size));
        let place = format!("{} · {} · {}", shown.agent, shown.folder, shown.time);
        let fork = shown.fork.then(|| {
            div()
                .id(("past-conversation-fork", index))
                .debug_selector(|| format!("past-conversation-fork-{index}"))
                .flex_none()
                .px(px(6.))
                .rounded(px(crate::theme::RADIUS_CONTROL))
                .border_1()
                .border_color(hsla(theme.border))
                .hover(|button| button.text_color(hsla(theme.text)))
                .child("Fork")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.choose(index, true, cx);
                    }),
                )
        });
        div()
            .id(("past-conversation", index))
            .debug_selector(|| format!("past-conversation-{index}"))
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
            .child(div().truncate().child(shown.title))
            .children(shown.prompt.map(|prompt| {
                div()
                    .truncate()
                    .text_size(small)
                    .text_color(hsla(theme.secondary_text))
                    .child(prompt)
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(small)
                    .text_color(hsla(theme.secondary_text))
                    .child(div().flex_1().min_w_0().truncate().child(place))
                    .children(fork),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.choose(index, false, cx)),
            )
    }

    /// The switch of This Repository, when the pane is in a repository.
    fn filter(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let checkout = self.checkout.as_ref()?;
        let theme = &self.theme;
        let on = self.only_repository;
        let name = checkout
            .file_name()
            .map(|name| clean(&name.to_string_lossy(), MAX_SHOWN))
            .unwrap_or_default();
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px_3()
                .py(px(6.))
                .text_size(px(crate::theme::small_text(theme.font_size)))
                .text_color(hsla(theme.secondary_text))
                .child(
                    div()
                        .id("past-conversations-repository")
                        .debug_selector(|| "past-conversations-repository".into())
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(crate::theme::RADIUS_CONTROL))
                        .border_1()
                        .border_color(hsla(if on { theme.accent } else { theme.border }))
                        .when(on, |button| {
                            button
                                .bg(hsla(theme.selected_background))
                                .text_color(hsla(theme.text))
                        })
                        .cursor_pointer()
                        .child(if on {
                            "✓ This Repository"
                        } else {
                            "This Repository"
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.toggle_repository(&ToggleRepositoryFilter, window, cx)
                            }),
                        ),
                )
                .child(name),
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
            .child(hint("↩", "Resume"))
            .child(hint("⌘ ↩", "Fork"))
            .when(self.checkout.is_some(), |footer| {
                footer.child(hint("⌘ R", "This Repository"))
            })
            .child(hint("Esc", "Close"))
    }
}

impl EventEmitter<PastConversationsEvent> for PastConversations {}

impl Render for PastConversations {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.selected();
        let theme = self.theme.clone();
        let rows: Vec<_> = self
            .shown()
            .into_iter()
            .enumerate()
            .map(|(index, shown)| {
                self.row(index, shown, selected == Some(index), cx)
                    .into_any_element()
            })
            .collect();
        let message = self.message().map(|message| {
            div()
                .px_3()
                .py(px(8.))
                .text_size(px(crate::theme::small_text(theme.font_size)))
                .text_color(hsla(if self.problem.is_some() {
                    theme.error
                } else {
                    theme.secondary_text
                }))
                .child(message)
        });
        let filter = self.filter(cx);
        div()
            .id("past-conversations")
            .debug_selector(|| "past-conversations".into())
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::toggle_repository))
            .on_action(cx.listener(Self::fork_selected))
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
            .children(filter)
            .children(message)
            .when(!rows.is_empty(), |list| {
                list.child(
                    div()
                        .id("past-conversations-list")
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

/// The list while it is open in a window.
pub(crate) struct OpenPastConversations {
    view: Entity<PastConversations>,
    _subscriptions: [Subscription; 2],
}

impl BentermWindow {
    /// The list of past conversations, while it is open.
    pub fn past_conversations(&self) -> Option<Entity<PastConversations>> {
        self.past_conversations
            .as_ref()
            .map(|open| open.view.clone())
    }

    /// Where the list reads the transcripts from.
    pub fn set_transcript_roots(&mut self, roots: TranscriptRoots) {
        self.transcript_roots = roots;
    }

    /// Opens the list and gives it the keyboard, or closes it if it is
    /// open.
    pub(crate) fn toggle_past_conversations(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.past_conversations.is_some() {
            self.close_past_conversations(window, cx);
            return;
        }
        self.close_command_palette(None, window, cx);
        self.close_pane_search(window, cx);
        let checkout = self
            .focused_terminal(cx)
            .and_then(|terminal| terminal.read(cx).working_directory())
            .and_then(|directory| checkout_of(&directory));
        let roots = Roots {
            claude: self.transcript_roots.claude.clone(),
            codex: self.transcript_roots.codex.clone(),
        };
        let bots = self
            .all_terminals(cx)
            .into_iter()
            .filter_map(|(_, view)| {
                let view = view.read(cx);
                (view.bot || view.worker).then(|| view.conversation())?
            })
            .collect();
        let theme = self.settings.theme().command_palette.clone();
        let view = cx.new(|cx| PastConversations::new(roots, checkout, bots, theme, cx));
        let events = cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
            PastConversationsEvent::Resume {
                conversation,
                folder,
            } => {
                let (command, folder) = (conversation.resume_command(), folder.clone());
                this.close_past_conversations(window, cx);
                this.show_terminals(cx);
                let tabs = this.tabs().clone();
                tabs.update(cx, |tabs, cx| {
                    tabs.new_tab_typing(&folder, command, window, cx)
                });
            }
            PastConversationsEvent::Fork {
                conversation,
                folder,
            } => this.fork_conversation(conversation.clone(), folder.clone(), window, cx),
            PastConversationsEvent::Dismissed => this.close_past_conversations(window, cx),
        });
        let focus = view.read(cx).editor.read(cx).focus_handle().clone();
        let list = view.entity_id();
        // The keyboard went somewhere else; the list goes away.
        let blur = cx.on_blur(&focus, window, move |this, _, cx| {
            if let Some(open) = this
                .past_conversations
                .take_if(|open| open.view.entity_id() == list)
            {
                open.view.read(cx).stop.store(true, Ordering::Relaxed);
                cx.notify();
            }
        });
        self.past_conversations = Some(OpenPastConversations {
            view,
            _subscriptions: [events, blur],
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    /// The conversation of the pane `view` shows and the folder to fork it
    /// in, when it is one to fork: named by the hooks of an agent that
    /// forks, and not a bot's or a bot's worker's.
    pub(crate) fn fork_of(view: &TerminalView) -> Option<(Conversation, PathBuf)> {
        if view.bot || view.worker {
            return None;
        }
        let conversation = view.conversation()?;
        conversation.fork_command()?;
        Some((conversation, view.directory_for_new_terminal()?))
    }

    /// What [`fork_of`](Self::fork_of) gives for the focused pane.
    pub(crate) fn focused_fork(&self, cx: &App) -> Option<(Conversation, PathBuf)> {
        Self::fork_of(self.focused_terminal(cx)?.read(cx))
    }

    /// Forks the conversation of the focused pane, if it is one to fork.
    pub(crate) fn fork_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((conversation, folder)) = self.focused_fork(cx) {
            self.fork_conversation(conversation, folder, window, cx);
        }
    }

    /// Opens a new tab in `folder` and types the command that forks
    /// `conversation` there, as a conversation is taken up again. When a
    /// pane in the same worktree has the conversation, the bar says that
    /// the two agents write the same files.
    pub(crate) fn fork_conversation(
        &mut self,
        conversation: Conversation,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(command) = conversation.fork_command() else {
            return;
        };
        let worktree = |directory: &Path| checkout_of(directory).unwrap_or(directory.to_owned());
        let here = worktree(&folder);
        let shared = self.all_terminals(cx).into_iter().any(|(_, view)| {
            let view = view.read(cx);
            view.conversation().as_ref() == Some(&conversation)
                && view
                    .directory_for_new_terminal()
                    .is_some_and(|directory| worktree(&directory) == here)
        });
        self.fork_notice = shared.then(|| {
            "元の会話と同じ worktree で分岐したので、2つのエージェントが同じファイルを書きます。"
                .to_owned()
        });
        if shared {
            self.dismissed = false;
        }
        self.close_past_conversations(window, cx);
        self.show_terminals(cx);
        let tabs = self.tabs().clone();
        tabs.update(cx, |tabs, cx| {
            tabs.new_tab_typing(&folder, command, window, cx)
        });
        cx.notify();
    }

    /// What the bar says of the last fork, if anything.
    pub fn shown_fork_notice(&self) -> Option<String> {
        self.fork_notice.clone()
    }

    /// Closes the list and gives the keyboard back to the focused pane,
    /// or to the peek it was opened over.
    fn close_past_conversations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.past_conversations.take() else {
            return;
        };
        open.view.read(cx).stop.store(true, Ordering::Relaxed);
        if !self.focus_peek(window, cx) {
            self.focus_selected(window, cx);
        }
        cx.notify();
    }

    /// The list floating over the top of the window, while it is open.
    pub(crate) fn past_conversations_overlay(&self) -> Option<impl IntoElement + use<>> {
        let terminal_bg = self.settings.theme().terminal.background;
        self.past_conversations.as_ref().map(|open| {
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
