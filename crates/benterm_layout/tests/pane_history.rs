//! The panes the user was in, which Back and Forward go through, by
//! example.

use benterm_layout::{PaneHistory, PaneId, PaneTree, Size};

/// Panes no other pane in the process shares an id with.
fn panes<const N: usize>() -> [PaneId; N] {
    std::array::from_fn(|_| PaneTree::new(Size::new(10, 4)).focused())
}

fn all_open(_: PaneId) -> bool {
    true
}

#[test]
fn back_goes_to_the_pane_before_and_forward_comes_again() {
    let [a, b, c] = panes();
    let mut history = PaneHistory::default();
    for pane in [a, b, c] {
        history.visit(pane, all_open);
    }
    assert_eq!(history.back(all_open), Some(b));
    assert_eq!(history.back(all_open), Some(a));
    assert_eq!(history.forward(all_open), Some(b));
    assert_eq!(history.forward(all_open), Some(c));
}

#[test]
fn nothing_is_before_the_first_pane_or_after_the_last() {
    let [a, b] = panes();
    let mut history = PaneHistory::default();
    assert_eq!(history.back(all_open), None);
    assert_eq!(history.forward(all_open), None);
    history.visit(a, all_open);
    history.visit(b, all_open);
    assert_eq!(history.forward(all_open), None);
    assert_eq!(history.back(all_open), Some(a));
    assert_eq!(history.back(all_open), None);
}

#[test]
fn staying_in_the_same_pane_is_one_visit() {
    let [a, b] = panes();
    let mut history = PaneHistory::default();
    for pane in [a, b, b, b] {
        history.visit(pane, all_open);
    }
    assert_eq!(history.back(all_open), Some(a));
}

#[test]
fn coming_to_the_pane_back_went_to_is_not_a_new_visit() {
    let [a, b, c] = panes();
    let mut history = PaneHistory::default();
    for pane in [a, b, c] {
        history.visit(pane, all_open);
    }
    let back = history.back(all_open).unwrap();
    // The window sees the focus move to the pane Back went to.
    history.visit(back, all_open);
    assert_eq!(history.forward(all_open), Some(c));
}

#[test]
fn going_to_another_pane_after_back_drops_what_was_ahead() {
    let [a, b, c, d] = panes();
    let mut history = PaneHistory::default();
    for pane in [a, b, c] {
        history.visit(pane, all_open);
    }
    history.back(all_open);
    history.visit(d, all_open);
    assert_eq!(history.forward(all_open), None);
    assert_eq!(history.back(all_open), Some(b));
    assert_eq!(history.back(all_open), Some(a));
}

#[test]
fn closed_panes_are_passed_over_both_ways() {
    let [a, b, c, d] = panes();
    let mut history = PaneHistory::default();
    for pane in [a, b, c, d] {
        history.visit(pane, all_open);
    }
    let open = |pane: PaneId| pane != b && pane != c;
    assert_eq!(history.back(open), Some(a));
    assert_eq!(history.forward(open), Some(d));
    assert_eq!(history.forward(open), None);
}

#[test]
fn a_closed_pane_stays_out_of_the_history() {
    let [a, b, c] = panes();
    let mut history = PaneHistory::default();
    for pane in [a, b, c] {
        history.visit(pane, all_open);
    }
    let open = |pane: PaneId| pane != b;
    assert_eq!(history.back(open), Some(a));
    // Were b still listed, Forward would stop at it now that every pane
    // looks open.
    assert_eq!(history.forward(all_open), Some(c));
}

#[test]
fn closing_a_pane_between_two_visits_of_another_leaves_one() {
    let [a, b, c] = panes();
    let mut history = PaneHistory::default();
    for pane in [c, a, b, a] {
        history.visit(pane, all_open);
    }
    // With b closed, a and a meet: Back from a goes to c.
    let open = |pane: PaneId| pane != b;
    assert_eq!(history.back(open), Some(c));
}

#[test]
fn closing_the_pane_back_went_to_drops_what_was_ahead() {
    let [a, b, c, d] = panes();
    let mut history = PaneHistory::default();
    for pane in [a, b, c] {
        history.visit(pane, all_open);
    }
    assert_eq!(history.back(all_open), Some(b));
    // b closes, and the focus goes from it to d, as the grid gives it to
    // a neighbor.
    let open = |pane: PaneId| pane != b;
    history.visit(d, open);
    assert_eq!(history.forward(open), None);
    assert_eq!(history.back(open), Some(a));
}

#[test]
fn closing_the_pane_back_went_to_and_going_to_the_one_before_it_leaves_one_visit() {
    let [a, b, c] = panes();
    let mut history = PaneHistory::default();
    for pane in [a, b, c] {
        history.visit(pane, all_open);
    }
    history.back(all_open);
    let open = |pane: PaneId| pane != b;
    history.visit(a, open);
    assert_eq!(history.back(open), None);
    assert_eq!(history.forward(open), None);
}

#[test]
fn the_oldest_visits_are_forgotten_past_the_limit() {
    let many: [PaneId; PaneHistory::LIMIT + 1] = panes();
    let mut history = PaneHistory::default();
    for pane in many {
        history.visit(pane, all_open);
    }
    let mut reached = Vec::new();
    while let Some(pane) = history.back(all_open) {
        reached.push(pane);
    }
    assert_eq!(reached.len(), PaneHistory::LIMIT - 1);
    assert_eq!(reached.last(), Some(&many[1]));
}

#[test]
fn closed_panes_do_not_count_towards_the_limit() {
    let [first, last] = panes();
    let mut history = PaneHistory::default();
    history.visit(first, all_open);
    // Panes opened and closed one after another, many more than the
    // limit, each visited while it was open.
    let mut closed = Vec::new();
    for _ in 0..PaneHistory::LIMIT * 2 {
        let [pane] = panes();
        history.visit(pane, |p| !closed.contains(&p));
        closed.push(pane);
    }
    let open = |p: PaneId| !closed.contains(&p);
    history.visit(last, open);
    assert_eq!(history.back(open), Some(first));
}

#[test]
fn a_visit_after_back_in_a_full_history_drops_what_was_ahead() {
    let many: [PaneId; PaneHistory::LIMIT] = panes();
    let [new] = panes();
    let mut history = PaneHistory::default();
    for pane in many {
        history.visit(pane, all_open);
    }
    for _ in 0..3 {
        history.back(all_open);
    }
    history.visit(new, all_open);
    assert_eq!(history.forward(all_open), None);
    let mut reached = Vec::new();
    while let Some(pane) = history.back(all_open) {
        reached.push(pane);
    }
    assert_eq!(reached.len(), PaneHistory::LIMIT - 3);
    assert_eq!(reached.first(), Some(&many[PaneHistory::LIMIT - 4]));
    assert_eq!(reached.last(), Some(&many[0]));
}

#[test]
fn a_full_history_with_closed_panes_keeps_the_open_ones() {
    let many: [PaneId; PaneHistory::LIMIT] = panes();
    let mut history = PaneHistory::default();
    for pane in many {
        history.visit(pane, all_open);
    }
    // Every other pane closes. The next visits fill the room they left
    // before any open pane is forgotten.
    let closed: Vec<PaneId> = many.iter().copied().step_by(2).collect();
    let open = |p: PaneId| !closed.contains(&p);
    let more: [PaneId; PaneHistory::LIMIT / 2] = panes();
    for pane in more {
        history.visit(pane, open);
    }
    let mut reached = Vec::new();
    while let Some(pane) = history.back(open) {
        reached.push(pane);
    }
    assert_eq!(reached.len(), PaneHistory::LIMIT - 1);
    assert_eq!(reached.last(), Some(&many[1]));
    assert!(reached.iter().all(|pane| open(*pane)));
}
