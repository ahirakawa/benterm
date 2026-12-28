//! Taking a pane, with its id, out of the tree of one tab and into the
//! tree of another.

use benterm_layout::{LayoutError, PaneTree, Rect, Size, SplitDirection};

const MIN: Size = Size::new(10, 4);
const TAB: Size = Size::new(100, 40);

#[test]
fn a_pane_taken_in_keeps_its_id_and_splits_the_focused_pane() {
    let mut from = PaneTree::new(MIN);
    let moved = from.focused();
    let kept = from.split(moved, SplitDirection::Right, TAB).unwrap();
    let mut to = PaneTree::new(MIN);
    let there = to.focused();

    to.insert(moved, there, SplitDirection::Right, TAB).unwrap();
    from.close(moved, TAB).unwrap();

    assert_eq!(
        to.layout(TAB),
        vec![
            (there, Rect::new(0, 0, 50, 40)),
            (moved, Rect::new(50, 0, 50, 40)),
        ]
    );
    assert_eq!(to.focused(), moved);
    assert_eq!(from.panes(), vec![kept]);
}

#[test]
fn a_tab_too_small_for_the_pane_is_left_as_it_was() {
    let small = Size::new(15, 40);
    let mut to = PaneTree::new(MIN);
    let there = to.focused();
    let moved = PaneTree::new(MIN).focused();

    assert_eq!(
        to.insert(moved, there, SplitDirection::Right, small),
        Err(LayoutError::TooSmall)
    );
    assert_eq!(to.panes(), vec![there]);
    assert_eq!(to.focused(), there);
}

#[test]
fn a_pane_is_taken_in_only_beside_a_pane_of_the_tree() {
    let mut to = PaneTree::new(MIN);
    let elsewhere = PaneTree::new(MIN).focused();
    let moved = PaneTree::new(MIN).focused();

    assert_eq!(
        to.insert(moved, elsewhere, SplitDirection::Right, TAB),
        Err(LayoutError::UnknownPane(elsewhere))
    );
}

#[test]
fn a_new_tab_for_a_pane_has_the_pane_alone_with_its_id() {
    let moved = PaneTree::new(MIN).focused();

    let tree = PaneTree::with_pane(moved, MIN);

    assert_eq!(tree.panes(), vec![moved]);
    assert_eq!(tree.focused(), moved);
    assert_eq!(tree.min_pane(), MIN);
}
