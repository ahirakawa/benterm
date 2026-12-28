//! How many bytes of pictures all the panes may hold at once, and whose
//! pictures go to make room.

use benterm_terminal::PictureBudget;

#[test]
fn pictures_within_the_limit_are_all_kept() {
    let mut budget = PictureBudget::new(100);
    budget.frame_drawn();
    assert_eq!(budget.draw(1, 1, 40), Some(Vec::new()));
    assert_eq!(budget.draw(2, 1, 60), Some(Vec::new()));
    assert_eq!(budget.bytes(), 100);
    // Drawing a kept picture again costs nothing more.
    budget.frame_drawn();
    assert_eq!(budget.draw(1, 1, 40), Some(Vec::new()));
    assert_eq!(budget.bytes(), 100);
}

#[test]
fn beyond_the_limit_the_pictures_of_panes_not_on_view_go_first() {
    let mut budget = PictureBudget::new(100);
    budget.frame_drawn();
    budget.draw(1, 1, 30);
    budget.draw(2, 1, 30);
    budget.draw(3, 1, 30);
    // Pane 2 is drawn in the next frames; panes 1 and 3 are not.
    budget.frame_drawn();
    budget.draw(2, 1, 30);
    budget.frame_drawn();
    budget.draw(2, 1, 30);
    budget.draw(3, 1, 30);
    budget.frame_drawn();
    budget.draw(2, 1, 30);

    // Pane 1 was drawn the longest ago, so its picture goes first.
    assert_eq!(budget.draw(2, 2, 20), Some(vec![(1, 1)]));
    assert_eq!(budget.draw(2, 3, 30), Some(vec![(3, 1)]));
    assert_eq!(budget.bytes(), 80);
}

#[test]
fn a_picture_drawn_in_this_frame_is_never_dropped_for_another() {
    let mut budget = PictureBudget::new(100);
    budget.frame_drawn();
    budget.draw(1, 1, 60);
    budget.frame_drawn();
    budget.draw(1, 1, 60);
    budget.draw(2, 1, 30);
    // Both are on view: the new picture is not drawn, and nothing goes.
    assert_eq!(budget.draw(2, 2, 20), None);
    assert_eq!(budget.bytes(), 90);
    // Neither is a picture larger than the whole limit.
    assert_eq!(budget.draw(3, 1, 101), None);
}

#[test]
fn forgotten_pictures_give_their_bytes_back() {
    let mut budget = PictureBudget::new(100);
    budget.frame_drawn();
    budget.draw(1, 1, 40);
    budget.draw(1, 2, 40);
    budget.draw(2, 1, 20);
    budget.forget(1, 1);
    assert_eq!(budget.bytes(), 60);
    assert_eq!(budget.forget_owner(1), vec![2]);
    assert_eq!(budget.bytes(), 20);
}
