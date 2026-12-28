//! Layouts in the window: the panes of a layout of the config file, with
//! the agent of each role, a shell or a browser in each, opened as a new
//! workspace by New Task or New Workspace with Layout.
//!
//! A layout is opened only from the window: the socket API has no method
//! for it, so an agent cannot choose what the next workspace runs. New
//! Workspace with Layout asks first, with what each pane will run.

use std::io;
use std::path::Path;
use std::rc::Rc;

use benterm_config::{Agent, Layout, LayoutPane, LayoutSplit, LayoutTree, Role};
use benterm_layout::{PaneId, SplitDirection, TreeShape};
use gpui::{Action, AppContext, Context, PromptButton, PromptLevel, Window};

use crate::BentermWindow;
use crate::WorkspaceTabs;
use crate::ipc::Shells;
use crate::pane_grid::{RestoredPanes, StartedPane, spawn_in};
use crate::tab_group::TabGroup;

/// Opens a new workspace with the panes of the layout with this name,
/// once the user says yes to what they run.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = layout, no_json)]
pub struct OpenLayout(pub String);

const OPEN: &str = "Open";
const CANCEL: &str = "Cancel";

/// How the form and the question name what a pane runs.
pub(crate) fn pane_label(pane: &LayoutPane, roles: &[Role]) -> String {
    match pane {
        LayoutPane::Role(name) => match roles.iter().find(|role| &role.name == name) {
            Some(role) => format!("{name} ({})", agent_label(role.agent)),
            None => name.clone(),
        },
        LayoutPane::Shell => "shell".to_owned(),
        LayoutPane::Browser(url) => format!("browser {url}"),
    }
}

fn agent_label(agent: Agent) -> &'static str {
    match agent {
        Agent::Claude => "Claude Code",
        Agent::Codex => "Codex",
        Agent::Antigravity => "Antigravity",
        Agent::OpenCode => "OpenCode",
        Agent::Pi => "Pi",
    }
}

fn shape_of(tree: &LayoutTree) -> TreeShape<LayoutPane> {
    match tree {
        LayoutTree::Pane(pane) => TreeShape::Pane(pane.clone()),
        LayoutTree::Split {
            split,
            ratio,
            first,
            second,
        } => TreeShape::Split {
            direction: match split {
                LayoutSplit::Right => SplitDirection::Right,
                LayoutSplit::Down => SplitDirection::Down,
            },
            ratio: *ratio,
            first: Box::new(shape_of(first)),
            second: Box::new(shape_of(second)),
        },
    }
}

/// An agent started in a pane of a layout, to be made one of the
/// window's agents once its workspace is there.
pub(crate) struct LayoutAgent {
    pub(crate) pane: PaneId,
    pub(crate) name: String,
    pub(crate) role: String,
}

/// The panes of a layout, started, before they are in a workspace.
pub(crate) struct StartedLayout {
    pub(crate) tabs: WorkspaceTabs,
    pub(crate) agents: Vec<LayoutAgent>,
    /// The pane that gets the keyboard: that of the first agent, or the
    /// first pane.
    pub(crate) focused: PaneId,
}

impl BentermWindow {
    /// Starts the panes of `layout` in `directory`. The agent of its first
    /// role is given `work` after the role's instructions; the others
    /// only their instructions. Agents get a credential for the whole API
    /// when `control` is set, as the agent of a task does, and only their
    /// pane's otherwise, as a role started from the window does. If a
    /// pane does not start, the ones started are dropped.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start_layout(
        &mut self,
        layout: &Layout,
        directory: &Path,
        work: &str,
        control: bool,
        shells: &Rc<Shells>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<StartedLayout, String> {
        let theme = self.settings.theme().clone();
        let size = crate::pane_area::terminal_size(window, &theme, cx).unwrap_or_default();
        let roles = self.settings.roles().to_vec();
        let mut taken: Vec<String> = self.agents(cx).into_iter().map(|row| row.name).collect();
        let shell = shells.spawn_in(Some(directory.to_owned()));
        let panes = layout.panes();
        let focused = panes
            .iter()
            .position(|pane| matches!(pane, LayoutPane::Role(_)))
            .unwrap_or(0);
        let mut agents = Vec::new();
        let mut work = Some(work);
        let started = RestoredPanes::start_with(shape_of(&layout.tree), focused, |id, pane| {
            match pane {
                LayoutPane::Role(name) => {
                    let role = roles
                        .iter()
                        .find(|role| role.name == name)
                        .ok_or_else(|| io::Error::other(format!("there is no role {name:?}")))?;
                    let agent = crate::roles::free_name(&role.name, &taken);
                    taken.push(agent.clone());
                    let command = role.command(work.take().unwrap_or_default());
                    let request =
                        crate::roles::request_with_env(shells, &role.env, agent.clone(), command);
                    let program =
                        crate::agents::program(&request, &shells.pty, shells.login_env.path())
                            .map_err(|error| io::Error::other(error.message))?;
                    let spawn = shells.spawn_program_with_permissions(
                        program,
                        Some(directory.to_owned()),
                        control,
                    );
                    let started = spawn_in(&spawn, id, &theme.terminal, None, size)?;
                    agents.push(LayoutAgent {
                        pane: id,
                        name: agent,
                        role: name,
                    });
                    Ok(StartedPane::Terminal(Box::new(started)))
                }
                LayoutPane::Shell => {
                    let started = spawn_in(&shell, id, &theme.terminal, None, size)?;
                    Ok(StartedPane::Terminal(Box::new(started)))
                }
                LayoutPane::Browser(url) => Ok(StartedPane::Browser(Some(url))),
            }
        })
        .map_err(|error| format!("the layout {:?} could not be opened: {error}", layout.name))?;
        let focused = started.id(focused).expect("the layout has the pane");
        let tabs = cx.new(|cx| TabGroup::restored(vec![started], 0, shell, theme, window, cx));
        Ok(StartedLayout {
            tabs: Self::workspace_tabs_of(tabs, window, cx),
            agents,
            focused,
        })
    }

    /// Makes the programs of `agents`, in a workspace now, the window's
    /// agents, which give way to a shell when they end.
    pub(crate) fn adopt_layout_agents(
        &mut self,
        agents: Vec<LayoutAgent>,
        shells: &Rc<Shells>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for agent in agents {
            let Some(view) = self.terminal_with_id(agent.pane, cx) else {
                continue;
            };
            let shell = crate::roles::shell_argv(&shells.pty);
            view.update(cx, |view, _| {
                view.restricted = Some(benterm_session::RestrictedPane {
                    role: Some(agent.role),
                });
                view.give_way_to(shell);
            });
            self.adopt_agent(agent.name, agent.pane, &view, window, cx);
        }
    }

    /// Asks whether to open the layout named `name`, with what each of its
    /// panes runs, and opens it as a new workspace if the user says yes.
    /// Why it could not be opened is said in the bar.
    pub fn ask_to_open_layout(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(layout) = self
            .settings
            .layouts()
            .into_iter()
            .find(|layout| layout.name == name)
        else {
            return;
        };
        let roles = self.settings.roles();
        let lines: Vec<String> = layout
            .panes()
            .into_iter()
            .enumerate()
            .map(|(at, pane)| format!("{}. {}", at + 1, pane_label(pane, roles)))
            .collect();
        let question = format!("配置 {} でワークスペースを開きますか？", layout.name);
        let detail = format!(
            "次のペインを開きます。ロールのペインではそのエージェントが、shell のペインではシェルが、\
             いまのペインのフォルダで起動します。\n\n{}",
            lines.join("\n")
        );
        let buttons = [PromptButton::new(OPEN), PromptButton::cancel(CANCEL)];
        let answer = window.prompt(PromptLevel::Info, &question, Some(&detail), &buttons, cx);
        // The agents are looked up as the user's shell finds them, so
        // they wait for the shell's environment, as a role does.
        let login_env = self.shells.as_ref().map(|shells| shells.login_env.taken());
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            if let Some(taken) = login_env {
                taken.await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(message) = this.open_layout(&layout, window, cx) {
                    this.role_notice = Some(message);
                    this.dismissed = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Opens `layout` as a new workspace in the directory a new tab
    /// would start in, and selects it.
    fn open_layout(
        &mut self,
        layout: &Layout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let shells = self
            .shells
            .clone()
            .ok_or_else(|| "this window cannot open a layout".to_owned())?;
        let directory = self
            .grid(cx)
            .read(cx)
            .directory_for_new_terminal(cx)
            .or_else(|| std::env::var_os("HOME").map(Into::into))
            .ok_or_else(|| "there is no folder to open the layout in".to_owned())?;
        // The role's agent starts as one started from the window does.
        let started = self.start_layout(layout, &directory, "", false, &shells, window, cx)?;
        let workspace = self.workspaces.add(None, started.tabs);
        self.adopt_layout_agents(started.agents, &shells, window, cx);
        // The tree gives the keyboard to the pane of the first agent.
        self.select_workspace(workspace, window, cx);
        cx.notify();
        Ok(())
    }
}
