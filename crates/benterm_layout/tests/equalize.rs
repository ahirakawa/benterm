//! Giving the panes of a tab equal sizes again.

use benterm_layout::{Direction, PaneTree, Rect, Size, SplitDirection};

const MIN: Size = Size::new(10, 4);
const TAB: Size = Size::new(90, 40);

#[test]
fn panes_in_a_row_get_the_same_width_however_they_were_split() {
    let mut tree = PaneTree::new(MIN);
    let a = tree.focused();
    let b = tree.split(a, SplitDirection::Right, TAB).unwrap();
    let c = tree.split(b, SplitDirection::Right, TAB).unwrap();
    tree.resize(a, Direction::Right, 20, TAB).unwrap();
    assert_ne!(tree.layout(TAB)[0].1.width, 30);

    tree.equalize();
    assert_eq!(
        tree.layout(TAB),
        vec![
            (a, Rect::new(0, 0, 30, 40)),
            (b, Rect::new(30, 0, 30, 40)),
            (c, Rect::new(60, 0, 30, 40)),
        ]
    );
}

#[test]
fn a_column_beside_a_pane_counts_as_one_in_the_row() {
    let mut tree = PaneTree::new(MIN);
    let a = tree.focused();
    let b = tree.split(a, SplitDirection::Right, TAB).unwrap();
    let c = tree.split(b, SplitDirection::Down, TAB).unwrap();
    tree.resize(a, Direction::Right, -20, TAB).unwrap();
    tree.resize(b, Direction::Down, 10, TAB).unwrap();

    tree.equalize();
    assert_eq!(
        tree.layout(TAB),
        vec![
            (a, Rect::new(0, 0, 45, 40)),
            (b, Rect::new(45, 0, 45, 20)),
            (c, Rect::new(45, 20, 45, 20)),
        ]
    );
}

#[test]
fn a_nested_split_gets_room_for_its_panes_in_the_same_direction() {
    // a above b and c side by side, and d to the right of them all.
    let mut tree = PaneTree::new(MIN);
    let a = tree.focused();
    let d = tree.split(a, SplitDirection::Right, TAB).unwrap();
    let b = tree.split(a, SplitDirection::Down, TAB).unwrap();
    let c = tree.split(b, SplitDirection::Right, TAB).unwrap();

    tree.equalize();
    assert_eq!(
        tree.layout(TAB),
        vec![
            (a, Rect::new(0, 0, 60, 20)),
            (b, Rect::new(0, 20, 30, 20)),
            (c, Rect::new(30, 20, 30, 20)),
            (d, Rect::new(60, 0, 30, 40)),
        ]
    );
}

#[test]
fn equalizing_keeps_the_focus_and_the_zoom() {
    let mut tree = PaneTree::new(MIN);
    let left = tree.focused();
    let right = tree.split(left, SplitDirection::Right, TAB).unwrap();
    tree.resize(left, Direction::Right, 20, TAB).unwrap();
    tree.toggle_zoom();

    tree.equalize();
    assert_eq!(tree.focused(), right);
    assert_eq!(tree.zoomed(), Some(right));
    tree.toggle_zoom();
    assert_eq!(
        tree.layout(TAB),
        vec![
            (left, Rect::new(0, 0, 45, 40)),
            (right, Rect::new(45, 0, 45, 40)),
        ]
    );
}

#[test]
fn a_single_pane_stays_as_it_is() {
    let mut tree = PaneTree::new(MIN);
    let only = tree.focused();
    tree.equalize();
    assert_eq!(tree.layout(TAB), vec![(only, Rect::new(0, 0, 90, 40))]);
}
