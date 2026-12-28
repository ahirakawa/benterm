//! The attention marks: a pane whose agent has finished or waits for the
//! user, or whose program asked for a notification, is marked until the
//! user looks at it, and a macOS notification is posted for it.
//!
//! The user looks at a pane when the window is active and the pane is
//! the focused one of the selected tab of the selected workspace.
//!
//! The `[attention.*]` sections of the config choose, for each state of
//! an agent, whether it marks, notifies, counts in the Dock badge and
//! plays a sound. `[attention.command]` chooses the same for a command of
//! a shell that ran long, and for which panes it is told.
//!
//! The notification of an agent that asks a permission says what it asks
//! for, when its hook told it, and has Allow and Deny, which answer as
//! those of the session list do. `[attention.permission]` turns them off.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use benterm_agent::{AgentState, Ask, WaitReason, builtin};
use benterm_config::{Alerts, AttentionState};
use benterm_layout::{PaneId, TabId, WorkspaceId};
use benterm_terminal::{FinishedCommand, Notification};
use futures::StreamExt;
use futures::channel::mpsc::unbounded;
use gpui::{App, Context, SystemNotification, SystemNotificationAction, Task, Window};
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_foundation::NSString;

use crate::session_rows::{SessionButton, session_rows};
use crate::{APP_NAME, AgentFeed, AgentNews, BentermWindow, MainView};

/// What happened in a pane that the user should see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttentionEvent {
    pub pane: PaneId,
    pub kind: AttentionKind,
    /// When the app learned of it.
    pub at: SystemTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttentionKind {
    /// The agent finished its turn. `agent` is the id of its definition,
    /// `claude` or `codex`.
    Done { agent: Option<&'static str> },
    /// The agent's turn stopped on an error.
    Failed { agent: Option<&'static str> },
    /// The agent waits for the user.
    Waiting {
        agent: Option<&'static str>,
        reason: WaitReason,
    },
    /// The program asked for a notification with OSC 9 or OSC 777.
    Osc { title: Option<String>, body: String },
    /// A command of the shell that was no agent's finished after it ran
    /// for `ran`. `line` is its first line, if the shell told it.
    Command {
        line: Option<String>,
        ran: Duration,
        exit_code: Option<i32>,
    },
}

/// A second event of a pane this soon after the one that was notified
/// marks the pane without a notification of its own. An agent that
/// reports the end of its turn by a hook and by OSC 9 is notified once.
pub const REPEAT_WINDOW: Duration = Duration::from_secs(3);

/// Which panes are marked, and which one the user looks at.
#[derive(Debug, Default)]
pub struct Attention {
    marked: HashSet<PaneId>,
    viewing: Option<PaneId>,
    /// When each pane was last notified.
    notified: HashMap<PaneId, SystemTime>,
}

/// What to do for an event besides its mark.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Fired {
    pub notification: bool,
    pub sound: bool,
}

impl Attention {
    /// Takes an event that marks and notifies. Returns whether to post a
    /// notification for it.
    pub fn take(&mut self, event: &AttentionEvent) -> bool {
        self.take_with(event, Alerts::default()).notification
    }

    /// Takes an event that does what `alerts` choose. Returns what to do
    /// for it besides the mark.
    ///
    /// The pane the user looks at is not marked, not notified and plays
    /// no sound. An event soon after an earlier one of its pane neither
    /// notifies nor plays a sound, also when the earlier one did neither.
    pub fn take_with(&mut self, event: &AttentionEvent, alerts: Alerts) -> Fired {
        if self.viewing == Some(event.pane) {
            return Fired::default();
        }
        if alerts.mark {
            self.marked.insert(event.pane);
        }
        self.notify(event, alerts)
    }

    /// Takes an event that the user is told of also while looking at its
    /// pane. Out of view it is taken as [`Self::take_with`] takes it; in
    /// view it notifies and plays its sound, but does not mark.
    pub fn take_also_in_view(&mut self, event: &AttentionEvent, alerts: Alerts) -> Fired {
        if self.viewing == Some(event.pane) {
            self.notify(event, alerts)
        } else {
            self.take_with(event, alerts)
        }
    }

    /// What to do for an event besides its mark: nothing soon after an
    /// earlier one of its pane.
    fn notify(&mut self, event: &AttentionEvent, alerts: Alerts) -> Fired {
        let repeated = self.notified.get(&event.pane).is_some_and(|last| {
            event
                .at
                .duration_since(*last)
                .is_ok_and(|since| since < REPEAT_WINDOW)
        });
        if repeated {
            return Fired::default();
        }
        self.notified.insert(event.pane, event.at);
        Fired {
            notification: alerts.notification,
            sound: alerts.sound,
        }
    }

    /// The user now looks at `pane`, or at none. Returns whether a mark
    /// went.
    pub fn set_viewing(&mut self, pane: Option<PaneId>) -> bool {
        self.viewing = pane;
        pane.is_some_and(|pane| self.marked.remove(&pane))
    }

    /// The pane the user looks at.
    pub fn viewing(&self) -> Option<PaneId> {
        self.viewing
    }

    pub fn is_marked(&self, pane: PaneId) -> bool {
        self.marked.contains(&pane)
    }

    pub fn marked(&self) -> &HashSet<PaneId> {
        &self.marked
    }

    /// Forgets a pane that closed. Returns whether it was marked.
    pub fn forget(&mut self, pane: PaneId) -> bool {
        self.notified.remove(&pane);
        if self.viewing == Some(pane) {
            self.viewing = None;
        }
        self.marked.remove(&pane)
    }
}

/// Posts the notifications of a window, shows its Dock badge and plays
/// its sounds. The app does so through macOS; a test puts in one that
/// keeps them.
pub trait Notifier {
    fn show(&self, notification: SystemNotification, cx: &mut App);

    /// Shows `count` on the Dock icon, or nothing for 0.
    fn set_badge(&self, _count: usize, _cx: &mut App) {}

    fn play_sound(&self, _cx: &mut App) {}
}

/// Posts with GPUI, which asks macOS for permission before the first one
/// and posts nothing outside an app bundle, such as under `cargo run`.
/// The badge and the sound are left out there too.
pub struct SystemNotifier;

/// The macOS sound the app plays, one of those in /System/Library/Sounds.
const SOUND: &str = "Glass";

impl Notifier for SystemNotifier {
    fn show(&self, notification: SystemNotification, cx: &mut App) {
        cx.show_system_notification(notification);
    }

    fn set_badge(&self, count: usize, _: &mut App) {
        if !in_app_bundle() {
            return;
        }
        let label = (count > 0).then(|| NSString::from_str(&count.to_string()));
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let tile: *mut AnyObject = msg_send![app, dockTile];
            let _: () = msg_send![tile, setBadgeLabel: label.as_deref()];
        }
    }

    fn play_sound(&self, _: &mut App) {
        if !in_app_bundle() {
            return;
        }
        let name = NSString::from_str(SOUND);
        unsafe {
            let sound: *mut AnyObject = msg_send![class!(NSSound), soundNamed: &*name];
            if !sound.is_null() {
                let _: Bool = msg_send![sound, play];
            }
        }
    }
}

/// Whether the app runs as an app bundle with an identifier, as GPUI
/// needs to post a notification.
fn in_app_bundle() -> bool {
    unsafe {
        let bundle: *mut AnyObject = msg_send![class!(NSBundle), mainBundle];
        if bundle.is_null() {
            return false;
        }
        let id: *mut AnyObject = msg_send![bundle, bundleIdentifier];
        !id.is_null()
    }
}

/// What a window keeps for the attention marks.
pub(crate) struct WindowAttention {
    rules: Attention,
    notifier: Rc<dyn Notifier>,
    /// The notifications in a corner of the window, shown whether or not
    /// macOS shows the ones `notifier` posts.
    pub(crate) toasts: crate::toast::WindowToasts,
    /// The state of each agent that waits, failed or finished, for the
    /// Dock badge.
    states: HashMap<PaneId, AttentionState>,
    /// The panes whose command finished and counts in the Dock badge
    /// until the user looks at the pane.
    commands: HashSet<PaneId>,
    /// The number the Dock badge shows, 0 for none.
    badge: usize,
    /// The panes whose last notification has Allow and Deny, each with
    /// the number of the permission it asks, which
    /// [`crate::TerminalView::permission_ask`] gives.
    asked: HashMap<PaneId, u64>,
    /// Hands the agent news to the window outside the update it came in.
    _agents: Option<Task<()>>,
}

impl Default for WindowAttention {
    fn default() -> Self {
        Self {
            rules: Attention::default(),
            notifier: Rc::new(SystemNotifier),
            toasts: Default::default(),
            states: HashMap::new(),
            commands: HashSet::new(),
            badge: 0,
            asked: HashMap::new(),
            _agents: None,
        }
    }
}

const TAG_PREFIX: &str = "benterm-pane-";

/// The ids of Allow and Deny on a notification. They are the same on
/// every one, so that macOS keeps one set of buttons for the app.
const ALLOW_ACTION: &str = "allow";
const DENY_ACTION: &str = "deny";

/// Who a notification a program asked for with OSC 9 or OSC 777 says it
/// is from. The program chooses the rest of the words and may choose
/// those of an agent's notification, so this always comes first.
pub(crate) const PROGRAM_SOURCE: &str = "Terminal program";

/// The tag of the notifications of `pane`. A pane is notified under one
/// tag, so a newer notification of it takes the place of the older one.
/// The tag names the process too: pane ids start again with each run,
/// and a notification left from an earlier run must not lead to the pane
/// that has its id now.
pub fn tag_of(pane: PaneId) -> String {
    format!("{TAG_PREFIX}{}-{}", std::process::id(), pane.get())
}

/// The number of the pane a notification of this run was posted for,
/// as [`PaneId::get`] gives it.
pub fn pane_of_tag(tag: &str) -> Option<u64> {
    let (process, pane) = tag.strip_prefix(TAG_PREFIX)?.split_once('-')?;
    if process.parse::<u32>().ok()? != std::process::id() {
        return None;
    }
    pane.parse().ok()
}

/// Has a click on a notification bring the window of its terminal to the
/// front with the terminal in view: in its pane, or in the peek for an
/// agent behind the window. Allow and Deny on it answer the agent as the
/// session list does, and leave the window where it is. Call once, at
/// the start of the app.
pub fn answer_notifications(cx: &mut App) {
    cx.on_system_notification_response(|response, cx| {
        let Some(number) = pane_of_tag(&response.tag) else {
            return;
        };
        if let Some(action) = &response.action_id {
            let button = match action.as_ref() {
                ALLOW_ACTION => SessionButton::Allow,
                DENY_ACTION => SessionButton::Deny,
                _ => return,
            };
            for window in cx.windows() {
                let Some(window) = window.downcast::<BentermWindow>() else {
                    continue;
                };
                let found = window.update(cx, |root, window, cx| {
                    root.answer_from_notification(number, button, window, cx)
                });
                if found.unwrap_or(false) {
                    return;
                }
            }
            return;
        }
        for window in cx.windows() {
            let Some(window) = window.downcast::<BentermWindow>() else {
                continue;
            };
            let shown = window.update(cx, |root, window, cx| {
                let Some(pane) = root.pane_numbered(number, cx) else {
                    return false;
                };
                // In front first, so that the terminal shown is looked
                // at and loses its mark.
                window.activate_window();
                root.open_notified(pane, window, cx)
            });
            if shown.unwrap_or(false) {
                cx.activate(true);
                return;
            }
        }
    });
}

impl BentermWindow {
    /// Posts this window's notifications with `notifier` from now on.
    pub fn set_notifier(&mut self, notifier: Rc<dyn Notifier>) {
        self.attention.notifier = notifier;
    }

    /// Whether a pane of the window is marked.
    pub fn needs_attention(&self, pane: PaneId) -> bool {
        self.attention.rules.is_marked(pane)
    }

    /// Whether a pane of a workspace is marked.
    pub fn workspace_needs_attention(&self, id: WorkspaceId, cx: &App) -> bool {
        self.workspaces
            .get(id)
            .is_some_and(|workspace| workspace.content().tabs.read(cx).needs_attention(cx))
    }

    /// Takes the agent news of the window's panes from `feed`.
    pub fn follow_agents(&mut self, feed: &AgentFeed, window: &mut Window, cx: &mut Context<Self>) {
        let (sender, mut news) = unbounded();
        feed.subscribe(Box::new(move |pane, news, at| {
            // The window may be in the middle of an update of its own.
            let _ = sender.unbounded_send((pane, news, at));
        }));
        self.attention._agents = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some((pane, news, at)) = news.next().await {
                let taken = this.update_in(cx, |this, window, cx| {
                    this.note_session_state(pane, news, at);
                    this.bot_memory_news(pane, news);
                    this.take_agent_news(pane, news, at, window, cx);
                    // After the marks, which the session list reads.
                    this.session_news(pane, window, cx);
                });
                if taken.is_err() {
                    break;
                }
            }
        }));
    }

    fn take_agent_news(
        &mut self,
        pane: PaneId,
        news: AgentNews,
        at: SystemTime,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let status = match news {
            AgentNews::Changed(status) => status,
            AgentNews::Closed => {
                self.forget_checked_report(pane, window, cx);
                if self.attention.rules.forget(pane) {
                    self.show_marks(cx);
                }
                self.attention.states.remove(&pane);
                self.attention.commands.remove(&pane);
                self.attention.asked.remove(&pane);
                self.show_badge(cx);
                return;
            }
        };
        // A program that is no agent and tells its state itself (OSC
        // 7501) is shown with it and asks for no attention: at rest it
        // has finished no turn.
        if status.agent.is_none() {
            self.attention.states.remove(&pane);
            self.show_badge(cx);
            return;
        }
        let (kind, state) = match status.state {
            AgentState::Done => (
                AttentionKind::Done {
                    agent: status.agent,
                },
                AttentionState::Done,
            ),
            // A turn that failed leaves the agent at its prompt and the
            // next step to the user, like one that went well.
            AgentState::Error => (
                AttentionKind::Failed {
                    agent: status.agent,
                },
                AttentionState::Error,
            ),
            AgentState::Waiting(reason) => (
                AttentionKind::Waiting {
                    agent: status.agent,
                    reason,
                },
                AttentionState::Waiting,
            ),
            AgentState::Working | AgentState::Unknown => {
                self.attention.states.remove(&pane);
                self.show_badge(cx);
                return;
            }
        };
        self.attention.states.insert(pane, state);
        self.show_badge(cx);
        let alerts = self.settings.attention().of(state);
        self.take_attention(AttentionEvent { pane, kind, at }, alerts, window, cx);
    }

    /// Shows on the Dock icon how many agents are in a state that counts
    /// in it, when the number changed.
    pub(crate) fn show_badge(&mut self, cx: &mut Context<Self>) {
        let states = self.attention.states.values().copied();
        let count = self.settings.attention().badge_count(states) + self.attention.commands.len();
        if count != self.attention.badge {
            self.attention.badge = count;
            let notifier = self.attention.notifier.clone();
            notifier.set_badge(count, cx);
        }
    }

    /// Takes a notification the program of a pane asked for.
    pub(crate) fn take_notification(
        &mut self,
        pane: PaneId,
        notification: Notification,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kind = AttentionKind::Osc {
            title: notification.title,
            body: notification.body,
        };
        let at = SystemTime::now();
        // A program's notification is no state of an agent: it always
        // marks and notifies.
        let alerts = Alerts::default();
        self.take_attention(AttentionEvent { pane, kind, at }, alerts, window, cx);
    }

    /// Takes a command of the shell of a pane that finished, which was no
    /// agent's. It is told as `[attention.command]` chooses: a command
    /// whose start the shell did not tell ran for a time not known, and
    /// is not told.
    pub(crate) fn take_command_end(
        &mut self,
        pane: PaneId,
        command: FinishedCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ran) = command.duration else {
            return;
        };
        // The focus may have moved since the window last looked.
        self.look(window, cx);
        let looked_at = self.attention.rules.viewing() == Some(pane);
        let settings = self.settings.attention().command;
        if !settings.fires(ran, looked_at) {
            return;
        }
        let kind = AttentionKind::Command {
            line: command.line,
            ran,
            exit_code: command.end.exit_code,
        };
        let event = AttentionEvent {
            pane,
            kind,
            at: SystemTime::now(),
        };
        if settings.alerts.dock_badge && !looked_at {
            self.attention.commands.insert(pane);
            self.show_badge(cx);
        }
        let fired = self
            .attention
            .rules
            .take_also_in_view(&event, settings.alerts);
        self.fire(&event, fired, cx);
    }

    fn take_attention(
        &mut self,
        event: AttentionEvent,
        alerts: Alerts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The focus may have moved since the window last looked.
        self.look(window, cx);
        let fired = self.attention.rules.take_with(&event, alerts);
        self.fire(&event, fired, cx);
    }

    /// Shows the marks after an event, and posts its notification and
    /// plays its sound if `fired` says so.
    fn fire(&mut self, event: &AttentionEvent, fired: Fired, cx: &mut Context<Self>) {
        self.show_marks(cx);
        let notifier = self.attention.notifier.clone();
        if fired.notification {
            self.show_toast(event, cx);
            let ask = self.notified_ask(event, cx);
            // What was cut off is not read, so a line that is not whole
            // is not allowed from here.
            let buttons = ask
                .as_ref()
                .filter(|(_, ask)| ask.whole && self.answers_from_notification(event, cx));
            match buttons {
                Some((number, _)) => self.attention.asked.insert(event.pane, *number),
                // A notification takes the place of the pane's last one.
                None => self.attention.asked.remove(&event.pane),
            };
            let shown = buttons.is_some();
            let ask = ask.map(|(_, ask)| ask.line);
            let notification = self.notification(event, ask.as_deref(), shown, cx);
            notifier.show(notification, cx);
        }
        if fired.sound {
            notifier.play_sound(cx);
        }
    }

    /// Finds the pane the user looks at now and takes its mark away.
    pub(crate) fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The peek hides every pane and shows its own terminal. Another
        // view in the pane area hides every pane too.
        let pane = self.peeked().or_else(|| {
            (self.main_view() == MainView::Terminals).then(|| self.grid(cx).read(cx).focused())
        });
        self.visit_focused_pane(cx);
        let viewing = pane.filter(|_| window.is_window_active());
        if self.attention.rules.set_viewing(viewing) {
            self.show_marks(cx);
        }
        if viewing.is_some_and(|pane| self.attention.commands.remove(&pane)) {
            self.show_badge(cx);
        }
    }

    /// The terminals that have the mark, in a pane or behind the window.
    pub(crate) fn marked_panes(&self) -> HashSet<PaneId> {
        let mut marked = self.attention.rules.marked().clone();
        // A pane that holds reports back until its draft is gone needs
        // the user too, also while the user looks at it.
        marked.extend(self.panes_holding_reports());
        marked
    }

    /// Hands the marks to the tabs and panes, which draw them. The
    /// session list reads them from [`Self::marked_panes`] when it is
    /// drawn.
    pub(crate) fn show_marks(&self, cx: &mut Context<Self>) {
        let marked = self.marked_panes();
        for workspace in self.workspaces.iter() {
            workspace
                .content()
                .tabs
                .update(cx, |tabs, cx| tabs.set_attention(&marked, cx));
        }
        cx.notify();
    }

    /// The terminal of the window whose [`PaneId::get`] is `number`, in a
    /// pane or behind the window.
    fn pane_numbered(&self, number: u64, cx: &App) -> Option<PaneId> {
        let id = benterm_ipc::PaneId::new(number);
        self.find_terminal(id, cx).ok().map(|(pane, _)| pane)
    }

    /// Shows the terminal a clicked notification is for: goes to its pane,
    /// or opens the peek of an agent behind the window, which has none.
    /// Returns whether the terminal is in this window.
    pub(crate) fn open_notified(
        &mut self,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.show_pane(pane, window, cx) || self.peek(pane, window, cx)
    }

    /// The workspace and the tab a pane is in.
    pub(crate) fn place_of(&self, pane: PaneId, cx: &App) -> Option<(WorkspaceId, TabId)> {
        self.workspaces.iter().find_map(|workspace| {
            let tabs = workspace.content().tabs.read(cx);
            tabs.tabs()
                .into_iter()
                .find(|tab| {
                    tabs.grid(*tab)
                        .is_some_and(|grid| grid.read(cx).terminal(pane).is_some())
                })
                .map(|tab| (workspace.id(), tab))
        })
    }

    /// What the permission of an event asks, with its number, for its
    /// notification: `None` for another event, for a permission whose
    /// hook did not tell it, and when `[attention.permission]` leaves it
    /// out.
    fn notified_ask(&self, event: &AttentionEvent, cx: &App) -> Option<(u64, Ask)> {
        let AttentionKind::Waiting {
            reason: WaitReason::Permission,
            ..
        } = event.kind
        else {
            return None;
        };
        if !self.settings.attention().permission.details {
            return None;
        }
        self.terminal_with_id(event.pane, cx)?
            .read(cx)
            .permission_ask()
    }

    /// Whether the notification of an event that says what is asked has
    /// Allow and Deny: when the settings keep them, and the row of the
    /// agent has them too.
    fn answers_from_notification(&self, event: &AttentionEvent, cx: &App) -> bool {
        if !self.settings.attention().permission.shows_buttons() {
            return false;
        }
        session_rows(self.session_entries(false, cx))
            .into_iter()
            .find(|row| row.pane == event.pane)
            .is_some_and(|row| row.controls().buttons.contains(&SessionButton::Allow))
    }

    /// Answers the agent of the terminal numbered `number` with `button`
    /// of its notification, as the session list does, if the
    /// notification's permission is the one the agent waits for: a button
    /// of a wait that is over sends nothing, so that no answer reaches
    /// another question. A notification is answered once. Returns whether
    /// the terminal is in this window.
    pub(crate) fn answer_from_notification(
        &mut self,
        number: u64,
        button: SessionButton,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pane) = self.pane_numbered(number, cx) else {
            return false;
        };
        let asked = self.attention.asked.remove(&pane);
        let waits_for = self
            .terminal_with_id(pane, cx)
            .and_then(|view| view.read(cx).permission_ask())
            .map(|(number, _)| number);
        if asked.is_some() && asked == waits_for {
            self.press_session_button(pane, button, window, cx);
        }
        true
    }

    /// The notification of an event: what happened, and where: the
    /// workspace and the tab, or for an agent behind the window its name
    /// and its folder. A permission says `ask` under the place, and has
    /// Allow and Deny with `buttons`.
    fn notification(
        &self,
        event: &AttentionEvent,
        ask: Option<&str>,
        buttons: bool,
        cx: &App,
    ) -> SystemNotification {
        let place = self
            .place_of(event.pane, cx)
            .map(|(workspace, tab)| {
                let name = self.workspace_name(workspace).unwrap_or_default();
                let label = self
                    .workspace_tabs(workspace)
                    .map(|tabs| tabs.read(cx).label(tab, cx))
                    .unwrap_or_default();
                format!("{name} › {label}")
            })
            .or_else(|| {
                // An agent behind the window is in no workspace or tab.
                let parts = self.behind_parts(event.pane, cx);
                (!parts.is_empty()).then(|| parts.join(" · "))
            })
            .unwrap_or_else(|| APP_NAME.into());
        let (title, body) = match &event.kind {
            AttentionKind::Done { agent } => (format!("{} finished", agent_name(*agent)), place),
            AttentionKind::Failed { agent } => {
                (format!("{} stopped on an error", agent_name(*agent)), place)
            }
            AttentionKind::Waiting {
                agent,
                reason: WaitReason::Permission | WaitReason::Trust,
            } => {
                let body = match ask {
                    Some(ask) => format!("{place}\n{ask}"),
                    None => place,
                };
                (format!("{} asks for permission", agent_name(*agent)), body)
            }
            AttentionKind::Waiting {
                agent,
                reason: WaitReason::Question | WaitReason::Choice,
            } => (format!("{} has a question", agent_name(*agent)), place),
            // What the program wrote is all in the body: the title says
            // that a program of the terminal asked, and where.
            AttentionKind::Osc { title, body } => (
                format!("{PROGRAM_SOURCE} · {place}"),
                match title {
                    Some(title) if !title.is_empty() => format!("{title}: {body}"),
                    _ => body.clone(),
                },
            ),
            AttentionKind::Command {
                line,
                ran,
                exit_code,
            } => {
                let line = line.as_deref().unwrap_or(COMMAND);
                let title = if failed(*exit_code) {
                    format!("{line} failed")
                } else {
                    format!("{line} finished")
                };
                (
                    title,
                    format!("{place}\n{}", command_outcome(*ran, *exit_code)),
                )
            }
        };
        SystemNotification {
            tag: tag_of(event.pane).into(),
            title: title.into(),
            body: body.into(),
            actions: if buttons {
                vec![
                    notification_action(ALLOW_ACTION, SessionButton::Allow),
                    notification_action(DENY_ACTION, SessionButton::Deny),
                ]
            } else {
                Vec::new()
            },
        }
    }

    /// Selects the workspace and the tab of a pane and gives the pane the
    /// keyboard. Returns whether the pane is in this window.
    pub fn show_pane(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((workspace, tab)) = self.place_of(pane, cx) else {
            return false;
        };
        self.show_pane_at(pane, workspace, tab, window, cx)
    }

    /// Selects `workspace` and `tab`, where `pane` is, and gives the pane
    /// the keyboard. Returns whether the workspace is in this window.
    pub(crate) fn show_pane_at(
        &mut self,
        pane: PaneId,
        workspace: WorkspaceId,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tabs) = self.workspace_tabs(workspace) else {
            return false;
        };
        // Going to a pane the peek shows ends the peek: the pane is
        // looked at where it is.
        if self.peeked() == Some(pane) {
            self.end_peek(cx);
        }
        tabs.update(cx, |tabs, cx| {
            if let Some(grid) = tabs.grid(tab).cloned() {
                grid.update(cx, |grid, cx| grid.focus(pane, window, cx));
            }
            tabs.select(tab, window, cx);
        });
        let _ = self.workspaces.select(workspace);
        self.focus_selected(window, cx);
        self.look(window, cx);
        true
    }
}

/// A button of a notification, under the label of the session list's.
fn notification_action(id: &'static str, button: SessionButton) -> SystemNotificationAction {
    SystemNotificationAction {
        id: id.into(),
        label: button.label().into(),
    }
}

/// The name of an agent as the user knows it.
pub(crate) fn agent_name(agent: Option<&str>) -> &'static str {
    agent
        .and_then(|id| builtin().into_iter().find(|definition| definition.id == id))
        .map_or("The agent", |definition| definition.name)
}

/// What a command whose line the shell did not tell is called.
pub(crate) const COMMAND: &str = "Command";

/// Whether a command ended with an exit code other than 0.
pub(crate) fn failed(exit_code: Option<i32>) -> bool {
    exit_code.is_some_and(|code| code != 0)
}

/// How long a command ran and, if it failed, its exit code, said in a
/// sentence.
pub(crate) fn command_outcome(ran: Duration, exit_code: Option<i32>) -> String {
    let ran = ran_for(ran);
    match exit_code {
        Some(code) if code != 0 => format!("{ran}かかり、終了コード {code} で終わりました"),
        _ => format!("{ran}かかりました"),
    }
}

/// How long a command ran, in whole seconds under an hour and in whole
/// minutes from an hour on.
pub fn ran_for(ran: Duration) -> String {
    let seconds = ran.as_secs();
    let (hours, minutes, seconds) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    match (hours, minutes, seconds) {
        (0, 0, seconds) => format!("{seconds}秒"),
        (0, minutes, 0) => format!("{minutes}分"),
        (0, minutes, seconds) => format!("{minutes}分{seconds}秒"),
        (hours, 0, _) => format!("{hours}時間"),
        (hours, minutes, _) => format!("{hours}時間{minutes}分"),
    }
}
