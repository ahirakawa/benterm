//! The Issues tab over the local issues of several repositories at once:
//! those of `[auto_issues]` and those of the open workspaces, in one list
//! with a search, filters and a choice of order.
//!
//! The tab keeps what it read of each repository. The repository of the
//! selected row is the one the fields of the tab of one repository are
//! of, so the details and their buttons act on it as they would there.
//! Which repositories there are and which of their issues are shown, in
//! what order, is decided in `benterm_task`'s `issue_list`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use benterm_github::{Repository, RepositoryIssues};
use benterm_task::{
    IssueOrder, IssueQuery, ListedIssue, LocalIssuePriority, LocalIssues, MarkStore, MarkedIssue,
    RepositoryProblem, TaskError, issue_repositories, listed_issues,
};
use gpui::{
    AnyElement, AppContext, Context, ElementId, Entity, FontWeight, InteractiveElement,
    IntoElement, MouseButton, ParentElement, StatefulInteractiveElement, Styled, Subscription, div,
    px,
};

use super::{EpicReader, IssueGraphEvent, IssueGraphView, IssueTaskDetails, LoadedIssues, now_ms};
use crate::issue_graph::{IssueGraphModel, IssueGroup, IssueReadError, read_error_guidance};
use crate::local_issues::{local_repository, local_root};
use crate::name_editor::{CancelName, ConfirmName, NameEditor};
use crate::sidebar_rows::repository_name;
use crate::tasks::IssueAgentState;
use crate::terminal_view::hsla;
use crate::theme::CommandPaletteTheme;

/// What the tasks of a repository say of its issues.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct IssueTaskStates {
    pub agents: BTreeMap<u64, IssueAgentState>,
    pub details: BTreeMap<u64, IssueTaskDetails>,
}

/// What was read of a repository.
pub(super) struct AllRepository {
    repository: Repository,
    issues: RepositoryIssues,
    local: LocalIssues,
    marked: Result<Vec<MarkedIssue>, TaskError>,
    model: IssueGraphModel,
}

impl AllRepository {
    fn root(&self) -> &Path {
        local_root(&self.repository).unwrap_or(Path::new(""))
    }
}

/// What was read of a repository, before its model is made.
struct ReadRepository {
    repository: Repository,
    issues: RepositoryIssues,
    local: LocalIssues,
    marked: Result<Vec<MarkedIssue>, TaskError>,
}

/// What a read of the repositories found.
pub(super) struct AllRead {
    repositories: Vec<ReadRepository>,
    /// The name of each repository that could not be read, and why.
    problems: Vec<(String, String)>,
}

/// The local issues of several repositories, while the tab shows them.
pub(super) struct AllLocal {
    repositories: Vec<AllRepository>,
    problems: Vec<(String, String)>,
    /// Whether they have been read once.
    read: bool,
    /// By the main checkout of each repository.
    states: BTreeMap<PathBuf, IssueTaskStates>,
    /// The directories of the open tasks of each repository, by its main
    /// checkout.
    matching: BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    query: IssueQuery,
    /// The field of the search, once there is a theme to draw it with.
    search: Option<Entity<NameEditor>>,
    _search: Vec<Subscription>,
    /// Whether the rows under Done are shown.
    done_open: bool,
}

impl AllLocal {
    pub(super) fn new(
        theme: Option<CommandPaletteTheme>,
        cx: &mut Context<IssueGraphView>,
    ) -> Self {
        let search = theme.map(|theme| cx.new(|cx| NameEditor::new("", theme, cx)));
        let mut subscriptions = Vec::new();
        if let Some(search) = &search {
            subscriptions.push(cx.observe(search, |this, search, cx| {
                let text = search.read(cx).text().to_owned();
                if let Some(all) = &mut this.all
                    && all.query.search != text
                {
                    all.query.search = text;
                    cx.notify();
                }
            }));
        }
        Self {
            repositories: Vec::new(),
            problems: Vec::new(),
            read: false,
            states: BTreeMap::new(),
            matching: BTreeMap::new(),
            query: IssueQuery::default(),
            search,
            _search: subscriptions,
            done_open: false,
        }
    }

    /// The top directories of the repositories read.
    pub(super) fn roots(&self) -> Vec<PathBuf> {
        self.repositories
            .iter()
            .map(|known| known.root().to_path_buf())
            .collect()
    }

    pub(super) fn models(&self) -> impl Iterator<Item = &IssueGraphModel> {
        self.repositories.iter().map(|repository| &repository.model)
    }

    fn repository(&self, root: &Path) -> Option<&AllRepository> {
        self.repositories.iter().find(|known| known.root() == root)
    }

    /// The shown issues under each heading, in the order chosen.
    fn arranged(&self) -> Vec<(IssueGroup, Vec<ListedIssue>)> {
        let repositories = self
            .repositories
            .iter()
            .map(|known| (known.root(), &known.local, &known.model));
        arrange_together(repositories, &self.query)
    }
}

/// The issues of `repositories` that `query` shows under each heading,
/// every heading in its order: each repository by the top directory of
/// its main checkout, its issues and its model.
pub(crate) fn arrange_together<'a>(
    repositories: impl IntoIterator<Item = (&'a Path, &'a LocalIssues, &'a IssueGraphModel)>,
    query: &IssueQuery,
) -> Vec<(IssueGroup, Vec<ListedIssue>)> {
    let repositories: Vec<_> = repositories.into_iter().collect();
    let read: Vec<(PathBuf, LocalIssues)> = repositories
        .iter()
        .map(|(root, local, _)| (root.to_path_buf(), (*local).clone()))
        .collect();
    let listed = listed_issues(&read);
    let group_of = |listed: &ListedIssue| {
        let (_, _, model) = repositories
            .iter()
            .find(|(root, _, _)| *root == listed.root)?;
        model.node(listed.issue.number)?.group()
    };
    IssueGroup::LOCAL
        .into_iter()
        .map(|group| {
            let under = listed
                .iter()
                .filter(|listed| group_of(listed) == Some(group))
                .cloned()
                .collect();
            (group, query.arrange(under))
        })
        .collect()
}

/// Reads the local issues of the repositories of `listed` and of
/// `workspaces`, and their marks. It runs git and reads files, so it is
/// not for the main thread.
pub(super) fn read_all(
    reader: &dyn EpicReader,
    marks: &MarkStore,
    listed: &[PathBuf],
    workspaces: &[PathBuf],
) -> AllRead {
    let found = issue_repositories(listed, workspaces, |directory| {
        let repository = reader
            .repository_from_dir(directory)
            .map_err(|error| error.to_string())?;
        local_root(&repository)
            .map(Path::to_path_buf)
            .ok_or_else(|| format!("{repository} is not a local directory"))
    });
    let mut read = AllRead {
        repositories: Vec::new(),
        problems: found
            .problems
            .iter()
            .map(|(folder, problem)| {
                let why = match problem {
                    RepositoryProblem::NoFolder => "フォルダーがありません。",
                    RepositoryProblem::NotRepository(_) => "git リポジトリではありません。",
                };
                (repository_name(folder), why.to_owned())
            })
            .collect(),
    };
    for found in &found.repositories {
        let name = repository_name(&found.root);
        let Some(repository) = local_repository(&found.root) else {
            let why = "リポジトリのパスを文字として読めませんでした。";
            read.problems.push((name, why.to_owned()));
            continue;
        };
        match reader.fetch_repository_issues(&repository) {
            Ok(issues) => {
                let local = reader.local_issues(&repository).unwrap_or_default();
                let marked = marks.local_issues(&found.root);
                read.repositories.push(ReadRepository {
                    repository,
                    issues,
                    local,
                    marked,
                });
            }
            Err(IssueReadError::Local(error)) if found.passes_over(&error) => {}
            Err(error) => read.problems.push((name, read_error_guidance(&error).0)),
        }
    }
    read
}

impl IssueGraphView {
    /// Whether the local issues of several repositories are shown.
    pub fn shows_all_repositories(&self) -> bool {
        self.all.is_some()
    }

    /// The main checkout of the repository of the selected issue, if it
    /// is a local one.
    pub fn selected_repository(&self) -> Option<PathBuf> {
        self.selected?;
        local_root(self.resolved_repo.as_ref()?).map(Path::to_path_buf)
    }

    /// The rows under each heading, by the main checkout of the
    /// repository and the number, while several repositories are shown;
    /// also those under a closed heading.
    pub fn rows_together(&self) -> Vec<(IssueGroup, Vec<(PathBuf, u64)>)> {
        let Some(all) = &self.all else {
            return Vec::new();
        };
        all.arranged()
            .into_iter()
            .map(|(group, rows)| {
                let rows = rows.into_iter().map(|row| (row.root, row.issue.number));
                (group, rows.collect())
            })
            .collect()
    }

    /// The directories of the open tasks of each repository, while
    /// several are shown.
    pub(crate) fn matching_together(&self) -> Option<&BTreeMap<PathBuf, BTreeSet<PathBuf>>> {
        self.all.as_ref().map(|all| &all.matching)
    }

    /// Takes what the tasks say of the issues of each repository.
    pub(crate) fn set_task_states_together(
        &mut self,
        states: BTreeMap<PathBuf, IssueTaskStates>,
        cx: &mut Context<Self>,
    ) {
        let Some(all) = &mut self.all else {
            return;
        };
        if all.states == states {
            return;
        }
        all.states = states;
        self.rebuild_all();
        if let Some(root) = self.resolved_repo.as_ref().and_then(local_root) {
            let root = root.to_path_buf();
            self.focus_repository(&root);
        }
        cx.notify();
    }

    pub(super) fn task_details_together(&self, root: &Path) -> &BTreeMap<u64, IssueTaskDetails> {
        static NONE: BTreeMap<u64, IssueTaskDetails> = BTreeMap::new();
        let states = self.all.as_ref().and_then(|all| all.states.get(root));
        states.map_or(&NONE, |states| &states.details)
    }

    /// Makes the model of each repository again.
    fn rebuild_all(&mut self) {
        let Some(mut all) = self.all.take() else {
            return;
        };
        for known in &mut all.repositories {
            let states = all.states.get(known.root()).cloned().unwrap_or_default();
            let loaded = LoadedIssues::Repository(known.issues.clone());
            known.model = self.model_of(&loaded, &states.agents, &states.details);
        }
        self.all = Some(all);
    }

    /// Makes the repository whose main checkout is `root` the one the
    /// details are of. The selection is kept only within it. Returns
    /// whether it was read.
    pub(super) fn focus_repository(&mut self, root: &Path) -> bool {
        let Some(all) = &self.all else {
            return false;
        };
        let Some(known) = all.repository(root) else {
            return false;
        };
        let repository = known.repository.clone();
        let issues = known.issues.clone();
        let marked = known.marked.clone();
        let states = all.states.get(root).cloned().unwrap_or_default();
        let matching = all.matching.get(root).cloned().unwrap_or_default();
        if self.resolved_repo.as_ref() != Some(&repository) {
            self.selected = None;
            self.mark_form = None;
        }
        self.resolved_repo = Some(repository);
        self.loaded = Some(LoadedIssues::Repository(issues));
        self.marked = marked;
        self.agent_states = states.agents;
        self.task_details = states.details;
        self.matching_repositories = matching;
        self.rebuild_model();
        true
    }

    /// Puts what the tab has of the repository of the details back among
    /// those of the others, after it changed.
    pub(super) fn keep_in_all(&mut self) {
        let (Some(all), Some(repository)) = (&mut self.all, &self.resolved_repo) else {
            return;
        };
        let Some(known) = all
            .repositories
            .iter_mut()
            .find(|known| known.repository == *repository)
        else {
            return;
        };
        if let Some(LoadedIssues::Repository(issues)) = &self.loaded {
            known.issues = issues.clone();
        }
        if let Some(local) = self.reader.local_issues(repository) {
            known.local = local;
        }
        if let Some(model) = &self.model {
            known.model = model.clone();
        }
        known.marked = self.marked.clone();
    }

    /// Reads every repository on a background thread.
    pub(super) fn fetch_together(
        &mut self,
        listed: Vec<PathBuf>,
        workspaces: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let reader = self.reader.clone();
        let marks = self.mark_store.clone();
        self.loading = true;
        cx.notify();
        let read =
            cx.background_spawn(async move { read_all(&*reader, &marks, &listed, &workspaces) });
        self._fetch = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                if this.shown {
                    this.take_all(read, cx);
                }
            });
        }));
    }

    fn take_all(&mut self, read: AllRead, cx: &mut Context<Self>) {
        let Some(mut all) = self.all.take() else {
            return;
        };
        self.loading = false;
        self.error = None;
        self.last_fetched_ms = Some(now_ms());
        all.repositories = read
            .repositories
            .into_iter()
            .map(|read| {
                let ReadRepository {
                    repository,
                    issues,
                    local,
                    marked,
                } = read;
                let root = local_root(&repository).unwrap_or(Path::new(""));
                let states = all.states.get(root).cloned().unwrap_or_default();
                let loaded = LoadedIssues::Repository(issues.clone());
                let model = self.model_of(&loaded, &states.agents, &states.details);
                AllRepository {
                    repository,
                    issues,
                    local,
                    marked,
                    model,
                }
            })
            .collect();
        all.problems = read.problems;
        all.read = true;
        // A filter of a repository that is gone would hide every row.
        let roots: Vec<PathBuf> = all
            .repositories
            .iter()
            .map(|known| known.root().to_path_buf())
            .collect();
        all.query
            .repositories
            .retain(|root| roots.iter().any(|known| known == root));
        self.all = Some(all);
        let current = self.resolved_repo.as_ref().and_then(local_root);
        let current = current
            .filter(|root| roots.iter().any(|known| known == root))
            .map(Path::to_path_buf)
            .or_else(|| roots.first().cloned());
        match current {
            Some(root) => {
                self.focus_repository(&root);
            }
            None => {
                self.resolved_repo = None;
                self.loaded = None;
                self.model = None;
                self.selected = None;
            }
        }
        self.refresh_matching_together(cx);
        self.read_links(false, cx);
        cx.notify();
    }

    /// Finds, on a background thread, which directories of the open
    /// tasks are of each repository.
    pub(super) fn refresh_matching_together(&mut self, cx: &mut Context<Self>) {
        let Some(all) = &self.all else {
            return;
        };
        let roots: BTreeSet<PathBuf> = all
            .repositories
            .iter()
            .map(|known| known.root().to_path_buf())
            .collect();
        let reader = self.reader.clone();
        let directories = self.task_repositories.clone();
        let matching = cx.background_spawn(async move {
            let mut matching: BTreeMap<PathBuf, BTreeSet<PathBuf>> = BTreeMap::new();
            for directory in directories {
                let Ok(repository) = reader.repository_from_dir(&directory) else {
                    continue;
                };
                if let Some(root) = local_root(&repository).filter(|root| roots.contains(*root)) {
                    matching
                        .entry(root.to_path_buf())
                        .or_default()
                        .insert(directory);
                }
            }
            matching
        });
        self._match_tasks = Some(cx.spawn(async move |this, cx| {
            let matching = matching.await;
            let _ = this.update(cx, |this, cx| {
                let Some(all) = &mut this.all else {
                    return;
                };
                if all.matching != matching {
                    all.matching = matching;
                    cx.emit(IssueGraphEvent::TaskRepositoriesChanged);
                }
            });
        }));
    }

    /// The rows that can be selected, from the top: those under a closed
    /// heading are not.
    fn rows_shown_together(&self) -> Vec<(PathBuf, u64)> {
        let Some(all) = &self.all else {
            return Vec::new();
        };
        all.arranged()
            .into_iter()
            .filter(|(group, _)| *group != IssueGroup::Done || all.done_open)
            .flat_map(|(_, rows)| rows)
            .map(|row| (row.root, row.issue.number))
            .collect()
    }

    pub(super) fn navigate_together(&mut self, down: bool, cx: &mut Context<Self>) {
        let rows = self.rows_shown_together();
        let current = self.selected_repository();
        let at = current.and_then(|root| {
            let number = self.selected?;
            rows.iter()
                .position(|(of, other)| *of == root && *other == number)
        });
        let next = match at {
            Some(at) if down => rows.get(at + 1).or(rows.get(at)),
            Some(at) => rows.get(at.saturating_sub(1)),
            None => rows.first(),
        };
        if let Some((root, number)) = next.cloned() {
            self.focus_repository(&root);
            self.selected = Some(number);
            cx.notify();
        }
    }

    fn set_query(&mut self, change: impl FnOnce(&mut IssueQuery), cx: &mut Context<Self>) {
        if let Some(all) = &mut self.all {
            change(&mut all.query);
            cx.notify();
        }
    }

    /// Shows every issue again.
    fn clear_query(&mut self, cx: &mut Context<Self>) {
        let Some(all) = &mut self.all else {
            return;
        };
        let order = all.query.order;
        all.query = IssueQuery {
            order,
            ..IssueQuery::default()
        };
        if let Some(search) = all.search.clone() {
            search.update(cx, |search, cx| search.clear(cx));
        }
        cx.notify();
    }

    /// A button that is on or off, which says so in its text too.
    fn choice(
        &self,
        selector: String,
        label: String,
        on: bool,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = &self.theme;
        let text = if on { format!("✓ {label}") } else { label };
        div()
            .id(ElementId::Name(selector.clone().into()))
            .debug_selector(move || selector.clone())
            .flex_none()
            .px(px(8.))
            .py(px(3.))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(if on {
                theme.selected_border
            } else {
                theme.border
            }))
            .bg(hsla(if on {
                theme.range_active_background
            } else {
                theme.node_background
            }))
            .text_color(hsla(theme.title_text))
            .cursor_pointer()
            .hover(|el| el.border_color(hsla(theme.selected_border)))
            .child(text)
            .on_click(cx.listener(move |this, _, _, cx| press(this, cx)))
    }

    /// The search, the filters and the order, above the list.
    pub(super) fn filter_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let all = self.all.as_ref()?;
        let theme = &self.theme;
        let small = px(crate::theme::small_text(theme.font_size));
        let label = |text: &'static str| {
            div()
                .flex_none()
                .text_color(hsla(theme.label_text))
                .child(text)
        };
        let search = all.search.clone().map(|search| {
            div()
                .id("issue-search")
                .debug_selector(|| "issue-search".into())
                .w(px(280.))
                .px(px(6.))
                .py(px(2.))
                .rounded(px(crate::theme::RADIUS_CONTROL))
                .border_1()
                .border_color(hsla(theme.border))
                .bg(hsla(theme.node_background))
                // Enter and Esc go back to the list.
                .capture_action(cx.listener(|this, _: &ConfirmName, window, cx| {
                    window.focus(&this.focus, cx);
                }))
                .capture_action(cx.listener(|this, _: &CancelName, window, cx| {
                    window.focus(&this.focus, cx);
                }))
                .child(search)
        });
        let mut orders = div().flex().items_center().gap(px(4.)).child(label("並び"));
        for order in IssueOrder::ALL {
            let (id, text) = match order {
                IssueOrder::Rank => ("rank", "決まりの順"),
                IssueOrder::Created => ("created", "作成の新しい順"),
                IssueOrder::Updated => ("updated", "更新の新しい順"),
            };
            orders = orders.child(self.choice(
                format!("issue-order-{id}"),
                text.to_owned(),
                all.query.order == order,
                move |this, cx| this.set_query(|query| query.order = order, cx),
                cx,
            ));
        }
        let mut repositories = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .child(label("リポジトリ"));
        for known in &all.repositories {
            let root = known.root().to_path_buf();
            let name = repository_name(&root);
            let on = all.query.repositories.contains(&root);
            repositories = repositories.child(self.choice(
                format!("issue-filter-repository-{name}"),
                name,
                on,
                move |this, cx| {
                    let root = root.clone();
                    this.set_query(
                        |query| {
                            if !query.repositories.remove(&root) {
                                query.repositories.insert(root);
                            }
                        },
                        cx,
                    )
                },
                cx,
            ));
        }
        let mut priorities = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .child(label("優先度"));
        let choices = LocalIssuePriority::ALL.into_iter().map(Some).chain([None]);
        for priority in choices {
            let (id, text) = match priority {
                Some(priority) => (priority.label(), priority.label()),
                None => ("None", "優先度なし"),
            };
            priorities = priorities.child(self.choice(
                format!("issue-filter-priority-{id}"),
                text.to_owned(),
                all.query.priorities.contains(&priority),
                move |this, cx| {
                    this.set_query(
                        |query| {
                            if !query.priorities.remove(&priority) {
                                query.priorities.insert(priority);
                            }
                        },
                        cx,
                    )
                },
                cx,
            ));
        }
        let clear = (!all.query.shows_all()).then(|| {
            self.choice(
                "issue-filter-clear".to_owned(),
                "条件を外す".to_owned(),
                false,
                |this, cx| this.clear_query(cx),
                cx,
            )
        });
        Some(
            div()
                .id("issue-filter-bar")
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(12.))
                .border_b_1()
                .border_color(hsla(theme.border))
                .text_size(small)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(label("検索"))
                                .children(search),
                        )
                        .child(orders),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(12.))
                        .child(repositories)
                        .child(priorities)
                        .children(clear),
                )
                .into_any_element(),
        )
    }

    /// The issues of every repository under the headings, with a line
    /// for each repository that could not be read.
    pub(super) fn list_together(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(all) = &self.all else {
            return div().into_any_element();
        };
        let theme = &self.theme;
        let mut list = div()
            .id("issue-list")
            .debug_selector(|| "issue-list".into())
            .size_full()
            .overflow_y_scroll()
            .px(px(12.))
            .py(px(12.))
            .flex()
            .flex_col()
            .gap(px(14.));
        for (name, why) in &all.problems {
            let selector = format!("issue-repository-problem-{name}");
            list = list.child(
                div()
                    .debug_selector(move || selector.clone())
                    .pl(px(8.))
                    .border_l_2()
                    .border_color(hsla(theme.error))
                    .text_color(hsla(theme.title_text))
                    .child(format!("{name} の Issue を読めませんでした。{why}")),
            );
        }
        if !all.read {
            let text = div()
                .text_color(hsla(theme.label_text))
                .child("Issue を読み込んでいます…");
            return list.child(text).into_any_element();
        }
        if all.repositories.is_empty() {
            let text = div().text_color(hsla(theme.label_text)).child(
                "ローカルの Issue を持つリポジトリがありません。設定の [auto_issues] に\
                 リポジトリを足すか、リポジトリのワークスペースを開いてください。",
            );
            return list.child(text).into_any_element();
        }
        let arranged = all.arranged();
        if !all.query.shows_all() && arranged.iter().all(|(_, rows)| rows.is_empty()) {
            list = list.child(
                div()
                    .debug_selector(|| "issue-list-no-match".into())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(hsla(theme.label_text))
                    .child("条件に合う Issue がありません。")
                    .child(self.choice(
                        "issue-list-clear".to_owned(),
                        "条件を外す".to_owned(),
                        false,
                        |this, cx| this.clear_query(cx),
                        cx,
                    )),
            );
        }
        for (group, rows) in arranged {
            let label = group.label();
            let closed = group == IssueGroup::Done && !all.done_open;
            let toggle = (group == IssueGroup::Done && !rows.is_empty()).then(|| {
                let text = if closed { "開く" } else { "閉じる" };
                div()
                    .id("issue-group-toggle-Done")
                    .debug_selector(|| "issue-group-toggle-Done".into())
                    .px(px(6.))
                    .rounded(px(crate::theme::RADIUS_CONTROL))
                    .border_1()
                    .border_color(hsla(theme.border))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(hsla(theme.title_text))
                    .cursor_pointer()
                    .hover(|el| el.border_color(hsla(theme.selected_border)))
                    .child(text)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.focus(&this.focus, cx);
                            if let Some(all) = &mut this.all {
                                all.done_open = !all.done_open;
                            }
                            cx.notify();
                        }),
                    )
            });
            let heading = div()
                .debug_selector(move || format!("issue-group-{label}"))
                .flex()
                .items_center()
                .gap(px(6.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(theme.title_text))
                .child(label)
                .child(
                    div()
                        .font_weight(FontWeight::NORMAL)
                        .text_color(hsla(theme.label_text))
                        .child(rows.len().to_string()),
                )
                .children(toggle);
            let mut section = div().flex().flex_col().gap(px(4.)).child(heading);
            if rows.is_empty() {
                section = section.child(
                    div()
                        .debug_selector(move || format!("issue-group-none-{label}"))
                        .pl(px(2.))
                        .text_color(hsla(theme.label_text))
                        .child("なし"),
                );
            }
            if !closed {
                for row in &rows {
                    let Some(known) = all.repository(&row.root) else {
                        continue;
                    };
                    let Some(node) = known.model.node(row.issue.number) else {
                        continue;
                    };
                    section = section.child(self.row(&known.model, node, Some(&row.root), cx));
                }
            }
            list = list.child(section);
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.toolbar(false, cx))
            .child(div().flex_1().min_h_0().child(list))
            .into_any_element()
    }
}
