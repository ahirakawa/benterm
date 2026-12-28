//! The form for a new task: the repository, the task's name, its branch,
//! the role of its agent and what the agent is to do.
//!
//! Tab and Shift-Tab move between the fields, Left and Right choose the
//! role while the roles have the keyboard, Enter makes the task and
//! Escape gives up. Space, or a click with Shift, keeps a role chosen
//! while another is chosen: the form then makes a task for each, up to
//! [`MAX_TASKS_AT_ONCE`], all with the same work. When the task cannot be made the form stays and says
//! why, so that the name can be put right. A shell takes no work, so the
//! form makes no task that would drop what was written.
//!
//! What was written in a form that is closed without making its task is
//! kept as long as the window, and is there when the form opens again.

use benterm_config::{Agent, Layout, Role, TaskAgent};
use std::path::PathBuf;

use benterm_task::{
    Git, IssueOrigin, MAX_TASKS_AT_ONCE, TaskError, TaskErrorKind, branch_for_each, branch_of_name,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, InteractiveElement, IntoElement,
    KeyBinding, MouseButton, MouseDownEvent, ParentElement, Render, Styled, Subscription, Window,
    actions, div, px,
};

use crate::BentermWindow;
use crate::name_editor::{NameEditor, NameEditorEvent};
use crate::program_icon::ProgramIcon;
use crate::roles::role_label;
use crate::sidebar;
use crate::tasks::{NewTask, TaskRequest, TaskStarted, typed_directory};
use crate::terminal_view::hsla;
use crate::theme::{CommandPaletteTheme, ProgramColors};

actions!(
    task_form,
    [
        NextField,
        /// Moves the keyboard to the field before.
        PreviousField,
        NextRole,
        /// Chooses the role before.
        PreviousRole,
        /// Keeps the role chosen while another is chosen, or no more.
        AddRole,
        NextLayout,
        /// Chooses the layout before.
        PreviousLayout,
        SubmitTask,
        /// Closes the form without making a task.
        CancelTask,
    ]
);

const KEY_CONTEXT: &str = "TaskForm";
/// The key context of the row of roles, which has no text to type.
const ROLES_CONTEXT: &str = "TaskFormRoles";
/// The key context of the row of layouts.
const LAYOUTS_CONTEXT: &str = "TaskFormLayouts";

const WIDTH: f32 = 560.;
/// How far below the top of the window the form floats.
const TOP: f32 = 48.;
/// The least height of the field for what the agent is to do, with its
/// name: room for three lines.
const WORK_MIN_HEIGHT: f32 = 96.;

pub fn bind_keys(cx: &mut App) {
    let (form, roles) = (Some(KEY_CONTEXT), Some(ROLES_CONTEXT));
    let layouts = Some(LAYOUTS_CONTEXT);
    cx.bind_keys([
        // Beside Cmd-N, which makes a workspace without a task.
        KeyBinding::new("cmd-shift-n", NewTask, Some(sidebar::KEY_CONTEXT)),
        KeyBinding::new("tab", NextField, form),
        KeyBinding::new("shift-tab", PreviousField, form),
        // From any field; the field of several lines takes it itself.
        KeyBinding::new("cmd-enter", SubmitTask, form),
        KeyBinding::new("right", NextRole, roles),
        KeyBinding::new("left", PreviousRole, roles),
        KeyBinding::new("space", AddRole, roles),
        KeyBinding::new("enter", SubmitTask, roles),
        KeyBinding::new("cmd-enter", SubmitTask, roles),
        KeyBinding::new("escape", CancelTask, roles),
        KeyBinding::new("right", NextLayout, layouts),
        KeyBinding::new("left", PreviousLayout, layouts),
        KeyBinding::new("enter", SubmitTask, layouts),
        KeyBinding::new("cmd-enter", SubmitTask, layouts),
        KeyBinding::new("escape", CancelTask, layouts),
    ]);
}

/// What the form holds when Enter is pressed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskFormValues {
    pub repository: String,
    pub name: String,
    pub branch: String,
    pub role: Option<String>,
    /// The layout the task's workspace opens with, in place of the role.
    pub layout: Option<String>,
    /// The issue the form was opened for.
    pub issue: Option<IssueOrigin>,
    pub work: String,
}

impl TaskFormValues {
    /// The issue the form is opened for, with the repository it is of.
    fn opened_for(&self) -> Option<(IssueOrigin, String)> {
        self.issue.map(|issue| (issue, self.repository.clone()))
    }
}

/// The agents the form starts without a role, after the roles: the one
/// of the settings, or with no role at all, Claude Code, Codex and
/// Antigravity, the one of the settings with its model.
fn direct_agents(roles: &[Role], default_agent: Option<&TaskAgent>) -> Vec<TaskAgent> {
    if !roles.is_empty() {
        return default_agent.cloned().into_iter().collect();
    }
    [Agent::Claude, Agent::Codex, Agent::Antigravity]
        .into_iter()
        .map(|agent| {
            default_agent
                .filter(|configured| configured.agent == agent)
                .cloned()
                .unwrap_or(TaskAgent { agent, model: None })
        })
        .collect()
}

/// The place among the roles of the direct agent `agent`.
fn place_of_agent(roles: &[Role], agents: &[TaskAgent], agent: Agent) -> Option<usize> {
    let at = agents.iter().position(|direct| direct.agent == agent)?;
    Some(roles.len() + at)
}

/// What is chosen among the roles before the user chooses: the role the
/// form is opened with, the agent of the settings, or the first role.
fn default_role(
    defaults: &TaskFormValues,
    roles: &[Role],
    agents: &[TaskAgent],
    default_agent: Option<&TaskAgent>,
) -> Option<usize> {
    defaults
        .role
        .as_ref()
        .and_then(|name| roles.iter().position(|role| &role.name == name))
        .or_else(|| default_agent.and_then(|agent| place_of_agent(roles, agents, agent.agent)))
        .or_else(|| (!roles.is_empty()).then_some(0))
}

const NO_NAME: &str = "Task に名前を入れてください。";
const NOT_A_REPOSITORY: &str =
    "このフォルダは git のリポジトリではありません。リポジトリのフォルダを入れてください。";

/// What the form tells the window.
pub enum TaskFormEvent {
    Submitted(TaskFormValues, Option<TaskAgent>),
    /// A task for each of two or more roles or agents.
    SubmittedMany(TaskFormValues, Vec<TaskChoice>),
    Cancelled,
}

/// One of the roles or agents a task is made for, when there are more.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskChoice {
    pub role: Option<String>,
    pub agent: Option<TaskAgent>,
    /// The name of the role or the agent, which goes after the branch.
    pub name: String,
}

/// A place the keyboard can be in, in the order Tab goes through them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Name,
    Work,
    Layout,
    Role,
    Branch,
    Repository,
}

const ORDER: [Field; 6] = [
    Field::Name,
    Field::Work,
    Field::Layout,
    Field::Role,
    Field::Branch,
    Field::Repository,
];

/// What was written in a form that was closed.
#[derive(Clone, Debug)]
pub(crate) struct TaskDraft {
    /// What the form was opened for. Each issue has a draft of its own.
    issue: Option<(IssueOrigin, String)>,
    name: String,
    branch: String,
    work: String,
    repository: String,
    /// The repository the form chose before the user wrote another.
    own_repository: String,
    role: DraftRole,
    /// The name of the layout that was chosen.
    layout: Option<String>,
    /// The field that had the keyboard.
    focused: Option<Field>,
}

/// What was chosen among the roles. The settings may have changed by the
/// time the form opens again, so a role is kept by its name.
#[derive(Clone, Debug)]
enum DraftRole {
    Shell,
    Role(String),
    Agent(Agent),
}

impl TaskDraft {
    /// Whether the task of `values` is the one this draft was for.
    fn is_of(&self, values: &TaskFormValues) -> bool {
        self.name.trim() == values.name
            && self.branch.trim() == values.branch
            && self.work.trim() == values.work
            && self.repository.trim() == values.repository
    }
}

/// The form as a view.
pub struct TaskForm {
    name: Entity<NameEditor>,
    branch: Entity<NameEditor>,
    work: Entity<NameEditor>,
    repository: Entity<NameEditor>,
    roles: Vec<Role>,
    default_agent: Option<TaskAgent>,
    /// The agents started without a role, after the roles.
    agents: Vec<TaskAgent>,
    /// What the form holds when nothing is written in it.
    defaults: TaskFormValues,
    /// The repository the form chose before the user wrote another: that
    /// of the defaults, or the one a draft was begun with.
    own_repository: String,
    /// The form holds a draft, which can be cleared.
    from_draft: bool,
    /// Where the keyboard goes when the form opens.
    first: Field,
    /// Index of a role or the direct agent after the roles. None selects the shell.
    role: Option<usize>,
    /// The places kept chosen while another is chosen, in the order
    /// they were kept.
    kept: Vec<usize>,
    role_focus: FocusHandle,
    /// The layouts of the settings whose roles are there.
    layouts: Vec<Layout>,
    /// Index of the chosen layout; none opens one pane, as the role says.
    layout: Option<usize>,
    layout_focus: FocusHandle,
    /// The issue the form was opened for, with the repository it is of.
    issue: Option<(IssueOrigin, String)>,
    /// Why the task was not made.
    error: Option<String>,
    /// What is wrong with the name, said under the field it is of: the
    /// name, or the branch when one is written.
    name_error: Option<(Field, String)>,
    /// git, to find whether the repository is one.
    git: Git,
    home: Option<PathBuf>,
    /// The repository as it was last looked at, and what is wrong with it.
    repository_checked: Option<String>,
    repository_error: Option<String>,
    _repository_check: Option<gpui::Task<()>>,
    /// The form was sent with work for a shell, which takes none.
    work_for_shell: bool,
    /// A task is being made, and Enter makes no second one.
    busy: bool,
    theme: CommandPaletteTheme,
    /// The color of Antigravity's icon in the panes, which its choices
    /// are drawn with too.
    antigravity: benterm_core::Rgb,
    _subscriptions: Vec<Subscription>,
}

impl TaskForm {
    #[allow(clippy::too_many_arguments)]
    fn new(
        defaults: TaskFormValues,
        roles: Vec<Role>,
        layouts: Vec<Layout>,
        default_agent: Option<TaskAgent>,
        draft: Option<TaskDraft>,
        git: Git,
        theme: CommandPaletteTheme,
        antigravity: benterm_core::Rgb,
        cx: &mut Context<Self>,
    ) -> Self {
        // Each field is drawn in a box of its own. A draft is gone on
        // with, so typing does not take the place of its texts.
        let from_draft = draft.is_some();
        let drawn = |editor: NameEditor| {
            let editor = editor.without_underline();
            if from_draft {
                editor.with_caret_at_end()
            } else {
                editor
            }
        };
        let written = draft.as_ref();
        let text =
            |of: fn(&TaskDraft) -> &String, default: &String| written.map_or(default, of).clone();
        let name = text(|draft| &draft.name, &defaults.name);
        let name = cx.new(|cx| drawn(NameEditor::new(&name, theme.clone(), cx)));
        let branch = text(|draft| &draft.branch, &defaults.branch);
        let branch = cx.new(|cx| {
            drawn(NameEditor::new(&branch, theme.clone(), cx)).with_placeholder("named as the task")
        });
        // What the agent is to do may take several lines.
        let work = text(|draft| &draft.work, &defaults.work);
        let work = cx.new(|cx| drawn(NameEditor::lines(&work, theme.clone(), cx)));
        let repository = text(|draft| &draft.repository, &defaults.repository);
        let repository = cx.new(|cx| drawn(NameEditor::new(&repository, theme.clone(), cx)));
        let own_repository = text(|draft| &draft.own_repository, &defaults.repository);
        let agents = direct_agents(&roles, default_agent.as_ref());
        let default_role = default_role(&defaults, &roles, &agents, default_agent.as_ref());
        let role = match written.map(|draft| &draft.role) {
            None => default_role,
            Some(DraftRole::Shell) => None,
            Some(DraftRole::Role(name)) => {
                let named = roles.iter().position(|role| &role.name == name);
                named.or(default_role)
            }
            Some(DraftRole::Agent(agent)) => {
                place_of_agent(&roles, &agents, *agent).or(default_role)
            }
        };
        let layout_name = match written {
            Some(draft) => draft.layout.as_ref(),
            None => defaults.layout.as_ref(),
        };
        let layout = layout_name.and_then(|name| layouts.iter().position(|l| &l.name == name));
        let first = written
            .and_then(|draft| draft.focused)
            .unwrap_or(Field::Name);
        let mut subscriptions = Vec::new();
        for editor in [&name, &branch, &work, &repository] {
            subscriptions.push(cx.subscribe(editor, |this, _, event, cx| match event {
                NameEditorEvent::Confirmed(_) => this.submit(cx),
                NameEditorEvent::Cancelled => cx.emit(TaskFormEvent::Cancelled),
            }));
            subscriptions.push(cx.observe(editor, |_, _, cx| cx.notify()));
        }
        subscriptions.push(cx.observe(&repository, |this, _, cx| this.check_repository(cx)));
        let mut form = Self {
            name,
            branch,
            work,
            repository,
            roles,
            default_agent,
            agents,
            role,
            kept: Vec::new(),
            role_focus: cx.focus_handle(),
            layouts,
            layout,
            layout_focus: cx.focus_handle(),
            issue: defaults.opened_for(),
            defaults,
            own_repository,
            from_draft,
            first,
            error: None,
            name_error: None,
            git,
            home: std::env::var_os("HOME").map(PathBuf::from),
            repository_checked: None,
            repository_error: None,
            _repository_check: None,
            work_for_shell: false,
            busy: false,
            theme,
            antigravity,
            _subscriptions: subscriptions,
        };
        form.check_repository(cx);
        form
    }

    /// Looks, away from the window, whether the repository as written is
    /// in a git repository, once for each text written.
    fn check_repository(&mut self, cx: &mut Context<Self>) {
        let text = self.repository(cx).trim().to_owned();
        if self.repository_checked.as_deref() == Some(text.as_str()) {
            return;
        }
        self.repository_checked = Some(text.clone());
        self.repository_error = None;
        self._repository_check = None;
        let directory = typed_directory(&text, self.home.as_deref());
        if text.is_empty() || !directory.is_absolute() {
            return;
        }
        let git = self.git.clone();
        let found = cx.background_spawn(async move { git.source(&directory) });
        self._repository_check = Some(cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                if this.repository_checked.as_deref() == Some(text.as_str()) {
                    this.repository_error = found
                        .err()
                        .filter(|error| error.kind() == TaskErrorKind::NotARepository)
                        .map(|_| NOT_A_REPOSITORY.to_owned());
                    cx.notify();
                }
            });
        }));
    }

    /// What is wrong with the repository as written, while the form says
    /// so.
    pub fn repository_error(&self) -> Option<String> {
        self.repository_error.clone()
    }

    /// The repository as typed.
    pub fn repository(&self, cx: &App) -> String {
        self.repository.read(cx).text().to_owned()
    }

    /// The task's name as typed.
    pub fn name(&self, cx: &App) -> String {
        self.name.read(cx).text().to_owned()
    }

    /// The name of the branch as typed.
    pub fn branch(&self, cx: &App) -> String {
        self.branch.read(cx).text().to_owned()
    }

    /// What the agent is to do, as typed.
    pub fn work(&self, cx: &App) -> String {
        self.work.read(cx).text().to_owned()
    }

    /// The name of the chosen role, or none for a shell.
    pub fn role(&self) -> Option<String> {
        self.role
            .and_then(|index| self.roles.get(index))
            .map(|role| role.name.clone())
    }

    /// The name of the chosen layout, if one is.
    pub fn layout(&self) -> Option<String> {
        self.chosen_layout().map(|layout| layout.name.clone())
    }

    /// The names of the layouts the form offers.
    pub fn layouts(&self) -> Vec<String> {
        self.layouts
            .iter()
            .map(|layout| layout.name.clone())
            .collect()
    }

    fn chosen_layout(&self) -> Option<&Layout> {
        self.layout.and_then(|index| self.layouts.get(index))
    }

    /// Whether the keyboard goes to `field`: the layouts are there only
    /// when the settings have one, and the roles only without a layout.
    fn has_field(&self, field: Field) -> bool {
        match field {
            Field::Layout => !self.layouts.is_empty(),
            Field::Role => self.layout.is_none(),
            _ => true,
        }
    }

    /// The fields Tab goes through, in order.
    fn order(&self) -> Vec<Field> {
        ORDER
            .into_iter()
            .filter(|field| self.has_field(*field))
            .collect()
    }

    /// Chooses the layout `by` places on, with none between the last and
    /// the first.
    fn turn_layout(&mut self, by: usize, cx: &mut Context<Self>) {
        let places = self.layouts.len() + 1;
        let at = self.layout.map_or(0, |layout| layout + 1);
        self.layout = ((at + by) % places).checked_sub(1);
        cx.notify();
    }

    /// The agent started without a role, when one is chosen.
    pub fn agent(&self) -> Option<Agent> {
        self.chosen_agent().map(|agent| agent.agent)
    }

    fn chosen_agent(&self) -> Option<&TaskAgent> {
        let at = self.role?.checked_sub(self.roles.len())?;
        self.agents.get(at)
    }

    /// How many things can be chosen among the roles, the shell with them.
    fn places(&self) -> usize {
        self.roles.len() + self.agents.len() + 1
    }

    /// The places a task is made for, in the order of the roles: the
    /// ones kept and the one chosen now, while that is within the limit.
    fn choices(&self) -> Vec<usize> {
        let mut places = self.kept.clone();
        if let Some(role) = self.role
            && !places.contains(&role)
            && places.len() < MAX_TASKS_AT_ONCE
        {
            places.push(role);
        }
        places.sort_unstable();
        places
    }

    /// The role and the agent of the place `at`, and its name.
    fn choice_at(&self, at: usize) -> Option<TaskChoice> {
        if let Some(role) = self.roles.get(at) {
            return Some(TaskChoice {
                role: Some(role.name.clone()),
                agent: None,
                name: role.name.clone(),
            });
        }
        let agent = self.agents.get(at.checked_sub(self.roles.len())?)?;
        Some(TaskChoice {
            role: None,
            agent: Some(agent.clone()),
            name: agent.agent.name().to_owned(),
        })
    }

    /// The names of the roles and the agents a task is made for.
    pub fn chosen(&self) -> Vec<String> {
        let choices = self.choices().into_iter();
        choices
            .filter_map(|at| self.choice_at(at))
            .map(|choice| choice.name)
            .collect()
    }

    /// Keeps the role chosen now while another is chosen, or keeps it no
    /// more.
    fn add_role(&mut self, cx: &mut Context<Self>) {
        let Some(role) = self.role else {
            return;
        };
        match self.kept.iter().position(|kept| *kept == role) {
            Some(at) => {
                self.kept.remove(at);
            }
            None if self.kept.len() < MAX_TASKS_AT_ONCE => self.kept.push(role),
            None => {}
        }
        cx.notify();
    }

    /// Whether the role chosen now would be one more than the limit.
    fn over_limit(&self) -> bool {
        self.role
            .is_some_and(|role| !self.kept.contains(&role) && self.kept.len() >= MAX_TASKS_AT_ONCE)
    }

    /// Why the task was not made, while the form says so.
    pub fn error(&self) -> Option<String> {
        self.error.clone()
    }

    /// What is wrong with the name or the written branch, while the form
    /// says so.
    pub fn name_error(&self) -> Option<String> {
        self.name_error.as_ref().map(|(_, error)| error.clone())
    }

    /// Why the work cannot go to what is chosen among the roles. It is
    /// said once the form was sent, until a role is chosen or the work is
    /// empty.
    pub fn role_error(&self, cx: &App) -> Option<String> {
        if self.over_limit() {
            return Some(format!(
                "一度に作れるタスクは{MAX_TASKS_AT_ONCE}つまでです。✓ の付いた{MAX_TASKS_AT_ONCE}つを作ります。"
            ));
        }
        (self.work_for_shell && self.has_work_for_shell(cx)).then(|| {
            if self.layout.is_some() {
                "この配置にはロールのペインがないので、Work の文を渡せません。ロールのある配置を選ぶか、Work を空にしてください。"
            } else if self.roles.is_empty() {
                "シェルには Work の文を渡せません。Role で Claude Code、Codex、Antigravity のどれかを選ぶか、Work を空にしてください。"
            } else {
                "シェルには Work の文を渡せません。Role を選ぶか、Work を空にしてください。"
            }
            .to_owned()
        })
    }

    /// Whether there is work and a shell is chosen, or a layout without
    /// a role, which would drop it.
    fn has_work_for_shell(&self, cx: &App) -> bool {
        let no_agent = match self.chosen_layout() {
            Some(layout) => layout.first_role().is_none(),
            None => self.choices().is_empty(),
        };
        no_agent && !self.work.read(cx).text().trim().is_empty()
    }

    pub(crate) fn failed(&mut self, error: TaskError, cx: &mut Context<Self>) {
        let name = self.name(cx).trim().to_owned();
        let written = self.branch(cx).trim().to_owned();
        let field = if written.is_empty() {
            Field::Name
        } else {
            Field::Branch
        };
        let branch = if written.is_empty() {
            branch_of_name(&name)
        } else {
            written
        };
        let said = match error.kind() {
            TaskErrorKind::NoName => Some(NO_NAME.to_owned()),
            TaskErrorKind::BadBranchName => Some(format!(
                "{branch} はブランチの名前に使えません。別の名前にしてください。"
            )),
            TaskErrorKind::BranchExists => Some(format!(
                "ブランチ {branch} はもうあります。別の名前にしてください。"
            )),
            TaskErrorKind::WorktreeExists => Some(format!(
                "{branch} の worktree のフォルダがもうあります。別の名前にしてください。"
            )),
            TaskErrorKind::NotARepository => {
                self.repository_checked = Some(self.repository(cx).trim().to_owned());
                self.repository_error = Some(NOT_A_REPOSITORY.to_owned());
                self.busy = false;
                cx.notify();
                return;
            }
            _ => None,
        };
        match said {
            Some(said) => self.name_error = Some((field, said)),
            None => self.error = Some(error.to_string()),
        }
        self.busy = false;
        cx.notify();
    }

    fn focus_of(&self, field: Field, cx: &App) -> FocusHandle {
        let editor = match field {
            Field::Name => &self.name,
            Field::Branch => &self.branch,
            Field::Work => &self.work,
            Field::Repository => &self.repository,
            Field::Role => return self.role_focus.clone(),
            Field::Layout => return self.layout_focus.clone(),
        };
        editor.read(cx).focus_handle().clone()
    }

    /// The field that has the keyboard.
    fn focused(&self, window: &Window, cx: &App) -> Option<Field> {
        self.order()
            .into_iter()
            .find(|field| self.focus_of(*field, cx).is_focused(window))
    }

    /// Where the keyboard goes when the form opens.
    pub(crate) fn first_focus(&self, cx: &App) -> FocusHandle {
        self.focus_of(self.first, cx)
    }

    /// What is written in the form, when it is more than the form wrote
    /// itself.
    fn draft(&self, window: &Window, cx: &App) -> Option<TaskDraft> {
        let defaults = &self.defaults;
        let written = self.name(cx) != defaults.name
            || self.branch(cx) != defaults.branch
            || self.work(cx) != defaults.work
            || self.repository(cx) != self.own_repository;
        written.then(|| TaskDraft {
            issue: self.issue.clone(),
            name: self.name(cx),
            branch: self.branch(cx),
            work: self.work(cx),
            repository: self.repository(cx),
            own_repository: self.own_repository.clone(),
            role: match (self.role(), self.agent()) {
                (Some(name), _) => DraftRole::Role(name),
                (None, Some(agent)) => DraftRole::Agent(agent),
                (None, None) => DraftRole::Shell,
            },
            layout: self.layout(),
            focused: self.focused(window, cx),
        })
    }

    /// Puts the form back to what it holds when nothing is written in it.
    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (editor, text) in [
            (&self.name, &self.defaults.name),
            (&self.branch, &self.defaults.branch),
            (&self.work, &self.defaults.work),
            (&self.repository, &self.defaults.repository),
        ] {
            editor.update(cx, |editor, cx| editor.replace_all(text, cx));
        }
        self.role = default_role(
            &self.defaults,
            &self.roles,
            &self.agents,
            self.default_agent.as_ref(),
        );
        self.kept.clear();
        self.layout = self
            .defaults
            .layout
            .as_ref()
            .and_then(|name| self.layouts.iter().position(|layout| &layout.name == name));
        self.own_repository = self.defaults.repository.clone();
        self.from_draft = false;
        self.error = None;
        self.name_error = None;
        window.focus(&self.focus_of(Field::Name, cx), cx);
        cx.notify();
    }

    fn step(&mut self, by: usize, window: &mut Window, cx: &mut Context<Self>) {
        let order = self.order();
        let at = self
            .focused(window, cx)
            .and_then(|field| order.iter().position(|other| *other == field));
        let next = at.map_or(0, |at| (at + by) % order.len());
        window.focus(&self.focus_of(order[next], cx), cx);
        cx.notify();
    }

    /// Chooses the role `by` places on, with no role between the last
    /// and the first.
    fn turn_role(&mut self, by: usize, cx: &mut Context<Self>) {
        let places = self.places();
        let at = self.role.map_or(0, |role| role + 1);
        self.role = ((at + by) % places).checked_sub(1);
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.error = None;
        self.name_error = self
            .name(cx)
            .trim()
            .is_empty()
            .then(|| (Field::Name, NO_NAME.to_owned()));
        self.work_for_shell = self.has_work_for_shell(cx);
        if self.work_for_shell || self.name_error.is_some() {
            cx.notify();
            return;
        }
        self.busy = true;
        let text = |editor: &Entity<NameEditor>| editor.read(cx).text().trim().to_owned();
        let repository = text(&self.repository);
        // The number says nothing in another repository.
        let issue = self.issue.as_ref().filter(|(_, of)| *of == repository);
        let values = TaskFormValues {
            issue: issue.map(|(issue, _)| *issue),
            repository,
            name: text(&self.name),
            branch: text(&self.branch),
            // A layout starts the roles of its panes.
            role: self.role().filter(|_| self.layout.is_none()),
            layout: self.layout(),
            work: text(&self.work),
        };
        if self.layout.is_some() {
            cx.emit(TaskFormEvent::Submitted(values, None));
            cx.notify();
            return;
        }
        let mut choices: Vec<TaskChoice> = self
            .choices()
            .into_iter()
            .filter_map(|at| self.choice_at(at))
            .collect();
        if choices.len() > 1 {
            cx.emit(TaskFormEvent::SubmittedMany(values, choices));
        } else {
            // The one kept may be another than the one chosen now.
            let one = choices.pop();
            let (role, agent) = one.map_or((None, None), |one| (one.role, one.agent));
            cx.emit(TaskFormEvent::Submitted(
                TaskFormValues { role, ..values },
                agent,
            ));
        }
        cx.notify();
    }

    /// A field under its name: a box with an edge, the accent while the
    /// field has the keyboard. A press anywhere in it gives the field the
    /// keyboard.
    fn row<E: IntoElement>(
        &self,
        field: Field,
        label: &'static str,
        focused: Option<Field>,
        content: E,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = &self.theme;
        let has_keyboard = focused == Some(field);
        // The roles are chips, which have their own edges.
        let boxed = field != Field::Role && field != Field::Layout;
        div()
            .id(label)
            .debug_selector(move || format!("task-field-{label}"))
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
                    .when(boxed, |field| {
                        field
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
                    })
                    .child(content),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_of(field, cx), cx);
                    cx.notify();
                }),
            )
    }

    /// A button of the bar under the fields; the one that makes the task
    /// is filled with the accent.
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

    fn role_chips(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = &self.theme;
        let choices = self.choices();
        // With more than one, each that is chosen has a mark beside its
        // color.
        let many = choices.len() > 1;
        let chip =
            |index: Option<usize>, label: String, agent: Option<Agent>, cx: &mut Context<Self>| {
                let chosen = match index {
                    Some(index) => choices.contains(&index),
                    None => choices.is_empty(),
                };
                // Where Left and Right are, when that is not chosen.
                let at = many && !chosen && self.role == index;
                let label = if many && chosen {
                    format!("✓ {label}")
                } else {
                    label
                };
                // Antigravity has the icon and the color it has in the panes.
                let (tag, icon) = match agent {
                    None => (None, None),
                    Some(Agent::Claude) => (Some(("Claude", theme.accent)), None),
                    Some(Agent::Codex) => (Some(("Codex", theme.secondary_text)), None),
                    Some(Agent::Antigravity) => (
                        Some(("Antigravity", self.antigravity)),
                        Some(ProgramIcon::Antigravity),
                    ),
                    Some(Agent::OpenCode) => (Some(("OpenCode", theme.secondary_text)), None),
                    Some(Agent::Pi) => (Some(("Pi", theme.secondary_text)), None),
                };
                div()
                    .id(("task-role", index.map_or(0, |index| index + 1)))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(10.))
                    .py(px(3.))
                    .rounded(px(crate::theme::RADIUS_CONTROL))
                    .border_1()
                    .border_color(hsla(theme.input_border))
                    .cursor_pointer()
                    .when(chosen, |chip| {
                        chip.bg(crate::design::with_alpha(theme.accent, 0.14))
                            .border_color(hsla(theme.accent))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                    })
                    .when(!chosen, |chip| chip.text_color(hsla(theme.secondary_text)))
                    .when(at, |chip| chip.border_color(hsla(theme.text)))
                    .when_some(icon, |chip, icon| {
                        let square = self.antigravity;
                        chip.child(
                            div()
                                .debug_selector(move || {
                                    format!(
                                        "task-role-{}-icon-{}",
                                        index.map_or(0, |index| index + 1),
                                        icon.name()
                                    )
                                })
                                .flex_none()
                                .child(crate::icons::program(
                                    icon,
                                    hsla(square),
                                    hsla(ProgramColors::mark_on(square)),
                                    theme.font_size,
                                )),
                        )
                    })
                    .child(label)
                    .when_some(tag, |chip, (tag, color)| {
                        chip.child(crate::design::pill(tag, color, theme.font_size, false))
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            this.role = index;
                            if event.modifiers.shift {
                                this.add_role(cx);
                            }
                            cx.notify();
                        }),
                    )
            };
        let mut chips = vec![chip(None, "none (a shell)".to_owned(), None, cx)];
        for (index, role) in self.roles.iter().enumerate() {
            chips.push(chip(Some(index), role_label(role), Some(role.agent), cx));
        }
        for (at, agent) in self.agents.iter().enumerate() {
            let name = match agent.agent {
                Agent::Claude => "Claude Code",
                Agent::Codex => "Codex",
                Agent::Antigravity => "Antigravity",
                Agent::OpenCode => "OpenCode",
                Agent::Pi => "Pi",
            };
            let label = agent
                .model
                .as_ref()
                .map_or_else(|| name.to_owned(), |model| format!("{name} · {model}"));
            chips.push(chip(
                Some(self.roles.len() + at),
                label,
                Some(agent.agent),
                cx,
            ));
        }
        div()
            .id("task-roles")
            .track_focus(&self.role_focus)
            .key_context(ROLES_CONTEXT)
            .on_action(cx.listener(|this, _: &NextRole, _, cx| this.turn_role(1, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousRole, _, cx| this.turn_role(this.places() - 1, cx)),
            )
            .on_action(cx.listener(|this, _: &AddRole, _, cx| this.add_role(cx)))
            .on_action(cx.listener(|this, _: &SubmitTask, _, cx| this.submit(cx)))
            .on_action(cx.listener(|_, _: &CancelTask, _, cx| cx.emit(TaskFormEvent::Cancelled)))
            .flex()
            .flex_wrap()
            .flex_1()
            .min_w_0()
            .gap_1()
            .children(chips)
    }
}

impl TaskForm {
    /// The row of layouts, none first, and under it what the chosen one
    /// starts, so that it is seen before anything runs.
    fn layout_chips(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = &self.theme;
        let chip = |index: Option<usize>, label: String, cx: &mut Context<Self>| {
            let chosen = self.layout == index;
            div()
                .id(("task-layout", index.map_or(0, |index| index + 1)))
                .px(px(10.))
                .py(px(3.))
                .rounded(px(crate::theme::RADIUS_CONTROL))
                .border_1()
                .border_color(hsla(theme.input_border))
                .cursor_pointer()
                .when(chosen, |chip| {
                    chip.bg(crate::design::with_alpha(theme.accent, 0.14))
                        .border_color(hsla(theme.accent))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                })
                .when(!chosen, |chip| chip.text_color(hsla(theme.secondary_text)))
                .child(label)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.layout = index;
                        cx.notify();
                    }),
                )
        };
        let mut chips = vec![chip(None, "none".to_owned(), cx)];
        for (index, layout) in self.layouts.iter().enumerate() {
            chips.push(chip(Some(index), layout.name.clone(), cx));
        }
        let panes = self.chosen_layout().map(|layout| {
            let panes: Vec<String> = layout
                .panes()
                .into_iter()
                .map(|pane| crate::layouts::pane_label(pane, &self.roles))
                .collect();
            let work = match layout.first_role() {
                Some(role) => format!("Work は {role} のエージェントに渡します。"),
                None => String::new(),
            };
            div()
                .debug_selector(|| "task-layout-panes".into())
                .text_size(px(crate::theme::small_text(theme.font_size)))
                .text_color(hsla(theme.secondary_text))
                .child(format!(
                    "このタスクでは {} のペインを開きます。{work}",
                    panes.join("、")
                ))
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(4.))
            .child(
                div()
                    .id("task-layouts")
                    .track_focus(&self.layout_focus)
                    .key_context(LAYOUTS_CONTEXT)
                    .on_action(cx.listener(|this, _: &NextLayout, _, cx| this.turn_layout(1, cx)))
                    .on_action(cx.listener(|this, _: &PreviousLayout, _, cx| {
                        this.turn_layout(this.layouts.len(), cx)
                    }))
                    .on_action(cx.listener(|this, _: &SubmitTask, _, cx| this.submit(cx)))
                    .on_action(
                        cx.listener(|_, _: &CancelTask, _, cx| cx.emit(TaskFormEvent::Cancelled)),
                    )
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(chips),
            )
            .children(panes)
    }
}

impl EventEmitter<TaskFormEvent> for TaskForm {}

impl Render for TaskForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focused(window, cx);
        let name_error = |field: Field| {
            self.name_error
                .as_ref()
                .filter(|(of, _)| *of == field)
                .map(|(_, error)| {
                    div()
                        .debug_selector(|| "task-name-error".into())
                        .text_color(hsla(self.theme.error))
                        .child(error.clone())
                })
        };
        let under_name = name_error(Field::Name);
        let under_branch = name_error(Field::Branch);
        let name = self
            .row(Field::Name, "Task", focused, self.name.clone(), cx)
            .children(under_name);
        // Room for three lines, and more as they are typed.
        let work = self
            .row(Field::Work, "Work", focused, self.work.clone(), cx)
            .min_h(px(WORK_MIN_HEIGHT));
        let chips = self.role_chips(cx);
        let role_error = self.role_error(cx).map(|error| {
            div()
                .debug_selector(|| "task-role-error".into())
                .text_color(hsla(self.theme.error))
                .child(error)
        });
        // What is made when more than one is chosen.
        let chosen = self.choices().len();
        let role_note = (chosen > 1 && role_error.is_none()).then(|| {
            div()
                .debug_selector(|| "task-role-note".into())
                .text_size(px(crate::theme::small_text(self.theme.font_size)))
                .text_color(hsla(self.theme.secondary_text))
                .child(format!(
                    "タスクを{chosen}つ作ります。どれにも同じ Work を渡し、ブランチの名前の後ろに Role の名前を付けます。"
                ))
        });
        let role = self.has_field(Field::Role).then(|| {
            self.row(Field::Role, "Role", focused, chips, cx)
                .children(role_note)
        });
        let layout = self.has_field(Field::Layout).then(|| {
            let layouts = self.layout_chips(cx);
            self.row(Field::Layout, "Layout", focused, layouts, cx)
        });
        // What is seldom changed, side by side under the rest.
        let branch = self
            .row(Field::Branch, "Branch", focused, self.branch.clone(), cx)
            .children(under_branch)
            .flex_1()
            .min_w_0();
        let repository = self
            .row(
                Field::Repository,
                "Repository",
                focused,
                self.repository.clone(),
                cx,
            )
            .children(self.repository_error.clone().map(|error| {
                div()
                    .debug_selector(|| "task-repository-error".into())
                    .text_color(hsla(self.theme.error))
                    .child(error)
            }))
            .flex_1()
            .min_w_0();
        let theme = &self.theme;
        let hint_bar = if self.busy {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(crate::theme::small_text(theme.font_size)))
                .text_color(hsla(theme.secondary_text))
                .child("Making the worktree…")
        } else {
            let hint_item = |key: &str, label: &'static str| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .children(crate::design::kbd_group(
                        key,
                        theme.background,
                        theme.border,
                        theme.secondary_text,
                        theme.font_size,
                    ))
                    .child(label)
            };
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(10.))
                .text_size(px(crate::theme::small_text(theme.font_size)))
                .text_color(hsla(theme.secondary_text))
                .child(hint_item("Tab", "Next"))
                .child(hint_item("← →", "Role"))
                .child(hint_item("Space", "Add"))
                .child(hint_item("Esc", "Close"))
        };
        let error = self.error.clone().map(|error| {
            div()
                .debug_selector(|| "task-error".into())
                .text_color(hsla(theme.error))
                .child(error)
        });
        let create = self
            .button("task-create", "Create Task  ⌘↵", true)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.submit(cx);
                }),
            );
        let cancel = self.button("task-cancel", "Cancel", false).on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(TaskFormEvent::Cancelled);
            }),
        );
        // A form being made into a task is not cleared under it.
        let clear = (self.from_draft && !self.busy).then(|| {
            self.button("task-clear", "Clear", false).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.clear(window, cx);
                }),
            )
        });
        let draft = self
            .from_draft
            .then(|| crate::design::draft_note("task-draft", theme));
        div()
            .id("task-form")
            .debug_selector(|| "task-form".into())
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &NextField, window, cx| this.step(1, window, cx)))
            .on_action(cx.listener(|this, _: &PreviousField, window, cx| {
                this.step(this.order().len() - 1, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SubmitTask, _, cx| this.submit(cx)))
            .occlude()
            .relative()
            .overflow_hidden()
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
            .child(crate::design::top_highlight_bar(theme.background))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .px(px(16.))
                    .pt(px(12.))
                    .pb(px(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("New Task"),
                            )
                            .children(draft),
                    )
                    .child(name)
                    .child(work)
                    .children(layout)
                    .children(role)
                    .children(role_error)
                    .child(div().flex().gap(px(10.)).child(branch).child(repository))
                    .children(error),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(16.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(crate::design::subtle_border(theme.border, theme.background))
                    .child(hint_bar)
                    .children(clear)
                    .child(cancel)
                    .child(create),
            )
    }
}

/// The form while it is open in a window.
pub(crate) struct OpenTaskForm {
    view: Entity<TaskForm>,
    _subscription: Subscription,
}

impl BentermWindow {
    /// The form for a new task, while it is open.
    pub fn task_form(&self) -> Option<Entity<TaskForm>> {
        self.tasks.form.as_ref().map(|form| form.view.clone())
    }

    /// Opens the form for a new task and gives it the keyboard. The
    /// repository is the one a new tab would start in.
    pub fn open_task_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let directory = self.grid(cx).read(cx).directory_for_new_terminal(cx);
        self.open_task_form_with(
            TaskFormValues {
                repository: directory
                    .as_deref()
                    .and_then(|directory| directory.to_str())
                    .unwrap_or_default()
                    .to_owned(),
                name: String::new(),
                branch: String::new(),
                role: None,
                layout: None,
                issue: None,
                work: String::new(),
            },
            window,
            cx,
        );
    }

    pub(crate) fn open_issue_task_form(
        &mut self,
        mut values: TaskFormValues,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if values.role.is_none() && self.settings.default_task_agent().is_none() {
            values.role = self.settings.roles().first().map(|role| role.name.clone());
        }
        self.open_task_form_with(values, window, cx);
    }

    fn open_task_form_with(
        &mut self,
        mut defaults: TaskFormValues,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(form) = &self.tasks.form {
            let focus = form.view.read(cx).first_focus(cx);
            window.focus(&focus, cx);
            return;
        }
        let roles = self.settings.roles().to_vec();
        let layouts = self.settings.layouts();
        if defaults.layout.is_none() {
            defaults.layout = self.settings.default_task_layout().map(str::to_owned);
        }
        let theme = self.settings.theme().command_palette.clone();
        let antigravity = self.settings.theme().panes.program_colors.antigravity;
        let agent = self.settings.default_task_agent().cloned();
        let opened_for = defaults.opened_for();
        let drafts = &mut self.tasks.drafts;
        let draft = drafts
            .iter()
            .position(|draft| draft.issue == opened_for)
            .map(|at| drafts.remove(at));
        let git = self.git(self.shells.as_ref());
        let view = cx.new(|cx| {
            TaskForm::new(
                defaults,
                roles,
                layouts,
                agent,
                draft,
                git,
                theme,
                antigravity,
                cx,
            )
        });
        let events = cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
            TaskFormEvent::Submitted(values, agent) => {
                this.submit_task_form(values.clone(), agent.clone(), window, cx)
            }
            TaskFormEvent::SubmittedMany(values, choices) => {
                this.submit_task_form_for_each(values.clone(), choices.clone(), window, cx)
            }
            TaskFormEvent::Cancelled => this.close_task_form(window, cx),
        });
        let focus = view.read(cx).first_focus(cx);
        window.focus(&focus, cx);
        self.tasks.form = Some(OpenTaskForm {
            view,
            _subscription: events,
        });
        cx.notify();
    }

    /// Closes the form and keeps what was written in it.
    fn close_task_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(form) = self.tasks.form.take() {
            let draft = form.view.read(cx).draft(window, cx);
            self.tasks.drafts.extend(draft);
            if let Some(issues) = self.issue_graph_view() {
                let focus = issues.read(cx).focus_handle().clone();
                window.focus(&focus, cx);
                cx.notify();
            } else {
                self.focus_selected(window, cx);
            }
        }
    }

    fn submit_task_form(
        &mut self,
        values: TaskFormValues,
        agent: Option<TaskAgent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shells) = self.shells.clone() else {
            return self.task_form_failed(TaskError::new("this window cannot start tasks"), cx);
        };
        // git and the agent are looked up as the user's shell finds
        // them, so the task waits for the shell's environment.
        if shells.login_env.is_pending() {
            let taken = shells.login_env.taken();
            cx.spawn_in(window, async move |this, cx| {
                taken.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.submit_task_form(values, agent, window, cx)
                });
            })
            .detach();
            return;
        }
        let layout = match &values.layout {
            Some(name) => match self
                .settings
                .layouts()
                .into_iter()
                .find(|layout| &layout.name == name)
            {
                Some(layout) => Some(layout),
                None => {
                    let error = format!("there is no layout {name:?}");
                    return self.task_form_failed(TaskError::new(error), cx);
                }
            },
            None => None,
        };
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let sent = values.clone();
        let request = TaskRequest {
            directory: typed_directory(&values.repository, home.as_deref()),
            name: values.name,
            branch: Some(values.branch).filter(|branch| !branch.is_empty()),
            role: values.role,
            issue: values.issue,
            agent,
            work: values.work,
            layout,
            select: true,
            worker: None,
            numbered: false,
            batch: None,
        };
        // The form may be closed, and another opened, before the task
        // is made: only the form that asked is told.
        let asked = self.task_form().map(|form| form.entity_id());
        let done = Box::new(
            move |this: &mut Self,
                  started: Result<TaskStarted, TaskError>,
                  window: &mut Window,
                  cx: &mut Context<Self>| {
                let same = asked.is_some() && this.task_form().map(|f| f.entity_id()) == asked;
                if started.is_ok() {
                    // The form may have been closed while the task was
                    // being made.
                    this.tasks.drafts.retain(|draft| !draft.is_of(&sent));
                }
                match started {
                    // The task's workspace has the keyboard already.
                    Ok(_) if same => {
                        this.tasks.form = None;
                        this.focus_selected(window, cx);
                    }
                    Ok(_) => {}
                    Err(error) if same => this.task_form_failed(error, cx),
                    Err(error) => this.task_failed(format!("The task was not made: {error}."), cx),
                }
            },
        );
        self.create_task(request, &shells, window, cx, done);
    }

    /// Makes a task for each of `choices`, one after another, all with the
    /// same work. A task that cannot be made leaves the others as they
    /// are made, and the window says why it was not.
    fn submit_task_form_for_each(
        &mut self,
        values: TaskFormValues,
        choices: Vec<TaskChoice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shells) = self.shells.clone() else {
            return self.task_form_failed(TaskError::new("this window cannot start tasks"), cx);
        };
        if shells.login_env.is_pending() {
            let taken = shells.login_env.taken();
            cx.spawn_in(window, async move |this, cx| {
                taken.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.submit_task_form_for_each(values, choices, window, cx)
                });
            })
            .detach();
            return;
        }
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let directory = typed_directory(&values.repository, home.as_deref());
        // Milliseconds are enough to tell the requests of one user apart.
        let batch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64);
        let requests = choices
            .into_iter()
            .take(MAX_TASKS_AT_ONCE)
            .enumerate()
            .map(|(at, choice)| {
                let branch = branch_for_each(&values.name, Some(&values.branch), &choice.name);
                let request = TaskRequest {
                    directory: directory.clone(),
                    name: values.name.clone(),
                    branch: Some(branch),
                    role: choice.role,
                    issue: values.issue,
                    agent: choice.agent,
                    work: values.work.clone(),
                    layout: None,
                    // The first is on view, as a task made alone is.
                    select: at == 0,
                    worker: None,
                    numbered: true,
                    batch: Some(batch),
                };
                (choice.name, request)
            })
            .collect();
        let asked = self.task_form().map(|form| form.entity_id());
        let sent = values;
        let done = Box::new(
            move |this: &mut Self,
                  results: Vec<(String, Result<TaskStarted, TaskError>)>,
                  window: &mut Window,
                  cx: &mut Context<Self>| {
                let same = asked.is_some() && this.task_form().map(|f| f.entity_id()) == asked;
                let made = results
                    .iter()
                    .filter(|(_, started)| started.is_ok())
                    .count();
                let total = results.len();
                let mut failed = results
                    .into_iter()
                    .filter_map(|(name, started)| Some((name, started.err()?)))
                    .peekable();
                if made == 0 {
                    // Nothing was made: the form stays, as for one task.
                    let Some((_, error)) = failed.next() else {
                        return;
                    };
                    return if same {
                        this.task_form_failed(error, cx)
                    } else {
                        this.task_failed(format!("The task was not made: {error}."), cx)
                    };
                }
                this.tasks.drafts.retain(|draft| !draft.is_of(&sent));
                if same {
                    this.tasks.form = None;
                    this.focus_selected(window, cx);
                }
                if failed.peek().is_some() {
                    let why: Vec<String> = failed
                        .map(|(name, error)| {
                            format!("{name} のタスクは作れませんでした（{error}）。")
                        })
                        .collect();
                    let said = format!(
                        "タスクを{total}つのうち{made}つ作りました。{}",
                        why.concat()
                    );
                    this.task_failed(said, cx);
                }
            },
        );
        self.create_tasks(requests, Vec::new(), &shells, window, cx, done);
    }

    fn task_form_failed(&mut self, error: TaskError, cx: &mut Context<Self>) {
        if let Some(form) = &self.tasks.form {
            form.view.update(cx, |form, cx| form.failed(error, cx));
        }
    }

    /// The form floating over the top of the window, while it is open.
    pub(crate) fn task_form_overlay(&self) -> Option<impl IntoElement> {
        let terminal_bg = self.settings.theme().terminal.background;
        self.tasks.form.as_ref().map(|form| {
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
                        .child(form.view.clone()),
                )
        })
    }
}
