//! Which cards of the sessions and bots the shelf under the title bar has
//! room for. The shelf is one row: the cards of the sessions from the
//! left, the bundle of those that do not fit after them, a divider, and
//! the bots. A card that waits for the user or stopped on an error is
//! always on it, narrower if it has to be, but never narrower than keeps
//! its state whole. Only when not even those fit at their least do the
//! last of them go into the bundle, which then says how many of them it
//! has.
//!
//! The shelf has cards only for what is of the open workspace: its
//! sessions, and the bots of its repository. Of the rest, those that wait
//! for the user or stopped on an error are in the bundle, and the others
//! are not on the shelf.
//!
//! The window measures the cards and draws them; nothing here knows of
//! the screen.

use std::path::{Path, PathBuf};

/// What a card asks of the shelf, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    /// With its whole title.
    pub width: f32,
    /// The least that keeps the word of its state whole.
    pub least: f32,
    /// Whether it waits for the user or stopped on an error.
    pub urgent: bool,
    /// Whether its session is in the selected workspace, which puts it
    /// before the others that are not urgent.
    pub here: bool,
}

/// The room of the shelf and the sizes of what is not a card, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub width: f32,
    /// Between two things on the shelf.
    pub gap: f32,
    /// The width of the bundle.
    pub bundle: f32,
    /// The width of the line between the sessions and the bots.
    pub divider: f32,
    /// The side of the picture of a bot drawn small, without its name.
    pub small_bot: f32,
    /// Between two bots drawn small.
    pub small_gap: f32,
}

/// A card on the shelf.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    /// Its place in what [`fit`] was given.
    pub index: usize,
    pub width: f32,
}

/// What is on the shelf, from left to right.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fit {
    pub sessions: Vec<Placed>,
    /// The sessions in the bundle, in the order of the shelf.
    pub bundled: Vec<usize>,
    /// The bots drawn as cards.
    pub bots: Vec<Placed>,
    /// The bots drawn small, in columns of two, after the cards.
    pub small_bots: Vec<usize>,
}

impl Fit {
    /// How wide all that is on the shelf is.
    pub fn width(&self, room: &Room) -> f32 {
        let sessions = self.sessions_width(room);
        let bots = self.bots_width(room);
        let divider = if sessions > 0. && bots > 0. {
            room.divider + 2. * room.gap
        } else {
            0.
        };
        sessions + divider + bots
    }

    fn sessions_width(&self, room: &Room) -> f32 {
        let widths = self.sessions.iter().map(|placed| placed.width);
        let bundle = (!self.bundled.is_empty()).then_some(room.bundle);
        joined(widths.chain(bundle), room.gap)
    }

    fn bots_width(&self, room: &Room) -> f32 {
        let small =
            (!self.small_bots.is_empty()).then(|| small_bots_width(self.small_bots.len(), room));
        joined(
            self.bots.iter().map(|placed| placed.width).chain(small),
            room.gap,
        )
    }
}

/// How wide `count` bots drawn small are, in columns of two.
pub fn small_bots_width(count: usize, room: &Room) -> f32 {
    let columns = count.div_ceil(2);
    if columns == 0 {
        return 0.;
    }
    columns as f32 * room.small_bot + (columns - 1) as f32 * room.small_gap
}

/// The widths one after another with `gap` between each two.
fn joined(widths: impl Iterator<Item = f32>, gap: f32) -> f32 {
    let mut total = 0.;
    let mut count = 0;
    for width in widths {
        total += width;
        count += 1;
    }
    if count > 1 {
        total += (count - 1) as f32 * gap;
    }
    total
}

/// What the shelf has room for. The sessions are given in the order of
/// the panes, and are put first the urgent ones, then those of the
/// selected workspace, then the rest, each in the order given. The bots
/// keep their order. The bots are cards while all sessions fit beside
/// them; else only the urgent bots are, and the others are small.
pub fn fit(sessions: &[Card], bots: &[Card], room: &Room) -> Fit {
    fit_with_bundle(sessions, bots, room, false)
}

/// As [`fit`], with room kept for the bundle when `kept`, as it has
/// what is not of the open workspace whatever the cards are.
pub fn fit_with_bundle(sessions: &[Card], bots: &[Card], room: &Room, kept: bool) -> Fit {
    let reserve = if kept { room.bundle + room.gap } else { 0. };
    let mut order: Vec<usize> = (0..sessions.len()).collect();
    order.sort_by_key(|at| (!sessions[*at].urgent, !sessions[*at].here));

    let cards: Vec<Placed> = bots
        .iter()
        .enumerate()
        .map(|(index, bot)| Placed {
            index,
            width: bot.width,
        })
        .collect();
    let whole = Fit {
        sessions: order
            .iter()
            .map(|at| Placed {
                index: *at,
                width: sessions[*at].width,
            })
            .collect(),
        bundled: Vec::new(),
        bots: cards,
        small_bots: Vec::new(),
    };
    if whole.width(room) + reserve <= room.width {
        return whole;
    }

    let (cards, small): (Vec<Placed>, Vec<usize>) = {
        let mut cards = Vec::new();
        let mut small = Vec::new();
        for (index, bot) in bots.iter().enumerate() {
            if bot.urgent {
                cards.push(Placed {
                    index,
                    width: bot.width,
                });
            } else {
                small.push(index);
            }
        }
        (cards, small)
    };
    let mut fit = Fit {
        bots: cards,
        small_bots: small,
        ..Fit::default()
    };
    let bots_width = fit.bots_width(room);
    let room_for_sessions = if bots_width > 0. {
        room.width - bots_width - room.divider - 2. * room.gap
    } else {
        room.width
    };
    let all = joined(order.iter().map(|at| sessions[*at].width), room.gap);
    if all + reserve <= room_for_sessions {
        fit.sessions = whole.sessions;
        return fit;
    }
    // What does not fit goes into the bundle, which takes its room first.
    let free = room_for_sessions - room.bundle - room.gap;
    let urgent: Vec<usize> = order
        .iter()
        .copied()
        .filter(|at| sessions[*at].urgent)
        .collect();
    let at_full = joined(urgent.iter().map(|at| sessions[*at].width), room.gap);
    let full = at_full <= free;
    let mut used = 0.;
    let mut shown: Vec<Placed> = Vec::new();
    let mut bundled = Vec::new();
    let mut add = |at: usize, width: f32, shown: &mut Vec<Placed>, bundled: &mut Vec<usize>| {
        let needs = if shown.is_empty() {
            width
        } else {
            width + room.gap
        };
        if used + needs <= free {
            used += needs;
            shown.push(Placed { index: at, width });
        } else {
            bundled.push(at);
        }
    };
    for at in &urgent {
        let card = sessions[*at];
        add(
            *at,
            if full { card.width } else { card.least },
            &mut shown,
            &mut bundled,
        );
    }
    for at in order.iter().copied().filter(|at| !sessions[*at].urgent) {
        add(at, sessions[at].width, &mut shown, &mut bundled);
    }
    // The urgent cards made narrower share what is left, up to their
    // widths.
    let mut left = free - used;
    let mut narrowed: Vec<usize> = shown
        .iter()
        .enumerate()
        .filter(|(_, placed)| {
            sessions[placed.index].urgent && placed.width < sessions[placed.index].width
        })
        .map(|(position, _)| position)
        .collect();
    while left > 0.001 && !narrowed.is_empty() {
        let share = left / narrowed.len() as f32;
        narrowed.retain(|position| {
            let placed = &mut shown[*position];
            let more = (sessions[placed.index].width - placed.width).min(share);
            placed.width += more;
            left -= more;
            placed.width < sessions[placed.index].width
        });
    }
    fit.sessions = shown;
    fit.bundled = bundled;
    fit
}

/// Where something on the shelf goes: a card, the bundle, or nowhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Belonging {
    Card,
    Bundle,
    Hidden,
}

/// Where a session or a bot goes: a card if it is of the open workspace
/// (`here`), else into the bundle if it waits for the user or stopped on
/// an error (`urgent`), else nowhere.
pub fn belonging(here: bool, urgent: bool) -> Belonging {
    match (here, urgent) {
        (true, _) => Belonging::Card,
        (false, true) => Belonging::Bundle,
        (false, false) => Belonging::Hidden,
    }
}

/// The repository of a workspace: that of the task it shows, else the
/// innermost of `known` that its `directory` is in.
pub fn workspace_repository(
    task: Option<&Path>,
    directory: Option<&Path>,
    known: &[PathBuf],
) -> Option<PathBuf> {
    if let Some(task) = task {
        return Some(task.to_owned());
    }
    let directory = directory?;
    known
        .iter()
        .filter(|repository| directory.starts_with(repository))
        .max_by_key(|repository| repository.components().count())
        .cloned()
}

/// Whether a bot that looks after `repositories` is of the workspace
/// whose repository is `repository`. A bot whose repositories are not
/// known is of none.
pub fn bot_is_here(repositories: &[PathBuf], repository: Option<&Path>) -> bool {
    repository.is_some_and(|repository| repositories.iter().any(|own| own == repository))
}

/// The word of the button of Needs You at the right end of the shelf,
/// with how many things wait there: none while nothing does, as the
/// button is not there then.
pub fn needs_you_entry(count: usize) -> Option<String> {
    (count > 0).then(|| format!("Needs You {count}"))
}

/// The room left for the cards and the bundle beside the buttons at the
/// right end of the shelf, whose widths are `entries`, each with a `gap`
/// before it. The buttons are never in the bundle, so they take their
/// room first.
pub fn room_beside_entries(width: f32, entries: &[f32], gap: f32) -> f32 {
    let taken: f32 = entries.iter().map(|entry| entry + gap).sum();
    (width - taken).max(0.)
}
