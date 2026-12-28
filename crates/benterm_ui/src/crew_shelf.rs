//! The shelf under the title bar (`[ui] crew_shelf`): a card for each
//! session and bot, with its icon, its title, where it is and the word of
//! its state, in one row between the tab bar and the panes.
//!
//! Which cards the row has room for is decided in
//! `benterm_layout::crew_shelf`; this file measures them, draws them and
//! does what a press asks:
//!
//! - A card of a session goes to its pane, or opens the peek of an agent
//!   behind the window, as a row of the session list does.
//! - A card of a session that asks a permission opens a bubble under the
//!   shelf, with the whole command and Allow and Deny. They answer
//!   through [`BentermWindow::press_session_button`], as the buttons of
//!   the row and of the notification do, so a question answered in one
//!   place is answered in all. Allow is there only when the hook told the
//!   whole command, as on the notification. The bubble asks of the
//!   question it was opened for: news of the agent closes it.
//! - A card of a bot opens the bot, as its row does.
//! - The bundle of the cards that do not fit opens a list of them.
//! - At the right end, `+ Bot` opens the form for a new bot, and
//!   `Needs You N`, there only while something waits in Needs You, opens
//!   that list. Their room is taken before the cards', so they are never
//!   in the bundle.
//!
//! The cards are of the open workspace only: its sessions, and the bots
//! of its repository. What is elsewhere is in the bundle while it waits
//! for the user or stopped on an error, and not on the shelf otherwise.
//! With the rack on too, a workspace that a pane of the open workspace
//! made is of it, and so are the workspaces such a workspace made.
//!
//! The shelf is put away with Cmd-Alt-S, and the terminal takes its
//! height. Nothing on it moves: its states are words and colors.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use benterm_agent::{Ask, WaitReason};
use benterm_characters::Character;
use benterm_characters::session_mark::SessionMark;
use benterm_layout::crew_shelf::{
    Belonging, Card, Fit, Room, belonging, bot_is_here, fit_with_bundle, needs_you_entry,
    room_beside_entries, workspace_repository,
};
use benterm_layout::{PaneId, WorkspaceId};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement, IntoElement, KeyBinding,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, TextRun, Window, actions, div,
    font, px,
};

use crate::BentermWindow;
use crate::session_rows::{SessionButton, SessionPlace, SessionRow, SessionState};
use crate::terminal_view::hsla;

actions!(
    shelf,
    [
        /// Puts the shelf of the sessions and bots away, or back.
        ToggleCrewShelf,
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        "cmd-alt-s",
        ToggleCrewShelf,
        Some(crate::sidebar::KEY_CONTEXT),
    )]);
}

/// The height of a card.
const CARD_HEIGHT: f32 = 50.;
/// Above and below the cards.
const PADDING_Y: f32 = 6.;
/// The height of the shelf.
pub(crate) const HEIGHT: f32 = CARD_HEIGHT + 2. * PADDING_Y;
/// Inside a card, from its border to what is in it.
const CARD_PADDING: f32 = 8.;
/// The widths a card of a session and of a bot has with room.
const SESSION_WIDTH: f32 = 196.;
const URGENT_WIDTH: f32 = 240.;
const BOT_WIDTH: f32 = 130.;
/// The height of a line of a card, for its size of text, as the mock's
/// `line-height: 1.28`, which keeps three lines inside the card.
fn line(size: f32) -> gpui::Pixels {
    px((size * 1.28).ceil())
}
/// The side of the mark of a session.
const MARK: f32 = 28.;
/// The side of the disc behind a bot's picture, on its card and drawn
/// small.
const DISC: f32 = 36.;
const SMALL_DISC: f32 = 24.;
/// The thickness of the line around a card whose terminal is in the peek,
/// as the frame of the peek.
const PEEKED_LINE: f32 = 2.;
/// How far the picture is inside its disc.
const DISC_INSET: f32 = 2.;
/// The space between two bots drawn small.
const SMALL_GAP: f32 = 4.;
/// How strong the color of a session's mark is on the square behind it.
const MARK_TINT: f32 = 0.24;
/// The widths of the bubble and of the list, with room.
const BUBBLE_WIDTH: f32 = 560.;
const LIST_WIDTH: f32 = 380.;
/// How far under the shelf the bubble and the list float.
const FLOAT_GAP: f32 = 4.;
/// The height of the buttons at the right end of the shelf, inside its
/// row as a card is.
const ENTRY_HEIGHT: f32 = 30.;
/// The word of the button of a new bot.
const NEW_BOT_WORD: &str = "+ Bot";
/// The tooltips of the buttons at the right end of the shelf.
const NEW_BOT_TOOLTIP: &str = "New Bot · 新しい Bot を作る画面を開きます。";
const NEEDS_YOU_TOOLTIP: &str = "Needs You · 判断を待っているものの一覧を開きます。";
/// What the key help says of the buttons at the right end of the shelf.
pub const SHELF_KEYS_NOTE: &str = "札の列の右端にある + Bot で、新しい Bot を作る画面が開きます。Needs You に判断を待つものがあるときは、その隣に件数つきの Needs You が出て、押すと一覧が開きます。";
/// What the empty Needs You says of its button on the shelf.
pub const SHELF_NEEDS_YOU_NOTE: &str =
    "判断を待つものが1件以上あるときは、札の列の右端に Needs You のボタンが件数つきで出ます。";
/// The hint of the bots in the empty Needs You, with the shelf.
pub const SHELF_BOTS_HINT: &str = "Bot は、決まった時刻や間隔で同じ頼みごとを流します。札の列の右端にある + Bot か、コマンドパレットの Bot: New Bot で作れます。";
/// What the bubble says when the hook did not tell the whole command.
const ASK_UNKNOWN: &str =
    "コマンドの全文が届いていません。ターミナルで確かめてから答えてください。";
/// The question of the bubble.
const ASK_QUESTION: &str = "このコマンドを実行してもいいですか？";

/// The buttons at the right end of the shelf, and their widths.
struct Entries {
    new_bot: f32,
    /// The word of the button of Needs You and its width, while
    /// something waits there.
    needs_you: Option<(String, f32)>,
}

/// What a window keeps for its shelf.
#[derive(Default)]
pub(crate) struct Shelf {
    /// Whether the user put the shelf away. Kept while the window is open.
    put_away: bool,
    open: Option<Opened>,
    /// The agents on the shelf and in its bundle as it was last drawn,
    /// and where it put each card. Written in a frame, hence the cell.
    drawn: RefCell<Placing>,
}

#[derive(Default)]
struct Placing {
    shown: Vec<PaneId>,
    bundled: Vec<PaneId>,
    /// The places of the bots in the bundle, in what the shelf drew.
    bundled_bots: Vec<usize>,
    /// The left edge of each card of a session, and of the bundle, from
    /// the left of the shelf.
    lefts: HashMap<PaneId, f32>,
    bundle_left: f32,
}

/// What floats under the shelf.
#[derive(Clone, Debug, PartialEq)]
enum Opened {
    /// The bubble of the permission the agent of `pane` asks, with what
    /// its hook told of it when the bubble opened and that hook's number.
    Ask {
        pane: PaneId,
        ask: Option<(u64, Ask)>,
    },
    List,
}

impl Shelf {
    /// News of the agent of `pane`: a bubble of its question closes, as
    /// the question it was opened for may be over.
    pub(crate) fn forget(&mut self, pane: PaneId) {
        if matches!(&self.open, Some(Opened::Ask { pane: asked, .. }) if *asked == pane) {
            self.open = None;
        }
    }
}

/// What the card of a bot says, and whether it stands out as one that
/// waits for the user or stopped on an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotStanding {
    pub word: String,
    pub urgent: bool,
}

/// The state of a bot as its card says it: stopped; else the state of
/// its terminal if it waits or failed; else the questions it has in
/// Needs You; else the state of its terminal, or idle without one. A bot
/// that is not urgent says how many agents it started are running.
pub fn bot_standing(
    stopped: bool,
    needs_you: usize,
    state: Option<SessionState>,
    workers: usize,
) -> BotStanding {
    if stopped {
        return BotStanding {
            word: "Stopped".into(),
            urgent: false,
        };
    }
    if let Some(state) = state.filter(|state| is_urgent(*state)) {
        return BotStanding {
            word: state_word(state).into(),
            urgent: true,
        };
    }
    if needs_you > 0 {
        return BotStanding {
            word: format!("Needs You {needs_you}"),
            urgent: true,
        };
    }
    let word = state.map_or("Idle", state_word);
    let word = match workers {
        0 => word.to_owned(),
        1 => format!("{word} · 1 worker"),
        count => format!("{word} · {count} workers"),
    };
    BotStanding {
        word,
        urgent: false,
    }
}

/// The word of the state of a session on its card: the state, or what
/// it leaves open, as "Needs approval".
fn state_word(state: SessionState) -> &'static str {
    state.detail().unwrap_or(state.label())
}

/// Whether a state waits for the user or is an error, which keeps its
/// card on the shelf.
fn is_urgent(state: SessionState) -> bool {
    matches!(state, SessionState::Waiting(_) | SessionState::Error)
}

/// A card of a session as it is drawn.
struct SessionCard {
    row: SessionRow,
    /// The kind of the agent and where it is.
    place: String,
    word: &'static str,
    mark: Option<SessionMark>,
}

/// A card of a bot as it is drawn.
struct BotCard {
    name: String,
    character: Character,
    standing: BotStanding,
    /// Whether it stands out for an error rather than for a wait.
    failed: bool,
}

/// The sizes of the text of the cards.
#[derive(Clone)]
struct Type {
    family: SharedString,
    title: f32,
    small: f32,
}

impl Type {
    fn width(&self, window: &Window, text: &str, size: f32, weight: FontWeight) -> f32 {
        if text.is_empty() {
            return 0.;
        }
        let mut face = font(self.family.clone());
        face.weight = weight;
        let run = TextRun {
            len: text.len(),
            font: face,
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window
            .text_system()
            .shape_line(text.to_owned().into(), px(size), &[run], None);
        f32::from(line.width).ceil()
    }
}

impl BentermWindow {
    /// Whether the shelf is drawn now.
    pub(crate) fn shelf_shown(&self) -> bool {
        self.settings.crew_shelf() && !self.shelf.put_away
    }

    /// The height the shelf takes, which the pane area leaves it.
    pub(crate) fn shelf_space(&self) -> f32 {
        if self.shelf_shown() { HEIGHT } else { 0. }
    }

    fn toggle_crew_shelf(&mut self, cx: &mut Context<Self>) {
        self.shelf.put_away = !self.shelf.put_away;
        self.shelf.open = None;
        cx.notify();
    }

    /// Listens for the key of the shelf while the settings have one, so
    /// that the palette lists it only then.
    pub(crate) fn crew_shelf_actions<E: InteractiveElement>(
        &self,
        element: E,
        cx: &mut Context<Self>,
    ) -> E {
        if !self.settings.crew_shelf() {
            return element;
        }
        element
            .on_action(cx.listener(|this, _: &ToggleCrewShelf, _, cx| this.toggle_crew_shelf(cx)))
    }

    /// The agents whose cards were on the shelf when it was last drawn,
    /// from left to right.
    pub fn shelf_cards(&self, _: &App) -> Vec<PaneId> {
        self.shelf.drawn.borrow().shown.clone()
    }

    /// The agents that were in the bundle of the shelf when it was last
    /// drawn, in the order of its list.
    pub fn shelf_bundled(&self, _: &App) -> Vec<PaneId> {
        self.shelf.drawn.borrow().bundled.clone()
    }

    /// What the open bubble of the shelf asks to allow, if one is open
    /// and the hook told it.
    pub fn shelf_ask_line(&self) -> Option<String> {
        match &self.shelf.open {
            Some(Opened::Ask {
                ask: Some((_, ask)),
                ..
            }) => Some(ask.line.clone()),
            _ => None,
        }
    }

    /// A press on the card of the agent of `pane`: the bubble of the
    /// permission it asks, or its pane or its peek.
    /// A press on the card of the agent in the peek closes the peek.
    fn press_shelf_card(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        if self.peeked() == Some(pane) {
            self.shelf.open = None;
            self.close_peek(window, cx);
            return;
        }
        let asks = self.session_rows(cx).iter().any(|row| {
            row.pane == pane && row.state == SessionState::Waiting(WaitReason::Permission)
        });
        if asks {
            let ask = self
                .terminal_with_id(pane, cx)
                .and_then(|view| view.read(cx).permission_ask());
            self.shelf.open = Some(Opened::Ask { pane, ask });
            cx.notify();
            return;
        }
        self.shelf.open = None;
        self.select_session(pane, window, cx);
        cx.notify();
    }

    /// A press on `button` of the bubble: Go goes to the agent, and Allow
    /// and Deny answer it as its row does, if it still waits for the
    /// permission the bubble was opened for.
    fn press_shelf_button(
        &mut self,
        button: SessionButton,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Opened::Ask { pane, ask }) = self.shelf.open.take() else {
            return;
        };
        cx.notify();
        if button == SessionButton::Go {
            self.select_session(pane, window, cx);
            return;
        }
        let waits_for = self
            .terminal_with_id(pane, cx)
            .and_then(|view| view.read(cx).permission_ask())
            .map(|(number, _)| number);
        if ask.map(|(number, _)| number) == waits_for {
            self.press_session_button(pane, button, window, cx);
        }
    }

    /// A press on the card of the bot named `name`: it opens the bot, and
    /// closes the peek if the peek shows the bot.
    fn press_shelf_bot(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.bot_in_peek(name) {
            self.shelf.open = None;
            self.close_peek(window, cx);
            return;
        }
        self.open_bot(name, window, cx);
    }

    /// Whether the peek shows the terminal of the bot named `name`.
    fn bot_in_peek(&self, name: &str) -> bool {
        self.peeked().is_some() && self.bot_agent(name) == self.peeked()
    }

    /// The line around a card whose terminal is in the peek, in the color
    /// of the peek's mark and as thick as the peek's frame.
    fn peeked_line(&self, selector: String, radius: f32) -> gpui::Div {
        div()
            .debug_selector(move || selector.clone())
            .absolute()
            .inset_0()
            .rounded(px(radius))
            .border(px(PEEKED_LINE))
            .border_color(hsla(self.settings.theme().tabs.active_indicator))
    }

    /// The room right of the sidebar for the shelf, inside its padding.
    fn shelf_room(&self, window: &Window, cx: &App) -> f32 {
        let viewport = f32::from(window.viewport_size().width);
        let files = self.file_browser_width(viewport, cx);
        let shape = &self.settings.theme().shape;
        (viewport - self.sidebar_width() - 1. - 8. - files - 2. * shape.space).max(0.)
    }

    /// The repository of the open workspace: that of its task, else the
    /// one of a bot's that its focused pane is in.
    fn shelf_repository(&self, cx: &App) -> Option<PathBuf> {
        let known: Vec<PathBuf> = self
            .bots()
            .iter()
            .flat_map(|bot| bot.repositories.iter().cloned())
            .collect();
        let task = self
            .task_of_workspace(self.selected_workspace())
            .filter(|task| task.closed.is_none())
            .map(|task| task.repository.clone());
        if task.is_none() && known.is_empty() {
            return None;
        }
        let directory = task
            .is_none()
            .then(|| self.focused_terminal(cx)?.read(cx).working_directory())
            .flatten();
        workspace_repository(task.as_deref(), directory.as_deref(), &known)
    }

    /// The shelf, and what floats under it, for the pane area: `None`
    /// while it is not shown.
    pub(crate) fn crew_shelf(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<(AnyElement, Option<AnyElement>)> {
        if !self.shelf_shown() {
            *self.shelf.drawn.borrow_mut() = Placing::default();
            return None;
        }
        let theme = self.settings.theme().clone();
        let shape = theme.shape;
        let sidebar = &theme.sidebar;
        let kind = Type {
            family: sidebar.font_family.clone().into(),
            title: sidebar.font_size - 1.,
            small: sidebar.font_size - 3.,
        };
        let rows = self.session_rows(cx);
        let marks = self.session_marks(&rows, cx);
        let bot_panes: HashMap<PaneId, String> = self
            .bots()
            .iter()
            .filter_map(|bot| Some((self.bot_agent(&bot.name)?, bot.name.clone())))
            .collect();
        let selected = self.selected_workspace();
        let repository = self.shelf_repository(cx);
        let bot_here: HashMap<String, bool> = self
            .bots()
            .iter()
            .map(|bot| {
                let here = bot_is_here(&bot.repositories, repository.as_deref());
                (bot.name.clone(), here)
            })
            .collect();
        // A workspace is the open one, or a child of a pane of it.
        let ids: Vec<WorkspaceId> = self.workspaces.iter().map(|w| w.id()).collect();
        let parents = self.workspace_parents(cx);
        let top = ids.iter().position(|id| *id == selected);
        let within = |workspace: WorkspaceId| {
            workspace == selected
                || top
                    .zip(ids.iter().position(|id| *id == workspace))
                    .is_some_and(|(top, at)| {
                        benterm_layout::workspace_rack::is_within(&parents, at, top)
                    })
        };
        // A session is of the open workspace when its pane is, or, behind
        // the window, when what started it is.
        let is_here = |row: &SessionRow| {
            let mut row = row;
            for _ in 0..8 {
                if let Some(name) = bot_panes.get(&row.pane) {
                    return bot_here.get(name).copied().unwrap_or(false);
                }
                match row.place {
                    SessionPlace::Pane { workspace, .. } => return within(workspace),
                    SessionPlace::Background => {
                        let Some(parent) = row.parent else {
                            return false;
                        };
                        match rows.iter().find(|other| other.pane == parent) {
                            Some(parent) => row = parent,
                            // A pane without an agent of its own.
                            None => {
                                return self
                                    .locate(parent.get(), cx)
                                    .is_some_and(|place| within(place.workspace));
                            }
                        }
                    }
                }
            }
            false
        };
        let mut sessions: Vec<(Belonging, SessionCard)> = rows
            .iter()
            .filter(|row| !bot_panes.contains_key(&row.pane))
            .filter_map(|row| {
                let belongs = belonging(is_here(row), is_urgent(row.state));
                (belongs != Belonging::Hidden).then_some((belongs, row))
            })
            .map(|(belongs, row)| {
                let place = match row.place {
                    SessionPlace::Pane { workspace, .. } => self.drawn_label(workspace, cx),
                    SessionPlace::Background => row
                        .parent
                        .and_then(|parent| bot_panes.get(&parent).cloned())
                        .unwrap_or_else(|| "background".to_owned()),
                };
                (
                    belongs,
                    SessionCard {
                        place: format!("{} · {place}", row.kind()),
                        word: state_word(row.state),
                        mark: marks.get(&row.pane).copied(),
                        row: row.clone(),
                    },
                )
            })
            .collect();
        // The cards first, then what is in the bundle for being elsewhere.
        sessions.sort_by_key(|(belongs, _)| *belongs != Belonging::Card);
        let here_sessions = sessions
            .iter()
            .filter(|(belongs, _)| *belongs == Belonging::Card)
            .count();
        let sessions: Vec<SessionCard> = sessions.into_iter().map(|(_, card)| card).collect();
        let mut bots: Vec<(Belonging, BotCard)> = self
            .bots()
            .iter()
            .map(|bot| {
                let pane = self.bot_agent(&bot.name);
                let state = pane.and_then(|pane| {
                    rows.iter()
                        .find(|row| row.pane == pane)
                        .map(|row| row.state)
                });
                let workers = pane.map_or(0, |pane| {
                    rows.iter().filter(|row| row.parent == Some(pane)).count()
                });
                let card = BotCard {
                    name: bot.name.clone(),
                    character: Character::shown(bot.character.as_deref(), &bot.name),
                    failed: !bot.stopped && state == Some(SessionState::Error),
                    standing: bot_standing(
                        bot.stopped,
                        self.bot_needs_you_count(&bot.name, cx),
                        state,
                        workers,
                    ),
                };
                let here = bot_here.get(&bot.name).copied().unwrap_or(false);
                (belonging(here, card.standing.urgent), card)
            })
            .filter(|(belongs, _)| *belongs != Belonging::Hidden)
            .collect();
        bots.sort_by_key(|(belongs, _)| *belongs != Belonging::Card);
        let here_bots = bots
            .iter()
            .filter(|(belongs, _)| *belongs == Belonging::Card)
            .count();
        let bots: Vec<BotCard> = bots.into_iter().map(|(_, card)| card).collect();

        // What each card asks of the row.
        let frame = 2. * shape.line + 2. * CARD_PADDING;
        let session_cards: Vec<Card> = sessions[..here_sessions]
            .iter()
            .map(|card| {
                let urgent = is_urgent(card.row.state);
                let weight = if urgent { FontWeight::BOLD } else { FontWeight::NORMAL };
                let least = frame + MARK + shape.space + kind.width(window, card.word, kind.small, weight);
                let width = if urgent { URGENT_WIDTH } else { SESSION_WIDTH };
                Card {
                    width: width.max(least),
                    least,
                    urgent,
                    here: matches!(card.row.place, SessionPlace::Pane { workspace, .. } if within(workspace)),
                }
            })
            .collect();
        let bot_cards: Vec<Card> = bots[..here_bots]
            .iter()
            .map(|card| {
                let weight = if card.standing.urgent {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                };
                let least = frame
                    + DISC
                    + shape.space
                    + kind.width(window, &card.standing.word, kind.small, weight);
                Card {
                    width: BOT_WIDTH.max(least),
                    least,
                    urgent: card.standing.urgent,
                    here: false,
                }
            })
            .collect();
        let total = sessions.len() + bots.len() - here_bots;
        let (waiting, failed) = counts(sessions.iter().map(|card| card.row.state));
        let (waiting, failed) = (
            waiting + bots[here_bots..].iter().filter(|bot| !bot.failed).count(),
            failed + bots[here_bots..].iter().filter(|bot| bot.failed).count(),
        );
        let bundle = frame
            + kind
                .width(
                    window,
                    &bundle_label(total),
                    kind.title,
                    FontWeight::SEMIBOLD,
                )
                .max(kind.width(
                    window,
                    &bundle_note(waiting, failed),
                    kind.small,
                    FontWeight::BOLD,
                ));
        let entry_frame = 2. * shape.line + 2. * CARD_PADDING;
        let entries = Entries {
            new_bot: entry_frame
                + kind.width(window, NEW_BOT_WORD, kind.title, FontWeight::SEMIBOLD),
            needs_you: needs_you_entry(self.needs_you(cx).len()).map(|word| {
                let width =
                    entry_frame + kind.width(window, &word, kind.title, FontWeight::SEMIBOLD);
                (word, width)
            }),
        };
        let mut widths = vec![entries.new_bot];
        widths.extend(entries.needs_you.as_ref().map(|(_, width)| *width));
        let room = Room {
            width: room_beside_entries(self.shelf_room(window, cx), &widths, shape.space),
            gap: shape.space,
            bundle,
            divider: shape.line,
            small_bot: SMALL_DISC,
            small_gap: SMALL_GAP,
        };
        let elsewhere = here_sessions < sessions.len() || here_bots < bots.len();
        let mut fit = fit_with_bundle(&session_cards, &bot_cards, &room, elsewhere);
        // What is elsewhere goes after what did not fit.
        fit.bundled.extend(here_sessions..sessions.len());
        let bundled_bots: Vec<usize> = (here_bots..bots.len()).collect();

        // Where each card is.
        let mut placing = Placing::default();
        let mut x = 0.;
        for placed in &fit.sessions {
            let pane = sessions[placed.index].row.pane;
            placing.shown.push(pane);
            placing.lefts.insert(pane, x);
            x += placed.width + room.gap;
        }
        placing.bundle_left = x;
        placing.bundled = fit
            .bundled
            .iter()
            .map(|at| sessions[*at].row.pane)
            .collect();
        placing.bundled_bots = bundled_bots;
        let floating = self.shelf_float(&sessions, &bots, &placing, &kind, window, cx);
        let shelf = self.shelf_row(
            &sessions,
            &bots,
            (&fit, &placing.bundled_bots),
            (&room, &entries),
            &kind,
            cx,
        );
        *self.shelf.drawn.borrow_mut() = placing;
        Some((shelf, floating))
    }
}

/// How many of `states` wait for the user and how many are errors.
fn counts(states: impl Iterator<Item = SessionState>) -> (usize, usize) {
    states.fold((0, 0), |(waiting, failed), state| match state {
        SessionState::Waiting(_) => (waiting + 1, failed),
        SessionState::Error => (waiting, failed + 1),
        _ => (waiting, failed),
    })
}

fn bundle_label(count: usize) -> String {
    format!("ほか {count} 件")
}

/// What the bundle says of the urgent cards in it, if it has any.
fn bundle_note(waiting: usize, failed: usize) -> String {
    let mut parts = Vec::new();
    if waiting > 0 {
        parts.push(format!("Waiting {waiting}"));
    }
    if failed > 0 {
        parts.push(format!("Error {failed}"));
    }
    parts.join(" · ")
}

impl BentermWindow {
    /// The row of the shelf: the cards of the sessions, the bundle, a
    /// divider, the bots, and the buttons of a new bot and of Needs You.
    fn shelf_row(
        &self,
        sessions: &[SessionCard],
        bots: &[BotCard],
        (fit, bundled_bots): (&Fit, &[usize]),
        (room, entries): (&Room, &Entries),
        kind: &Type,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.settings.theme();
        let shape = theme.shape;
        let card = theme.card;
        let sidebar = &theme.sidebar;
        let cards: Vec<AnyElement> = fit
            .sessions
            .iter()
            .enumerate()
            .map(|(position, placed)| {
                self.shelf_session_card(position, &sessions[placed.index], placed.width, kind, cx)
            })
            .collect();
        let bundle = (!fit.bundled.is_empty() || !bundled_bots.is_empty()).then(|| {
            let (waiting, failed) = counts(fit.bundled.iter().map(|at| sessions[*at].row.state));
            let bots_failed = bundled_bots.iter().filter(|at| bots[**at].failed).count();
            let (waiting, failed) = (
                waiting + bundled_bots.len() - bots_failed,
                failed + bots_failed,
            );
            let label = bundle_label(fit.bundled.len() + bundled_bots.len());
            let note = bundle_note(waiting, failed);
            let selector = format!("shelf-bundle-label:{label}");
            div()
                .id("shelf-bundle")
                .debug_selector(|| "shelf-bundle".into())
                .flex_none()
                .w(px(room.bundle))
                .h(px(CARD_HEIGHT))
                .flex()
                .flex_col()
                .justify_center()
                .px(px(CARD_PADDING))
                .rounded(px(shape.radius_card))
                .border(px(shape.line))
                .border_dashed()
                .border_color(hsla(card.border))
                .cursor_pointer()
                .hover(|bundle| bundle.border_color(hsla(sidebar.item_secondary_text)))
                .child(
                    div()
                        .debug_selector(move || selector.clone())
                        .whitespace_nowrap()
                        .text_size(px(kind.title))
                        .line_height(line(kind.title))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(sidebar.item_text))
                        .child(label),
                )
                .when(!note.is_empty(), |bundle| {
                    bundle.child(
                        div()
                            .debug_selector(|| "shelf-bundle-note".into())
                            .whitespace_nowrap()
                            .text_size(px(kind.small))
                            .line_height(line(kind.small))
                            .font_weight(FontWeight::BOLD)
                            .text_color(hsla(if waiting > 0 {
                                sidebar.session_waiting
                            } else {
                                sidebar.session_error
                            }))
                            .child(note),
                    )
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.shelf.open = Some(Opened::List);
                    cx.notify();
                }))
        });
        let bot_shown = !(fit.bots.is_empty() && fit.small_bots.is_empty());
        let divider = (bot_shown && !(cards.is_empty() && bundle.is_none())).then(|| {
            div()
                .flex_none()
                .w(px(room.divider))
                .h(px(CARD_HEIGHT - 16.))
                .rounded_full()
                .bg(hsla(card.border))
        });
        let bot_cards: Vec<AnyElement> = fit
            .bots
            .iter()
            .map(|placed| {
                self.shelf_bot_card(placed.index, &bots[placed.index], placed.width, kind, cx)
            })
            .collect();
        let small: Vec<AnyElement> = fit
            .small_bots
            .chunks(2)
            .map(|column| {
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(CARD_HEIGHT - 2. * SMALL_DISC))
                    .children(column.iter().map(|at| self.small_bot(*at, &bots[*at], cx)))
                    .into_any_element()
            })
            .collect();
        div()
            .id("crew-shelf")
            .debug_selector(|| "crew-shelf".into())
            .size_full()
            .flex()
            .items_center()
            .gap(px(room.gap))
            .px(px(shape.space))
            .overflow_hidden()
            .font_family(kind.family.clone())
            .children(cards)
            .children(bundle)
            .children(divider)
            .children(bot_cards)
            .when(!small.is_empty(), |row| {
                row.child(div().flex().flex_none().gap(px(SMALL_GAP)).children(small))
            })
            .child(self.shelf_entry(
                "shelf-new-bot",
                NEW_BOT_WORD.to_owned(),
                entries.new_bot,
                NEW_BOT_TOOLTIP,
                None,
                kind,
                cx.listener(|this, _, window, cx| this.open_new_bot_form(window, cx)),
            ))
            .children(entries.needs_you.as_ref().map(|(word, width)| {
                let waiting = theme.sidebar.session_waiting;
                self.shelf_entry(
                    "shelf-needs-you",
                    word.clone(),
                    *width,
                    NEEDS_YOU_TOOLTIP,
                    Some(waiting),
                    kind,
                    cx.listener(|this, _, window, cx| this.open_needs_you(window, cx)),
                )
            }))
            .into_any_element()
    }

    /// A button at the right end of the shelf, named `id`, that says
    /// `word`, in `color` if it stands out.
    #[allow(clippy::too_many_arguments)]
    fn shelf_entry(
        &self,
        id: &'static str,
        word: String,
        width: f32,
        tooltip: &'static str,
        color: Option<benterm_core::Rgb>,
        kind: &Type,
        press: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.settings.theme();
        let shape = theme.shape;
        let sidebar = &theme.sidebar;
        let label = format!("{id}-label:{word}");
        div()
            .id(id)
            .debug_selector(move || id.into())
            .flex_none()
            .w(px(width))
            .h(px(ENTRY_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .px(px(CARD_PADDING))
            .rounded(px(shape.radius_card))
            .bg(hsla(theme.card.face))
            .border(px(shape.line))
            .border_color(hsla(color.unwrap_or(theme.card.border)))
            .cursor_pointer()
            .hover(|button| button.border_color(hsla(sidebar.item_secondary_text)))
            .tooltip(crate::tooltip::Tooltip::text(tooltip, theme.menu.clone()))
            .child(
                div()
                    .debug_selector(move || label.clone())
                    .whitespace_nowrap()
                    .text_size(px(kind.title))
                    .line_height(line(kind.title))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(color.unwrap_or(sidebar.item_text)))
                    .child(word),
            )
            .on_click(press)
            .into_any_element()
    }

    /// The icon of a session: its mark on a square with round corners.
    fn shelf_mark(&self, card: &SessionCard, side: f32) -> AnyElement {
        let theme = self.settings.theme();
        let sidebar = &theme.sidebar;
        match card.mark {
            Some(mark) => {
                let color = sidebar.workspace_colors[mark.color % sidebar.workspace_colors.len()];
                crate::icons::session_mark(
                    mark,
                    hsla(color),
                    crate::design::with_alpha(color, MARK_TINT),
                    hsla(theme.card.face),
                    side,
                )
                .into_any_element()
            }
            None => crate::icons::agent(card.row.icon(), hsla(sidebar.section_header_text), side)
                .into_any_element(),
        }
    }

    fn shelf_session_card(
        &self,
        position: usize,
        card: &SessionCard,
        width: f32,
        kind: &Type,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.settings.theme();
        let shape = theme.shape;
        let sidebar = &theme.sidebar;
        let pane = card.row.pane;
        let state = card.row.state;
        let color = state.work().sidebar_color(sidebar);
        let urgent = is_urgent(state);
        let word = card.word;
        let title = card.row.title();
        let peeked = (self.peeked() == Some(pane))
            .then(|| self.peeked_line(format!("shelf-card-{position}-peeked"), shape.radius_card));
        div()
            .id(("shelf-card", pane.get()))
            .debug_selector(move || format!("shelf-card-{position}"))
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(CARD_HEIGHT))
            .flex()
            .items_center()
            .gap(px(shape.space))
            .px(px(CARD_PADDING))
            .rounded(px(shape.radius_card))
            .bg(hsla(theme.card.face))
            .border(px(shape.line))
            .border_color(hsla(if urgent { color } else { theme.card.border }))
            .cursor_pointer()
            .when(!urgent, |card| {
                card.hover(|card| card.border_color(hsla(sidebar.item_secondary_text)))
            })
            .tooltip(crate::tooltip::Tooltip::text(
                format!("{} · {title}", card.place),
                theme.menu.clone(),
            ))
            .child(
                div()
                    .debug_selector(move || format!("shelf-card-{position}-mark"))
                    .flex_none()
                    .child(self.shelf_mark(card, MARK)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_start()
                    .child(
                        div()
                            .debug_selector(move || format!("shelf-card-{position}-title"))
                            .w_full()
                            .truncate()
                            .text_size(px(kind.title))
                            .line_height(line(kind.title))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(sidebar.item_text))
                            .child(title),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("shelf-card-{position}-place"))
                            .w_full()
                            .truncate()
                            .text_size(px(kind.small))
                            .line_height(line(kind.small))
                            .text_color(hsla(sidebar.item_secondary_text))
                            .child(card.place.clone()),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("shelf-card-{position}-state:{word}"))
                            .flex_none()
                            .whitespace_nowrap()
                            .text_size(px(kind.small))
                            .line_height(line(kind.small))
                            .when(urgent, |word| word.font_weight(FontWeight::BOLD))
                            .text_color(hsla(color))
                            .child(word),
                    ),
            )
            .children(peeked)
            .on_click(
                cx.listener(move |this, _, window, cx| this.press_shelf_card(pane, window, cx)),
            )
            .into_any_element()
    }

    /// The picture of a bot on its light round disc.
    fn bot_disc(&self, character: Character, side: f32, picture: Option<String>) -> gpui::Div {
        let card = self.settings.theme().card;
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(side))
            .rounded_full()
            .bg(hsla(card.disc))
            .border(px(1.))
            .border_color(crate::design::with_alpha(
                card.disc_border,
                card.disc_border_alpha,
            ))
            .child(
                crate::character::small_picture(character, side - 2. * DISC_INSET)
                    .when_some(picture, |drawn, selector| {
                        drawn.debug_selector(move || selector.clone())
                    }),
            )
    }

    fn shelf_bot_card(
        &self,
        position: usize,
        card: &BotCard,
        width: f32,
        kind: &Type,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.settings.theme();
        let shape = theme.shape;
        let sidebar = &theme.sidebar;
        let urgent = card.standing.urgent;
        let color = match (urgent, card.failed) {
            (true, true) => sidebar.session_error,
            (true, false) => sidebar.session_waiting,
            (false, _) => sidebar.item_secondary_text,
        };
        let word = card.standing.word.clone();
        let selector = format!("shelf-bot-{position}-state:{word}");
        let character = card.character;
        let name = card.name.clone();
        let peeked = self
            .bot_in_peek(&card.name)
            .then(|| self.peeked_line(format!("shelf-bot-{position}-peeked"), shape.radius_card));
        div()
            .id(("shelf-bot", position))
            .debug_selector(move || format!("shelf-bot-{position}"))
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(CARD_HEIGHT))
            .flex()
            .items_center()
            .gap(px(shape.space))
            .px(px(CARD_PADDING))
            .rounded(px(shape.radius_card))
            .bg(hsla(theme.card.face))
            .border(px(shape.line))
            .border_color(hsla(if urgent { color } else { theme.card.border }))
            .cursor_pointer()
            .tooltip(crate::tooltip::Tooltip::text(
                format!("Bot · {}", card.name),
                theme.menu.clone(),
            ))
            .child(
                self.bot_disc(
                    character,
                    DISC,
                    Some(format!(
                        "shelf-bot-{position}-character-{}",
                        character.name()
                    )),
                )
                .debug_selector(move || format!("shelf-bot-{position}-disc")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_start()
                    .child(
                        div()
                            .debug_selector(move || format!("shelf-bot-{position}-name"))
                            .w_full()
                            .truncate()
                            .text_size(px(kind.title))
                            .line_height(line(kind.title))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(sidebar.item_text))
                            .child(card.name.clone()),
                    )
                    .child(
                        div()
                            .debug_selector(move || selector.clone())
                            .flex_none()
                            .whitespace_nowrap()
                            .text_size(px(kind.small))
                            .line_height(line(kind.small))
                            .when(urgent, |word| word.font_weight(FontWeight::BOLD))
                            .text_color(hsla(color))
                            .child(word),
                    ),
            )
            .children(peeked)
            .on_click(
                cx.listener(move |this, _, window, cx| this.press_shelf_bot(&name, window, cx)),
            )
            .map(|drawn| self.bot_card_menu(drawn, &card.name, cx))
            .into_any_element()
    }

    /// Opens the menu of the bot named `name` with the right button: what
    /// the buttons of its row in the sidebar of before do.
    fn bot_card_menu<E: InteractiveElement>(
        &self,
        card: E,
        name: &str,
        cx: &mut Context<Self>,
    ) -> E {
        let name = name.to_owned();
        card.on_mouse_down(
            gpui::MouseButton::Right,
            cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                let Some(at) = this.bots().iter().position(|bot| bot.name == name) else {
                    return;
                };
                let target = crate::context_menu::MenuTarget::Bot(at);
                this.open_context_menu(target, event.position, window, cx);
            }),
        )
    }

    /// A bot drawn small, without its name: what it is doing is in its
    /// tooltip, and it is never one that waits or failed.
    fn small_bot(&self, position: usize, card: &BotCard, cx: &mut Context<Self>) -> AnyElement {
        let name = card.name.clone();
        div()
            .id(("shelf-small-bot", position))
            .debug_selector(move || format!("shelf-small-bot-{position}"))
            .cursor_pointer()
            .tooltip(crate::tooltip::Tooltip::text(
                format!("{} · {}", card.name, card.standing.word),
                self.settings.theme().menu.clone(),
            ))
            .relative()
            .child(self.bot_disc(card.character, SMALL_DISC, None))
            .children(self.bot_in_peek(&card.name).then(|| {
                self.peeked_line(
                    format!("shelf-small-bot-{position}-peeked"),
                    SMALL_DISC / 2.,
                )
            }))
            .on_click(
                cx.listener(move |this, _, window, cx| this.press_shelf_bot(&name, window, cx)),
            )
            .map(|small| self.bot_card_menu(small, &card.name, cx))
            .into_any_element()
    }
}

impl BentermWindow {
    /// The bubble or the list that is open, under the shelf, left where
    /// its card is and inside the pane area. `None` when none is open,
    /// or when its agent is gone.
    fn shelf_float(
        &mut self,
        sessions: &[SessionCard],
        bots: &[BotCard],
        placing: &Placing,
        kind: &Type,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.shelf.open.clone()?;
        let shape = self.settings.theme().shape;
        let area = self.shelf_room(window, cx) + 2. * shape.space;
        let place = |left: f32, width: f32| {
            let width = width.min(area - 2. * shape.space).max(0.);
            let left = (shape.space + left)
                .min(area - shape.space - width)
                .max(shape.space);
            (left, width)
        };
        let top = crate::main_view::BAR_HEIGHT + HEIGHT + FLOAT_GAP;
        match open {
            Opened::Ask { pane, ask } => {
                let Some(card) = sessions.iter().find(|card| card.row.pane == pane) else {
                    self.shelf.open = None;
                    return None;
                };
                let left = placing
                    .lefts
                    .get(&pane)
                    .copied()
                    .unwrap_or(placing.bundle_left);
                let (left, width) = place(left, BUBBLE_WIDTH);
                let others = sessions
                    .iter()
                    .filter(|other| {
                        other.row.pane != pane
                            && matches!(other.row.state, SessionState::Waiting(_))
                    })
                    .count();
                Some(
                    self.ask_bubble(card, ask.as_ref().map(|(_, ask)| ask), others, kind, cx)
                        .top(px(top))
                        .left(px(left))
                        .w(px(width))
                        .into_any_element(),
                )
            }
            Opened::List => {
                let (left, width) = place(placing.bundle_left, LIST_WIDTH);
                Some(
                    self.shelf_list(
                        sessions,
                        &placing.bundled,
                        bots,
                        &placing.bundled_bots,
                        kind,
                        cx,
                    )
                    .top(px(top))
                    .left(px(left))
                    .w(px(width))
                    .into_any_element(),
                )
            }
        }
    }

    /// A button of the bubble.
    fn bubble_button(
        &self,
        name: &'static str,
        label: &'static str,
        strong: bool,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = self.settings.theme();
        let sidebar = &theme.sidebar;
        let (background, border, text) = if strong {
            (
                sidebar.item_active_indicator,
                sidebar.item_active_indicator,
                sidebar.workspace_icon_text,
            )
        } else {
            (sidebar.field_background, sidebar.border, sidebar.item_text)
        };
        div()
            .id(name)
            .debug_selector(move || format!("shelf-ask-{name}"))
            .flex_none()
            .px(px(14.))
            .py(px(5.))
            .rounded(px(theme.shape.radius_pill))
            .border(px(theme.shape.line))
            .border_color(hsla(border))
            .bg(hsla(background))
            .text_color(hsla(text))
            .font_weight(FontWeight::BOLD)
            .cursor_pointer()
            .child(label)
    }

    /// The bubble of a permission: who asks, the whole command wrapped,
    /// and the buttons the row of the agent has. Allow is there only for
    /// a command the hook told whole.
    fn ask_bubble(
        &self,
        card: &SessionCard,
        ask: Option<&Ask>,
        others: usize,
        kind: &Type,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = self.settings.theme();
        let shape = theme.shape;
        let sidebar = &theme.sidebar;
        let whole = ask.filter(|ask| ask.whole);
        let buttons: Vec<SessionButton> = card
            .row
            .controls()
            .buttons
            .iter()
            .copied()
            .filter(|button| *button != SessionButton::Allow || whole.is_some())
            .chain(
                (!card.row.controls().buttons.contains(&SessionButton::Go))
                    .then_some(SessionButton::Go),
            )
            .collect();
        let header = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(div().flex_none().child(self.shelf_mark(card, MARK)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(kind.title + 2.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(hsla(sidebar.item_text))
                            .child(format!("{} が許可を求めています", card.row.kind())),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(kind.small + 1.))
                            .text_color(hsla(sidebar.item_secondary_text))
                            .child(format!("{} · {}", card.place, card.row.title())),
                    ),
            );
        let command = ask.map(|ask| {
            let terminal = &theme.terminal;
            div()
                .id("shelf-ask-command")
                .debug_selector(|| "shelf-ask-command".into())
                .max_h(px(180.))
                .overflow_y_scroll()
                .p(px(10.))
                .rounded(px(shape.radius_inset))
                .bg(hsla(terminal.background))
                .border(px(shape.line_thin))
                .border_color(hsla(theme.card.border))
                .font_family(SharedString::from(
                    terminal.font_families.first().cloned().unwrap_or_default(),
                ))
                .text_size(px(kind.title))
                .text_color(hsla(terminal.foreground))
                .child(ask.line.clone())
        });
        let says = if whole.is_some() {
            ASK_QUESTION
        } else {
            ASK_UNKNOWN
        };
        let pane = card.row.pane;
        let row = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .children(buttons.into_iter().map(|button| {
                let (name, strong) = match button {
                    SessionButton::Allow => ("allow", true),
                    SessionButton::Deny => ("deny", false),
                    SessionButton::Go => ("go", false),
                };
                self.bubble_button(name, button.label(), strong)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.press_shelf_button(button, window, cx)
                    }))
            }))
            .child(
                self.bubble_button("close", "Close", false)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.shelf.open = None;
                        cx.notify();
                    })),
            )
            .when(others > 0, |row| {
                row.child(
                    div()
                        .ml_auto()
                        .text_size(px(kind.small + 1.))
                        .text_color(hsla(sidebar.item_secondary_text))
                        .child(format!("ほかに返事待ちが {others} 件あります")),
                )
            });
        div()
            .id(("shelf-ask", pane.get()))
            .debug_selector(|| "shelf-ask".into())
            .absolute()
            .occlude()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(16.))
            .py(px(14.))
            .rounded(px(shape.radius_float))
            .bg(hsla(theme.card.face))
            .border(px(shape.line))
            .border_color(hsla(sidebar.session_waiting))
            .shadow_lg()
            .font_family(kind.family.clone())
            .text_size(px(kind.title + 1.))
            .text_color(hsla(sidebar.item_text))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.shelf.open = None;
                cx.notify();
            }))
            .child(header)
            .child(div().child(says))
            .children(command)
            .child(row)
    }

    /// The list of the cards in the bundle: a press on a row does what a
    /// press on the card does.
    fn shelf_list(
        &self,
        sessions: &[SessionCard],
        bundled: &[PaneId],
        bots: &[BotCard],
        bundled_bots: &[usize],
        kind: &Type,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = self.settings.theme();
        let shape = theme.shape;
        let sidebar = &theme.sidebar;
        let rows = bundled
            .iter()
            .filter_map(|pane| sessions.iter().find(|card| card.row.pane == *pane))
            .enumerate()
            .map(|(position, card)| {
                let pane = card.row.pane;
                let state = card.row.state;
                let color = state.work().sidebar_color(sidebar);
                let word = card.word;
                div()
                    .id(("shelf-list-row", pane.get()))
                    .debug_selector(move || format!("shelf-list-row-{position}"))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .h(px(40.))
                    .px(px(8.))
                    .rounded(px(shape.radius_row))
                    .cursor_pointer()
                    .hover(|row| row.bg(hsla(sidebar.item_hover_background)))
                    .child(div().flex_none().child(self.shelf_mark(card, 22.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(kind.title))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(card.row.title()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(kind.small))
                                    .text_color(hsla(sidebar.item_secondary_text))
                                    .child(card.place.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_size(px(kind.small))
                            .when(is_urgent(state), |word| word.font_weight(FontWeight::BOLD))
                            .text_color(hsla(color))
                            .child(word),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.press_shelf_card(pane, window, cx)
                    }))
            })
            .collect::<Vec<_>>();
        let first = rows.len();
        let bot_rows = bundled_bots
            .iter()
            .filter_map(|at| bots.get(*at))
            .enumerate()
            .map(|(position, bot)| {
                let position = first + position;
                let name = bot.name.clone();
                let color = if bot.failed {
                    sidebar.session_error
                } else {
                    sidebar.session_waiting
                };
                div()
                    .id(("shelf-list-bot", position))
                    .debug_selector(move || format!("shelf-list-row-{position}"))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .h(px(40.))
                    .px(px(8.))
                    .rounded(px(shape.radius_row))
                    .cursor_pointer()
                    .hover(|row| row.bg(hsla(sidebar.item_hover_background)))
                    .child(
                        div()
                            .flex_none()
                            .child(self.bot_disc(bot.character, 22., None)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(kind.title))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(bot.name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(kind.small))
                                    .text_color(hsla(sidebar.item_secondary_text))
                                    .child("Bot"),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_size(px(kind.small))
                            .font_weight(FontWeight::BOLD)
                            .text_color(hsla(color))
                            .child(bot.standing.word.clone()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.shelf.open = None;
                        this.open_bot(&name, window, cx);
                    }))
            })
            .collect::<Vec<_>>();
        div()
            .id("shelf-list")
            .debug_selector(|| "shelf-list".into())
            .absolute()
            .occlude()
            .max_h(px(360.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .p(px(8.))
            .rounded(px(shape.radius_float))
            .bg(hsla(theme.card.face))
            .border(px(shape.line))
            .border_color(hsla(theme.card.border))
            .shadow_lg()
            .font_family(kind.family.clone())
            .text_color(hsla(sidebar.item_text))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.shelf.open = None;
                cx.notify();
            }))
            .children(rows)
            .children(bot_rows)
    }
}
