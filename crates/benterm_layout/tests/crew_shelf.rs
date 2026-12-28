//! Which cards of the sessions and bots the shelf under the title bar
//! has room for, and which go into the bundle. The shelf is one row: what
//! waits for the user and what stopped on an error is always on it, with
//! its state said whole.

use benterm_layout::crew_shelf::{Card, Fit, Room, fit, small_bots_width};

/// The widths the window gives, in points: a card of a session with its
/// whole title, and the least that keeps its state whole.
const SESSION: f32 = 196.;
const SESSION_LEAST: f32 = 120.;
const URGENT: f32 = 240.;
const URGENT_LEAST: f32 = 126.;
const BOT: f32 = 130.;
const BOT_LEAST: f32 = 90.;

/// The room right of the sidebar, inside the shelf's padding, in a window
/// 1400 and 1100 wide with the sidebar open.
const WIDE: f32 = 1400. - 241. - 8. - 16.;
const NARROW: f32 = 1100. - 241. - 8. - 16.;

fn room(width: f32) -> Room {
    Room {
        width,
        gap: 8.,
        bundle: 96.,
        divider: 2.,
        small_bot: 24.,
        small_gap: 4.,
    }
}

fn session(here: bool) -> Card {
    Card {
        width: SESSION,
        least: SESSION_LEAST,
        urgent: false,
        here,
    }
}

fn urgent() -> Card {
    Card {
        width: URGENT,
        least: URGENT_LEAST,
        urgent: true,
        here: false,
    }
}

fn bot(urgent: bool) -> Card {
    Card {
        width: BOT,
        least: BOT_LEAST,
        urgent,
        here: false,
    }
}

fn shown(fit: &Fit) -> Vec<usize> {
    fit.sessions.iter().map(|placed| placed.index).collect()
}

fn bot_cards(fit: &Fit) -> Vec<usize> {
    fit.bots.iter().map(|placed| placed.index).collect()
}

#[test]
fn with_room_for_all_every_card_is_on_the_shelf_at_its_width() {
    let sessions = [session(true), urgent(), session(false)];
    let fit = fit(&sessions, &[bot(false), bot(false)], &room(WIDE));
    assert_eq!(shown(&fit), [1, 0, 2]);
    assert!(fit.bundled.is_empty());
    assert_eq!(bot_cards(&fit), [0, 1]);
    assert!(fit.small_bots.is_empty());
    let widths: Vec<f32> = fit.sessions.iter().map(|placed| placed.width).collect();
    assert_eq!(widths, [URGENT, SESSION, SESSION]);
    assert!(fit.width(&room(WIDE)) <= WIDE);
}

#[test]
fn what_needs_the_user_comes_first_then_the_selected_workspace() {
    let sessions = [session(false), session(true), urgent(), session(true)];
    let fit = fit(&sessions, &[], &room(WIDE));
    assert_eq!(shown(&fit), [2, 1, 3, 0]);
}

#[test]
fn the_cards_that_do_not_fit_go_into_the_bundle_and_the_urgent_ones_stay() {
    let mut sessions: Vec<Card> = (0..12).map(|_| session(false)).collect();
    sessions.push(urgent());
    let fit = fit(&sessions, &[], &room(NARROW));
    assert_eq!(fit.sessions[0].index, 12, "the urgent card is on the shelf");
    assert!(!fit.bundled.contains(&12));
    assert_eq!(fit.sessions.len() + fit.bundled.len(), 13);
    assert!(!fit.bundled.is_empty());
    assert!(fit.width(&room(NARROW)) <= NARROW);
}

#[test]
fn on_a_crowded_day_the_shelf_is_one_row_and_hides_no_wait_or_error() {
    // 10 workspaces, 50 sessions, 8 bots: three sessions wait for the
    // user and two stopped on an error, scattered through the panes, and
    // a bot stopped on an error.
    let urgent_at = [3, 17, 25, 38, 49];
    let sessions: Vec<Card> = (0..50)
        .map(|at| {
            if urgent_at.contains(&at) {
                urgent()
            } else {
                session(at % 10 == 0)
            }
        })
        .collect();
    let bots: Vec<Card> = (0..8).map(|at| bot(at == 5)).collect();
    let fit = fit(&sessions, &bots, &room(WIDE));
    for at in urgent_at {
        assert!(shown(&fit).contains(&at), "session {at} is on the shelf");
    }
    assert_eq!(fit.sessions.len() + fit.bundled.len(), 50);
    assert_eq!(bot_cards(&fit), [5]);
    assert_eq!(fit.small_bots, [0, 1, 2, 3, 4, 6, 7]);
    assert!(fit.width(&room(WIDE)) <= WIDE, "{}", fit.width(&room(WIDE)));
    for placed in &fit.sessions {
        assert!(placed.width >= sessions[placed.index].least);
    }
}

#[test]
fn in_a_narrow_window_an_urgent_card_is_narrower_but_keeps_its_state_whole() {
    let sessions = [urgent(), urgent(), urgent(), urgent(), session(true)];
    let fit = fit(&sessions, &[bot(false)], &room(NARROW));
    assert_eq!(&shown(&fit)[..4], [0, 1, 2, 3]);
    for placed in &fit.sessions {
        assert!(placed.width >= URGENT_LEAST, "{placed:?}");
        assert!(placed.width < URGENT, "{placed:?}");
    }
    assert!(fit.width(&room(NARROW)) <= NARROW);
}

#[test]
fn an_urgent_card_takes_the_room_left_up_to_its_width() {
    // Three urgent cards at their least leave room that no other card
    // fits in, which they share.
    let sessions = [urgent(), urgent(), urgent(), session(false)];
    let width = 3. * URGENT_LEAST + 2. * 8. + 8. + 96. + 60.;
    let fit = fit(&sessions, &[], &room(width));
    assert_eq!(shown(&fit), [0, 1, 2]);
    assert_eq!(fit.bundled, [3]);
    for placed in &fit.sessions {
        assert_eq!(placed.width, URGENT_LEAST + 20.);
    }
    assert_eq!(fit.width(&room(width)), width);
}

#[test]
fn when_not_even_the_urgent_cards_fit_the_last_go_into_the_bundle() {
    let sessions: Vec<Card> = (0..8).map(|_| urgent()).collect();
    let fit = fit(&sessions, &[], &room(NARROW));
    assert_eq!(fit.sessions[0].index, 0);
    assert!(!fit.bundled.is_empty());
    assert_eq!(fit.sessions.len() + fit.bundled.len(), 8);
    assert!(fit.width(&room(NARROW)) <= NARROW);
}

#[test]
fn bots_are_drawn_small_only_when_the_sessions_need_the_room() {
    let bots: Vec<Card> = (0..3).map(|_| bot(false)).collect();
    let few = fit(&[session(true)], &bots, &room(NARROW));
    assert_eq!(bot_cards(&few), [0, 1, 2]);
    assert!(few.small_bots.is_empty());

    let many: Vec<Card> = (0..20).map(|_| session(true)).collect();
    let crowded = fit(&many, &bots, &room(NARROW));
    assert!(crowded.bots.is_empty());
    assert_eq!(crowded.small_bots, [0, 1, 2]);
}

#[test]
fn small_bots_stand_in_columns_of_two() {
    let room = room(WIDE);
    assert_eq!(small_bots_width(0, &room), 0.);
    assert_eq!(small_bots_width(1, &room), 24.);
    assert_eq!(small_bots_width(2, &room), 24.);
    assert_eq!(small_bots_width(3, &room), 52.);
    assert_eq!(small_bots_width(8, &room), 4. * 24. + 3. * 4.);
}

#[test]
fn an_empty_shelf_takes_no_width() {
    let fit = fit(&[], &[], &room(WIDE));
    assert_eq!(fit.width(&room(WIDE)), 0.);
}

mod belonging_to_the_open_workspace {
    use std::path::{Path, PathBuf};

    use benterm_layout::crew_shelf::{
        Belonging, belonging, bot_is_here, fit_with_bundle, workspace_repository,
    };

    use super::{room, session};

    #[test]
    fn what_is_of_the_open_workspace_has_a_card() {
        assert_eq!(belonging(true, false), Belonging::Card);
        assert_eq!(belonging(true, true), Belonging::Card);
    }

    #[test]
    fn of_the_rest_only_what_waits_or_failed_is_in_the_bundle() {
        assert_eq!(belonging(false, true), Belonging::Bundle);
        assert_eq!(belonging(false, false), Belonging::Hidden);
    }

    #[test]
    fn a_workspace_is_of_the_repository_of_its_task_or_where_it_is() {
        let known = vec![
            PathBuf::from("/home/u/src"),
            PathBuf::from("/home/u/src/app"),
        ];
        assert_eq!(
            workspace_repository(Some(Path::new("/home/u/other")), None, &known),
            Some(PathBuf::from("/home/u/other"))
        );
        assert_eq!(
            workspace_repository(None, Some(Path::new("/home/u/src/app/crates")), &known),
            Some(PathBuf::from("/home/u/src/app"))
        );
        assert_eq!(
            workspace_repository(None, Some(Path::new("/home/me/elsewhere")), &known),
            None
        );
        assert_eq!(workspace_repository(None, None, &known), None);
    }

    #[test]
    fn a_bot_is_here_only_when_it_looks_after_the_repository_of_the_workspace() {
        let app = PathBuf::from("/home/u/src/app");
        assert!(bot_is_here(std::slice::from_ref(&app), Some(&app)));
        assert!(!bot_is_here(
            &[PathBuf::from("/home/u/src/web")],
            Some(&app)
        ));
        assert!(!bot_is_here(&[], Some(&app)));
        assert!(!bot_is_here(&[app], None));
    }

    #[test]
    fn room_is_kept_for_the_bundle_of_what_is_elsewhere() {
        let sessions = [session(true), session(true)];
        let width = 2. * super::SESSION + 8.;
        let fit = fit_with_bundle(&sessions, &[], &room(width), false);
        assert_eq!(fit.sessions.len(), 2);
        let kept = fit_with_bundle(&sessions, &[], &room(width), true);
        assert_eq!(kept.sessions.len(), 1, "{kept:?}");
        assert_eq!(kept.bundled, vec![1]);
    }
}

/// The buttons at the right end of the shelf, + Bot always and Needs You
/// while something waits there, take their room before the cards: what
/// does not fit beside them goes into the bundle, not under them.
mod entries {
    use benterm_layout::crew_shelf::{Card, fit, needs_you_entry, room_beside_entries};

    #[test]
    fn needs_you_has_a_button_only_while_something_waits_there() {
        assert_eq!(needs_you_entry(0), None);
        assert_eq!(needs_you_entry(1).as_deref(), Some("Needs You 1"));
        assert_eq!(needs_you_entry(2).as_deref(), Some("Needs You 2"));
    }

    #[test]
    fn the_buttons_take_their_widths_and_a_gap_each_from_the_room() {
        assert_eq!(room_beside_entries(800., &[60.], 8.), 800. - 60. - 8.);
        assert_eq!(
            room_beside_entries(800., &[60., 96.], 8.),
            800. - 60. - 96. - 16.
        );
        assert_eq!(room_beside_entries(50., &[60.], 8.), 0.);
    }

    #[test]
    fn the_cards_beside_the_buttons_never_reach_them() {
        let width = super::NARROW;
        let entries = [62., 104.];
        let room = super::room(room_beside_entries(width, &entries, 8.));
        let sessions: Vec<Card> = (0..6).map(|_| super::session(true)).collect();
        let fit = fit(&sessions, &[super::bot(false)], &room);
        assert!(!fit.bundled.is_empty(), "{fit:?}");
        let used = fit.width(&room) + entries.iter().map(|w| w + 8.).sum::<f32>();
        assert!(used <= width, "{used} in {width}");
    }
}
