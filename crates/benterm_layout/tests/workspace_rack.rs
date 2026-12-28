//! The rack on the left with a disc for each workspace: which discs
//! turn, what they say, and how big they are drawn so that ten of them
//! fit the height of a window.

use std::f32::consts::TAU;
use std::time::Duration;

use benterm_layout::titlebar::top_space;
use benterm_layout::workspace_rack::{
    CONTROLS_HEIGHT, Disc, Look, PERIOD, Paint, Shape, Size, Slot, angle, bundle_label, fit,
    rack_height, record_shapes, shown,
};
use benterm_layout::workspace_rack::{home, is_within, shown_without_children};

/// The height the discs have in a window 900 high: under the row of
/// the traffic lights and the row of the rack's buttons.
fn room(window: f32) -> f32 {
    window - top_space(false) - CONTROLS_HEIGHT
}

fn long_named_waiting() -> Slot {
    Slot {
        name_lines: 2,
        word: true,
    }
}

#[test]
fn a_disc_turns_only_while_a_session_of_its_workspace_is_at_work() {
    assert!(Disc::Playing.spins(true));
    for disc in [Disc::Still, Disc::Waiting, Disc::Error] {
        assert!(!disc.spins(true), "{disc:?}");
    }
}

#[test]
fn with_motion_off_no_disc_turns() {
    for disc in [Disc::Still, Disc::Playing, Disc::Waiting, Disc::Error] {
        assert!(!disc.spins(false), "{disc:?}");
    }
}

#[test]
fn a_disc_that_waits_or_failed_says_so_in_a_word() {
    assert_eq!(Disc::Waiting.word(), Some("Waiting"));
    assert_eq!(Disc::Error.word(), Some("Error"));
    assert_eq!(Disc::Playing.word(), None);
    assert_eq!(Disc::Still.word(), None);
}

#[test]
fn the_label_goes_round_once_a_period() {
    assert_eq!(angle(Duration::ZERO), 0.);
    let quarter = angle(PERIOD / 4);
    assert!((quarter - TAU / 4.).abs() < 1e-3, "{quarter}");
    let again = angle(PERIOD + PERIOD / 4);
    assert!((again - quarter).abs() < 1e-3, "{again}");
}

#[test]
fn a_few_workspaces_have_discs_of_the_full_size() {
    let slots = [Slot::default(); 4];
    let fit = fit(&slots, room(900.));
    assert_eq!(fit.size, Size::Normal);
    assert!(!fit.scrolls);
}

#[test]
fn ten_workspaces_fit_a_window_900_high_even_with_long_names_and_words() {
    let slots = [long_named_waiting(); 10];
    let fit = fit(&slots, room(900.));
    assert!(!fit.scrolls);
    assert!(
        rack_height(&slots, fit.size) <= room(900.),
        "{} > {}",
        rack_height(&slots, fit.size),
        room(900.)
    );
}

#[test]
fn ten_workspaces_with_short_names_keep_the_full_size() {
    let slots = [Slot::default(); 10];
    assert_eq!(fit(&slots, room(900.)).size, Size::Normal);
}

#[test]
fn more_workspaces_than_fit_make_the_rack_scroll_at_the_small_size() {
    let slots = [long_named_waiting(); 30];
    let fit = fit(&slots, room(900.));
    assert_eq!(fit.size, Size::Compact);
    assert!(fit.scrolls);
}

#[test]
fn a_name_takes_at_most_two_lines() {
    let two = Slot {
        name_lines: 2,
        word: false,
    };
    let five = Slot {
        name_lines: 5,
        word: false,
    };
    assert_eq!(two.height(Size::Normal), five.height(Size::Normal));
    assert!(two.height(Size::Normal) > Slot::default().height(Size::Normal));
}

#[test]
fn a_word_makes_the_slot_higher() {
    let word = Slot {
        name_lines: 1,
        word: true,
    };
    for size in [Size::Normal, Size::Compact] {
        assert!(word.height(size) > Slot::default().height(size));
    }
    assert!(Slot::default().height(Size::Compact) < Slot::default().height(Size::Normal));
}

#[test]
fn of_thirteen_workspaces_the_open_one_and_two_at_work_have_discs_and_the_rest_a_bundle() {
    let mut discs = [Disc::Still; 13];
    discs[4] = Disc::Playing;
    discs[9] = Disc::Playing;
    let shown = shown(&discs, Some(0));
    assert_eq!(shown.discs, vec![0, 4, 9]);
    assert_eq!(
        shown.bundled,
        vec![1, 2, 3, 5, 6, 7, 8, 10, 11, 12],
        "the rest, in the order of the workspaces"
    );
    assert_eq!(bundle_label(shown.bundled.len()), "ほか 10");
}

#[test]
fn a_workspace_in_the_bundle_that_waits_or_failed_gets_its_disc_back() {
    let mut discs = [Disc::Still; 13];
    discs[4] = Disc::Playing;
    discs[9] = Disc::Playing;
    discs[2] = Disc::Waiting;
    discs[11] = Disc::Error;
    let shown = shown(&discs, Some(6));
    assert_eq!(shown.discs, vec![2, 4, 6, 9, 11]);
    assert!(!shown.bundled.contains(&2));
    assert!(!shown.bundled.contains(&11));
    assert_eq!(shown.bundled.len(), 8);
}

#[test]
fn with_every_workspace_on_the_rack_there_is_no_bundle() {
    let discs = [Disc::Playing, Disc::Still, Disc::Waiting, Disc::Error];
    let shown = shown(&discs, Some(1));
    assert_eq!(shown.discs, vec![0, 1, 2, 3]);
    assert!(shown.bundled.is_empty());
}

#[test]
fn the_open_workspace_has_a_disc_even_when_nothing_goes_on_in_it() {
    let shown = shown(&[Disc::Still; 3], Some(2));
    assert_eq!(shown.discs, vec![2]);
    assert_eq!(shown.bundled, vec![0, 1]);
}

fn look(disc: Disc) -> Look {
    Look {
        disc,
        spins: false,
        selected: false,
        cursor: false,
    }
}

fn paints(shapes: &[Shape]) -> Vec<Paint> {
    shapes.iter().map(|shape| shape.paint()).collect()
}

#[test]
fn a_still_record_has_no_arm_and_no_mark() {
    for disc in [Disc::Still, Disc::Playing, Disc::Waiting, Disc::Error] {
        let shapes = record_shapes(Size::Normal, look(disc), 1.);
        assert!(
            !shapes
                .iter()
                .any(|shape| matches!(shape, Shape::Line { .. })),
            "{disc:?}: {shapes:?}"
        );
    }
    let turning = Look {
        spins: true,
        ..look(Disc::Playing)
    };
    let shapes = record_shapes(Size::Normal, turning, 1.);
    assert!(paints(&shapes).contains(&Paint::Mark));
}

#[test]
fn the_record_has_a_rim_grooves_and_a_label_of_four_tenths_of_it() {
    for size in [Size::Normal, Size::Compact] {
        let shapes = record_shapes(size, look(Disc::Still), 0.);
        let record = shapes
            .iter()
            .find_map(|shape| match shape {
                Shape::Disc {
                    radius,
                    paint: Paint::Record,
                } => Some(*radius),
                _ => None,
            })
            .expect("the record");
        let label = shapes
            .iter()
            .find_map(|shape| match shape {
                Shape::Disc {
                    radius,
                    paint: Paint::Label,
                } => Some(*radius),
                _ => None,
            })
            .expect("the label");
        assert!((label / record - 0.4).abs() < 0.03, "{label} of {record}");
        let grooves = paints(&shapes)
            .iter()
            .filter(|paint| **paint == Paint::Groove)
            .count();
        assert!((2..=3).contains(&grooves), "{grooves}");
        assert!(paints(&shapes).contains(&Paint::Rim));
        // Everything is inside the box of the record.
        for shape in &shapes {
            assert!(shape.reach() <= size.disc() / 2. + 0.01, "{shape:?}");
        }
    }
}

#[test]
fn the_selected_record_has_a_ring_outside_it_and_a_state_its_color() {
    let shapes = record_shapes(Size::Normal, look(Disc::Still), 0.);
    assert!(!paints(&shapes).contains(&Paint::Selected));
    assert!(!paints(&shapes).contains(&Paint::State));
    let selected = Look {
        selected: true,
        ..look(Disc::Waiting)
    };
    let shapes = record_shapes(Size::Normal, selected, 0.);
    assert!(paints(&shapes).contains(&Paint::Selected));
    assert!(paints(&shapes).contains(&Paint::State));
    let ring = shapes
        .iter()
        .find(|shape| shape.paint() == Paint::Selected)
        .unwrap()
        .reach();
    let state = shapes
        .iter()
        .find(|shape| shape.paint() == Paint::State)
        .unwrap()
        .reach();
    assert!(ring > state, "{ring} {state}");
    // At work, the record says so by the color of its ring, as it does
    // not turn.
    let playing = record_shapes(Size::Normal, look(Disc::Playing), 0.);
    assert!(paints(&playing).contains(&Paint::State));
}

#[test]
fn the_children_of_panes_are_left_out_of_the_rack_and_its_bundle() {
    use Disc::{Playing, Still, Waiting};
    // 1 and 2 are children of a pane of 0, 3 of a pane of 1, and 4 is
    // nobody's.
    let parents = [None, Some(0), Some(0), Some(1), None];
    let discs = [Still, Playing, Waiting, Playing, Still];
    let shown = shown_without_children(&discs, &parents, Some(0));
    assert_eq!(shown.discs, [0]);
    assert_eq!(shown.bundled, [4]);
    // With a child open, its home stands for it.
    let shown = shown_without_children(&discs, &parents, Some(3));
    assert_eq!(shown.discs, [0]);
    assert_eq!(home(&parents, 3), 0);
    assert!(is_within(&parents, 3, 0));
    assert!(is_within(&parents, 3, 1));
    assert!(!is_within(&parents, 3, 2));
    assert!(!is_within(&parents, 0, 1));
}

#[test]
fn a_ring_of_parents_leaves_each_workspace_of_it_on_the_rack() {
    let parents = [Some(1), Some(0), None];
    assert_eq!(home(&parents, 0), 0);
    assert_eq!(home(&parents, 1), 1);
    assert!(!is_within(&parents, 0, 2));
    let shown = shown_without_children(&[Disc::Still; 3], &parents, Some(0));
    assert_eq!(shown.discs, [0]);
    assert_eq!(shown.bundled, [1, 2]);
}
