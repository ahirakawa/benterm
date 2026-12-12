//! Moving a pane to a side of another pane of the same tab.

use benterm_layout::{Direction, LayoutError, PaneTree, Rect, Size, SplitDirection};

const MIN: Size = Size::new(10, 4);
const TAB: Size = Size::new(100, 40);

#[test]
fn a_moved_pane_takes_half_of_the_pane_it_was_dropped_on() {
    let mut tree = PaneTree::new(MIN);
    let a = tree.focused();
    let b = tree.split(a, SplitDirection::Right, TAB).unwrap();
    let c = tree.split(b, SplitDirection::Right, TAB).unwrap();

    tree.move_pane(a, c, Direction::Down, TAB).unwrap();
    // b takes the place a left, and c shares its own with a.
    assert_eq!(
        tree.layout(TAB),
        vec![
            (b, Rect::new(0, 0, 50, 40)),
            (c, Rect::new(50, 0, 50, 20)),
            (a, Rect::new(50, 20, 50, 20)),
        ]
    );
}

#[test]
fn a_pane_goes_to_each_side_it_is_dropped_on() {
    for (side, first, rects) in [
        (
            Direction::Left,
            true,
            [Rect::new(50, 0, 25, 40), Rect::new(75, 0, 25, 40)],
        ),
        (
            Direction::Right,
            false,
            [Rect::new(75, 0, 25, 40), Rect::new(50, 0, 25, 40)],
        ),
        (
            Direction::Up,
            true,
            [Rect::new(50, 0, 50, 20), Rect::new(50, 20, 50, 20)],
        ),
        (
            Direction::Down,
            false,
            [Rect::new(50, 20, 50, 20), Rect::new(50, 0, 50, 20)],
        ),
    ] {
        // a on the left, b above c on the right.
        let mut tree = PaneTree::new(MIN);
        let a = tree.focused();
        let b = tree.split(a, SplitDirection::Right, TAB).unwrap();
        let c = tree.split(b, SplitDirection::Down, TAB).unwrap();

        tree.move_pane(b, c, side, TAB).unwrap();
        let layout = tree.layout(TAB);
        assert_eq!(layout[0], (a, Rect::new(0, 0, 50, 40)), "{side:?}");
        let expected = if first {
            vec![(b, rects[0]), (c, rects[1])]
        } else {
            vec![(c, rects[1]), (b, rects[0])]
        };
        assert_eq!(layout[1..], expected[..], "{side:?}");
    }
}

#[test]
fn a_pane_can_go_to_the_other_side_of_its_neighbor() {
    let mut tree = PaneTree::new(MIN);
    let left = tree.focused();
    let right = tree.split(left, SplitDirection::Right, TAB).unwrap();

    tree.move_pane(left, right, Direction::Right, TAB).unwrap();
    assert_eq!(
        tree.layout(TAB),
        vec![
            (right, Rect::new(0, 0, 50, 40)),
            (left, Rect::new(50, 0, 50, 40)),
        ]
    );
}

#[test]
fn the_moved_pane_gets_the_focus_and_the_zoom_ends() {
    let mut tree = PaneTree::new(MIN);
    let left = tree.focused();
    let right = tree.split(left, SplitDirection::Right, TAB).unwrap();
    tree.toggle_zoom();

    tree.move_pane(left, right, Direction::Up, TAB).unwrap();
    assert_eq!(tree.focused(), left);
    assert_eq!(tree.zoomed(), None);
}

#[test]
fn a_pane_dropped_on_itself_stays() {
    let mut tree = PaneTree::new(MIN);
    let left = tree.focused();
    let right = tree.split(left, SplitDirection::Right, TAB).unwrap();
    let before = tree.layout(TAB);

    tree.move_pane(right, right, Direction::Left, TAB).unwrap();
    assert_eq!(tree.layout(TAB), before);
}

#[test]
fn an_unknown_pane_is_refused() {
    let mut tree = PaneTree::new(MIN);
    let left = tree.focused();
    let right = tree.split(left, SplitDirection::Right, TAB).unwrap();
    let other = PaneTree::new(MIN).focused();
    let before = tree.layout(TAB);

    assert_eq!(
        tree.move_pane(other, right, Direction::Left, TAB),
        Err(LayoutError::UnknownPane(other))
    );
    assert_eq!(
        tree.move_pane(left, other, Direction::Left, TAB),
        Err(LayoutError::UnknownPane(other))
    );
    assert_eq!(tree.layout(TAB), before);
}

#[test]
fn a_move_that_leaves_no_room_is_refused() {
    // Two columns of the minimum width, the right one split in two.
    let tab = Size::new(20, 40);
    let mut tree = PaneTree::new(MIN);
    let a = tree.focused();
    let b = tree.split(a, SplitDirection::Right, tab).unwrap();
    let c = tree.split(b, SplitDirection::Down, tab).unwrap();
    let before = tree.layout(tab);

    assert_eq!(
        tree.move_pane(c, a, Direction::Right, tab),
        Err(LayoutError::TooSmall)
    );
    assert_eq!(tree.layout(tab), before);
    assert_eq!(tree.focused(), c);
}
