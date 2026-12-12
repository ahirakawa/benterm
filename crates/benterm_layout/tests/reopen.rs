//! Putting a closed pane back where it was, and the list of what was
//! closed.

use std::time::{Duration, Instant};

use benterm_layout::{ClosedList, LayoutError, PaneTree, Rect, Size, SplitDirection};

const MIN: Size = Size::new(10, 4);
const TAB: Size = Size::new(100, 40);

/// The rectangles of a layout, without the ids.
fn rects(tree: &PaneTree) -> Vec<Rect> {
    tree.layout(TAB).into_iter().map(|(_, rect)| rect).collect()
}

#[test]
fn a_reopened_pane_takes_the_place_and_the_size_it_had() {
    let mut tree = PaneTree::new(MIN);
    let left = tree.focused();
    let right = tree.split(left, SplitDirection::Right, TAB).unwrap();
    tree.resize(left, benterm_layout::Direction::Right, -20, TAB)
        .unwrap();
    let before = rects(&tree);

    let place = tree.close_with_place(right, TAB).unwrap();
    let new = tree.reopen(&place, TAB).unwrap();

    assert_ne!(new, right);
    assert_eq!(tree.panes(), vec![left, new]);
    assert_eq!(rects(&tree), before);
    assert_eq!(tree.focused(), new);
}

#[test]
fn a_pane_that_was_the_first_side_comes_back_on_that_side() {
    let mut tree = PaneTree::new(MIN);
    let top = tree.focused();
    let bottom = tree.split(top, SplitDirection::Down, TAB).unwrap();
    let before = rects(&tree);

    let place = tree.close_with_place(top, TAB).unwrap();
    let new = tree.reopen(&place, TAB).unwrap();

    assert_eq!(tree.panes(), vec![new, bottom]);
    assert_eq!(rects(&tree), before);
}

#[test]
fn a_pane_inside_nested_splits_comes_back_and_the_others_keep_their_place() {
    let mut tree = PaneTree::new(MIN);
    let left = tree.focused();
    let top = tree.split(left, SplitDirection::Right, TAB).unwrap();
    let bottom = tree.split(top, SplitDirection::Down, TAB).unwrap();
    let middle = tree.split(top, SplitDirection::Right, TAB).unwrap();
    let before = rects(&tree);

    let place = tree.close_with_place(middle, TAB).unwrap();
    let new = tree.reopen(&place, TAB).unwrap();

    assert_eq!(tree.panes(), vec![left, top, new, bottom]);
    assert_eq!(rects(&tree), before);
}

#[test]
fn a_pane_comes_back_beside_its_side_after_that_side_was_split() {
    let mut tree = PaneTree::new(MIN);
    let left = tree.focused();
    let right = tree.split(left, SplitDirection::Right, TAB).unwrap();
    let place = tree.close_with_place(right, TAB).unwrap();
    let lower = tree.split(left, SplitDirection::Down, TAB).unwrap();

    let new = tree.reopen(&place, TAB).unwrap();

    // (left over lower) | new
    assert_eq!(tree.panes(), vec![left, lower, new]);
    assert_eq!(
        tree.layout(TAB),
        vec![
            (left, Rect::new(0, 0, 50, 20)),
            (lower, Rect::new(0, 20, 50, 20)),
            (new, Rect::new(50, 0, 50, 40)),
        ]
    );
}

#[test]
fn a_pane_whose_side_is_gone_comes_back_beside_the_focused_pane() {
    let mut tree = PaneTree::new(MIN);
    let a = tree.focused();
    let b = tree.split(a, SplitDirection::Right, TAB).unwrap();
    let c = tree.split(b, SplitDirection::Down, TAB).unwrap();
    // a | (b over c); c's side is b.
    let place = tree.close_with_place(c, TAB).unwrap();
    tree.close(b, TAB).unwrap();

    let new = tree.reopen(&place, TAB).unwrap();

    assert_eq!(tree.panes(), vec![a, new]);
    assert_eq!(
        tree.layout(TAB),
        vec![
            (a, Rect::new(0, 0, 100, 20)),
            (new, Rect::new(0, 20, 100, 20)),
        ]
    );
}

#[test]
fn a_pane_that_does_not_fit_is_not_reopened_and_the_tree_stays() {
    let mut tree = PaneTree::new(MIN);
    let left = tree.focused();
    let right = tree.split(left, SplitDirection::Right, TAB).unwrap();
    let place = tree.close_with_place(right, TAB).unwrap();
    let narrow = Size::new(15, 40);

    assert_eq!(tree.reopen(&place, narrow), Err(LayoutError::TooSmall));
    assert_eq!(tree.panes(), vec![left]);
}

#[test]
fn a_place_follows_its_side_when_the_side_comes_back_under_a_new_id() {
    let mut tree = PaneTree::new(MIN);
    let a = tree.focused();
    let b = tree.split(a, SplitDirection::Right, TAB).unwrap();
    let c = tree.split(b, SplitDirection::Down, TAB).unwrap();
    let before = rects(&tree);
    // Closes c, then b; b comes back first, under a new id.
    let mut place_of_c = tree.close_with_place(c, TAB).unwrap();
    let place_of_b = tree.close_with_place(b, TAB).unwrap();
    let new_b = tree.reopen(&place_of_b, TAB).unwrap();
    place_of_c.rename(&[(b, new_b)]);

    let new_c = tree.reopen(&place_of_c, TAB).unwrap();

    assert_eq!(tree.panes(), vec![a, new_b, new_c]);
    assert_eq!(rects(&tree), before);
}

#[test]
fn the_list_gives_back_the_last_closed_first() {
    let now = Instant::now();
    let mut list = ClosedList::new(10, Duration::from_secs(60));
    list.push(now, "a");
    list.push(now, "b");

    assert_eq!(list.pop(now), Some("b"));
    assert_eq!(list.pop(now), Some("a"));
    assert_eq!(list.pop(now), None);
}

#[test]
fn the_list_drops_the_oldest_past_its_limit() {
    let now = Instant::now();
    let mut list = ClosedList::new(2, Duration::from_secs(60));
    list.push(now, 1);
    list.push(now, 2);
    list.push(now, 3);

    assert_eq!(list.len(), 2);
    assert_eq!(list.pop(now), Some(3));
    assert_eq!(list.pop(now), Some(2));
    assert_eq!(list.pop(now), None);
}

#[test]
fn the_list_drops_what_was_closed_too_long_ago() {
    let start = Instant::now();
    let mut list = ClosedList::new(10, Duration::from_secs(60));
    list.push(start, "old");
    list.push(start + Duration::from_secs(30), "new");

    let later = start + Duration::from_secs(61);
    assert_eq!(list.pop(later), Some("new"));
    assert_eq!(list.pop(later), None);
}

#[test]
fn the_list_lets_its_entries_be_changed() {
    let now = Instant::now();
    let mut list = ClosedList::new(10, Duration::from_secs(60));
    list.push(now, 1);
    list.push(now, 2);
    list.iter_mut().for_each(|item| *item *= 10);

    assert_eq!(list.pop(now), Some(20));
    assert_eq!(list.pop(now), Some(10));
}

#[test]
fn an_entry_is_dropped_when_its_time_is_up_to_the_instant() {
    let start = Instant::now();
    let keep_for = Duration::from_secs(60);
    let mut list = ClosedList::new(10, keep_for);
    list.push(start, "a");

    list.forget_expired(start + keep_for - Duration::from_nanos(1));
    assert_eq!(list.len(), 1);
    assert_eq!(list.expires_at(), Some(start + keep_for));
    list.forget_expired(start + keep_for);
    assert_eq!(list.len(), 0);
    assert_eq!(list.expires_at(), None);
}

#[test]
fn the_list_drops_the_entries_it_is_told_to() {
    let now = Instant::now();
    let mut list = ClosedList::new(10, Duration::from_secs(60));
    for item in 1..=4 {
        list.push(now, item);
    }
    list.retain(|item| item % 2 == 0);

    assert_eq!(list.pop(now), Some(4));
    assert_eq!(list.pop(now), Some(2));
    assert_eq!(list.pop(now), None);
}
