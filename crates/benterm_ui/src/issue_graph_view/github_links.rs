//! The issues of GitHub that local issues are linked to, in the Issues
//! tab: what they say, read with `gh` while the tab is shown, the field
//! that links one, and an issue of GitHub made a local one.
//!
//! Nothing is written to GitHub. A link is kept in the local issues
//! file, and a local issue made of an issue of GitHub has its title and
//! body as they were once.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use benterm_github::{IssueState, LinkedIssue};
use benterm_task::{
    Git, GithubLink, LocalIssue, LocalIssueChange, LocalIssueState, LocalIssuesError,
    change_local_issues, imported_issue, parse_github_link, read_local_issues,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Context, Entity, EventEmitter, FocusHandle, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Render, Styled, Subscription, Window, div, px,
};

use super::{DetailAction, EpicTarget, IssueGraphView, one_line};
use crate::github_links::{LINK_POLL_INTERVAL, LinkRead, LinkedIssueReader};
use crate::local_issues::{local_repository, local_root};
use crate::name_editor::{NameEditor, NameEditorEvent};
use crate::terminal_view::hsla;
use crate::theme::CommandPaletteTheme;

/// The field that links a local issue, while it is open over the tab.
pub(super) struct OpenLinkPrompt {
    pub(super) view: Entity<LinkPrompt>,
    /// The local issue it links.
    number: u64,
    _subscription: Subscription,
}

impl IssueGraphView {
    pub fn set_linked_reader(&mut self, reader: Arc<dyn LinkedIssueReader>) {
        self.linked_reader = reader;
    }

    /// The top directories of the repositories whose local issues are
    /// shown. None for the issues of GitHub.
    fn shown_roots(&self) -> Vec<PathBuf> {
        if !self.reader.is_local() {
            return Vec::new();
        }
        match &self.all {
            Some(all) => all.roots(),
            None => self
                .resolved_repo
                .as_ref()
                .and_then(local_root)
                .map(Path::to_path_buf)
                .into_iter()
                .collect(),
        }
    }

    /// The links of the local issues shown, each once.
    fn shown_links(&self) -> Vec<GithubLink> {
        let mut links = Vec::new();
        for root in self.shown_roots() {
            let Some(issues) = local_repository(&root).and_then(|r| self.reader.local_issues(&r))
            else {
                continue;
            };
            for link in issues.issues.into_iter().filter_map(|issue| issue.github) {
                if !links.contains(&link) {
                    links.push(link);
                }
            }
        }
        links
    }

    /// Reads the linked issues that have not been read, or all of them
    /// `again`, and the repository on GitHub of each repository shown,
    /// while the tab is shown.
    pub(super) fn read_links(&mut self, again: bool, cx: &mut Context<Self>) {
        if !self.shown {
            return;
        }
        let roots: Vec<PathBuf> = self
            .shown_roots()
            .into_iter()
            .filter(|root| !self.own_repositories.contains_key(root))
            .collect();
        let links: Vec<GithubLink> = self
            .shown_links()
            .into_iter()
            .filter(|link| again || !self.links.contains_key(link))
            .collect();
        if roots.is_empty() && links.is_empty() {
            return;
        }
        for link in &links {
            self.links.entry(link.clone()).or_insert(LinkRead::Reading);
        }
        for root in &roots {
            self.own_repositories.insert(root.clone(), None);
        }
        let reader = self.linked_reader.clone();
        let read = cx.background_spawn(async move {
            let own: Vec<(PathBuf, Option<String>)> = roots
                .into_iter()
                .map(|root| {
                    let own = reader.own_repository(&root);
                    (root, own)
                })
                .collect();
            let read: Vec<(GithubLink, LinkRead)> = links
                .into_iter()
                .map(|link| {
                    let read = match reader.fetch_issue(&link) {
                        Ok(issue) => LinkRead::Read(issue),
                        Err(why) => LinkRead::Failed(why),
                    };
                    (link, read)
                })
                .collect();
            (own, read)
        });
        self._links_read.push(cx.spawn(async move |this, cx| {
            let (own, read) = read.await;
            let _ = this.update(cx, |this, cx| {
                this.own_repositories.extend(own);
                this.links.extend(read);
                cx.notify();
            });
        }));
    }

    /// Reads the linked issues again every minute while the tab is shown.
    pub(super) fn start_link_polling(&mut self, cx: &mut Context<Self>) {
        self._links_poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LINK_POLL_INTERVAL).await;
                let read = this.update(cx, |this, cx| {
                    this._links_read.clear();
                    this.read_links(true, cx);
                });
                if read.is_err() {
                    break;
                }
            }
        }));
    }

    pub(super) fn stop_link_polling(&mut self) {
        self._links_poll = None;
        self._links_read.clear();
        // What was being read is read again when the tab is shown.
        self.links
            .retain(|_, read| !matches!(read, LinkRead::Reading));
    }

    /// The repository on GitHub of the local issues of `root`, once read.
    fn own_repository(&self, root: &Path) -> Option<&str> {
        self.own_repositories.get(root)?.as_deref()
    }

    /// What the pull request of the local issue `issue` of the
    /// repository at `root` writes to close the issue it is linked to.
    pub(super) fn closes_of(&self, root: &Path, issue: &LocalIssue) -> Option<String> {
        let link = issue.github.as_ref()?;
        Some(benterm_task::closes_line(link, self.own_repository(root)))
    }

    /// Whether the issue of GitHub the local issue `number` of `root` is
    /// linked to is known to be closed.
    pub(super) fn link_closed(&self, root: &Path, number: u64) -> bool {
        local_repository(root)
            .and_then(|repository| self.reader.local_issue(&repository, number))
            .and_then(|issue| issue.github)
            .and_then(|link| self.links.get(&link))
            .is_some_and(LinkRead::is_closed)
    }

    /// Opens the field that links the local issue `number`.
    pub(super) fn open_link_prompt(
        &mut self,
        number: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(theme) = self.form_theme.clone() else {
            return;
        };
        let view = cx.new(|cx| LinkPrompt::new(theme, cx));
        let subscription =
            cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
                LinkPromptEvent::Confirmed(text) => this.link_from(text, window, cx),
                LinkPromptEvent::Cancelled => this.close_link_prompt(window, cx),
            });
        let focus = view.read(cx).focus_handle(cx);
        self.link_prompt = Some(OpenLinkPrompt {
            view,
            number,
            _subscription: subscription,
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    fn close_link_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.link_prompt = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Links the issue of the open field to the issue `text` names, or
    /// says in the field why it does not.
    fn link_from(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.link_prompt else {
            return;
        };
        let number = open.number;
        let own = self
            .resolved_repo
            .as_ref()
            .and_then(local_root)
            .and_then(|root| self.own_repository(root))
            .map(str::to_owned);
        match parse_github_link(text, own.as_deref()) {
            Ok(link) => {
                self.close_link_prompt(window, cx);
                self.change(
                    LocalIssueChange::SetGithub {
                        number,
                        github: Some(link),
                    },
                    window,
                    cx,
                );
            }
            Err(problem) => {
                let view = open.view.clone();
                view.update(cx, |prompt, cx| prompt.failed(problem.japanese(), cx));
            }
        }
    }

    /// The part of the details of a local issue on the issue of GitHub
    /// it is linked to.
    pub(super) fn github_section(&self, issue: &LocalIssue, cx: &mut Context<Self>) -> gpui::Div {
        let theme = &self.theme;
        let number = issue.number;
        let section = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(div().child("GitHub の Issue"));
        let Some(link) = &issue.github else {
            return section
                .child("紐づけていません。")
                .child(div().flex().child(self.detail_button(
                    "issue-graph-github-link-button".into(),
                    "紐づける".into(),
                    DetailAction::LinkGithub(number),
                    cx,
                )));
        };
        let name = link.to_string();
        let selector = format!("issue-graph-github-link:{name}");
        let mut section = section.child(
            div()
                .debug_selector(move || selector.clone())
                .text_color(hsla(theme.title_text))
                .child(name),
        );
        match self.links.get(link) {
            None | Some(LinkRead::Reading) => section = section.child("読み込み中です。"),
            Some(LinkRead::Failed(why)) => {
                section = section.child(
                    div()
                        .debug_selector(|| "issue-graph-github-error".into())
                        .child(format!("読めませんでした。{why}")),
                );
            }
            Some(LinkRead::Read(read)) => {
                section = section.children(self.read_issue(read, issue.state));
            }
        }
        section.child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(4.))
                .child(self.detail_button(
                    "issue-graph-github-open".into(),
                    "GitHub で開く".into(),
                    DetailAction::OpenUrl(link.url()),
                    cx,
                ))
                .child(self.detail_button(
                    "issue-graph-github-relink".into(),
                    "変える".into(),
                    DetailAction::LinkGithub(number),
                    cx,
                ))
                .child(self.detail_button(
                    "issue-graph-github-unlink".into(),
                    "外す".into(),
                    DetailAction::UnlinkGithub(number),
                    cx,
                )),
        )
    }

    /// What GitHub says of a linked issue: its title and state, the pull
    /// requests that close it, and that it is closed while the local
    /// issue in `local` is not.
    fn read_issue(&self, read: &LinkedIssue, local: LocalIssueState) -> Vec<AnyElement> {
        let theme = &self.theme;
        let title = one_line(&read.title);
        let title_selector = format!("issue-graph-github-title:{title}");
        let (state, color) = match read.state {
            IssueState::Open => ("Open", theme.working),
            IssueState::Closed(_) => ("Closed", theme.done),
        };
        let state_selector = format!("issue-graph-github-state:{state}");
        let mut shown = vec![
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .debug_selector(move || title_selector.clone())
                        .min_w_0()
                        .child(title),
                )
                .child(
                    div()
                        .debug_selector(move || state_selector.clone())
                        .child(crate::design::pill(state, color, theme.font_size, false)),
                )
                .into_any_element(),
        ];
        shown.extend(read.closing_prs.iter().map(|pr| {
            super::pull_request_row(pr, "issue-graph-github-pr", theme).into_any_element()
        }));
        if read.state != IssueState::Open && local == LocalIssueState::Open {
            shown.push(
                div()
                    .debug_selector(|| "issue-graph-github-closed-note".into())
                    .text_color(hsla(theme.title_text))
                    .child(
                        "GitHub の Issue は閉じています。ローカルの Issue は開いたままなので、\
                         終わっていれば閉じてください。",
                    )
                    .into_any_element(),
            );
        }
        shown
    }

    /// The directory of the repository whose local issues a local issue
    /// made of an issue of GitHub goes to.
    fn directory_for_local(&self) -> Option<PathBuf> {
        match self.target.as_ref()? {
            EpicTarget::Directory { directory, .. }
            | EpicTarget::RepositoryDirectory { directory } => Some(directory.clone()),
            EpicTarget::Repository { .. } | EpicTarget::RepositoryAll { .. } => {
                self.matching_repositories.first().cloned()
            }
            EpicTarget::LocalRepositories { .. } => None,
        }
    }

    /// The issue of GitHub `number` of the graph, as a link.
    pub(super) fn github_link_of(&self, number: u64) -> Option<GithubLink> {
        if self.reader.is_local() {
            return None;
        }
        let node = self.model.as_ref()?.node(number)?;
        parse_github_link(&node.url, None).ok()
    }

    /// Makes a local issue of the issue of GitHub `number`, with its
    /// title and body as GitHub has them now and the link to it, unless
    /// a local issue is linked to it already.
    pub(super) fn make_local(&mut self, number: u64, cx: &mut Context<Self>) {
        let Some(link) = self.github_link_of(number) else {
            return;
        };
        self.told = None;
        let Some(directory) = self.directory_for_local() else {
            self.notice = Some(
                "ローカルの Issue を置くリポジトリが分かりません。\
                 リポジトリのペインから Issues タブを開き直してください。"
                    .to_owned(),
            );
            cx.notify();
            return;
        };
        let reader = self.linked_reader.clone();
        let made = cx.background_spawn(async move {
            let root = Git::default().main_checkout(&directory).map_err(|_| {
                "git リポジトリが見つからないので、ローカルの Issue を置けません。".to_owned()
            })?;
            let made = make_local_issue(&*reader, &root, &link)?;
            Ok::<_, String>(made)
        });
        self._made_local = Some(cx.spawn(async move |this, cx| {
            let made = made.await;
            let _ = this.update(cx, |this, cx| {
                match made {
                    Ok(made) => {
                        this.notice = None;
                        this.told = Some(format!(
                            "ローカルの Issue #{made} を作りました。ローカルの Issue の一覧で開けます。"
                        ));
                    }
                    Err(why) => this.notice = Some(why),
                }
                cx.notify();
            });
        }));
    }
}

/// Makes a local issue in the repository at `root` of the issue `link`
/// of GitHub, and gives its number, or says why not.
fn make_local_issue(
    reader: &dyn LinkedIssueReader,
    root: &Path,
    link: &GithubLink,
) -> Result<u64, String> {
    let why = |error: LocalIssuesError| crate::issue_graph::local_error_guidance(&error).0;
    match read_local_issues(root) {
        Ok(issues) => {
            if let Some(linked) = issues
                .issues
                .iter()
                .find(|issue| issue.github.as_ref() == Some(link))
            {
                return Err(format!(
                    "{link} は、ローカルの Issue #{} に紐づいています。",
                    linked.number
                ));
            }
        }
        Err(LocalIssuesError::Missing) => {}
        Err(error) => return Err(why(error)),
    }
    let read = reader.fetch_issue(link)?;
    let new = imported_issue(link, &read.title, &read.body);
    change_local_issues(root, LocalIssueChange::Create(new))
        .map(|made| made.number)
        .map_err(why)
}

pub(super) enum LinkPromptEvent {
    Confirmed(String),
    Cancelled,
}

/// The field for the issue of GitHub to link a local issue to.
pub(super) struct LinkPrompt {
    editor: Entity<NameEditor>,
    error: Option<String>,
    theme: CommandPaletteTheme,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<LinkPromptEvent> for LinkPrompt {}

impl LinkPrompt {
    fn new(theme: CommandPaletteTheme, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| NameEditor::new("", theme.clone(), cx).without_underline());
        let observe = cx.observe(&editor, |this, _, cx| {
            if this.error.is_some() {
                this.error = None;
                cx.notify();
            }
        });
        let events = cx.subscribe(&editor, |_, _, event, cx| match event {
            NameEditorEvent::Confirmed(text) => cx.emit(LinkPromptEvent::Confirmed(text.clone())),
            NameEditorEvent::Cancelled => cx.emit(LinkPromptEvent::Cancelled),
        });
        Self {
            editor,
            error: None,
            theme,
            _subscriptions: [observe, events],
        }
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus_handle().clone()
    }

    fn failed(&mut self, why: String, cx: &mut Context<Self>) {
        self.error = Some(why);
        cx.notify();
    }
}

impl Render for LinkPrompt {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        let small = px(crate::theme::small_text(theme.font_size));
        div()
            .id("github-link-prompt")
            .debug_selector(|| "github-link-prompt".into())
            .occlude()
            .w(px(super::PROMPT_WIDTH))
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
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
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("GitHub の Issue に紐づける"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child("Issue の番号か URL")
                    .child(
                        div()
                            .text_size(small)
                            .text_color(hsla(theme.secondary_text))
                            .child(
                                "例: 12、owner/name#12、https://github.com/owner/name/issues/12",
                            ),
                    ),
            )
            .child(
                div()
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(crate::theme::RADIUS_CONTROL))
                    .bg(hsla(theme.input_background))
                    .border_1()
                    .border_color(hsla(theme.accent))
                    .child(self.editor.clone()),
            )
            .when_some(self.error.clone(), |el, error| {
                el.child(
                    div()
                        .debug_selector(|| "github-link-prompt-error".into())
                        .text_size(small)
                        .text_color(hsla(theme.error))
                        .child(error),
                )
            })
            .child(
                div()
                    .text_size(small)
                    .text_color(hsla(theme.secondary_text))
                    .child("Enter で紐づけ、Esc でやめます。GitHub には何も書き込みません。"),
            )
    }
}
