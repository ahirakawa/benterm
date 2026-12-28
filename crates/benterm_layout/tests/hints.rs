//! The hints of the empty screens, and which of them the user hid. The
//! hints file keeps them by their names.

use benterm_layout::{HiddenHints, Hint};

#[test]
fn every_hint_has_a_name_it_is_read_back_by() {
    for hint in Hint::ALL {
        assert_eq!(Hint::from_name(hint.name()), Some(hint));
    }
    assert_eq!(Hint::from_name("nothing"), None);
}

#[test]
fn a_hint_is_shown_until_it_is_hidden_and_shown_again() {
    let mut hidden = HiddenHints::default();
    assert!(!hidden.is_hidden(Hint::Bots));
    hidden.hide(Hint::Bots);
    assert!(hidden.is_hidden(Hint::Bots));
    assert!(!hidden.is_hidden(Hint::Issues));
    hidden.show(Hint::Bots);
    assert!(!hidden.is_hidden(Hint::Bots));
}

#[test]
fn the_hidden_hints_are_kept_by_their_names_and_unknown_names_are_passed_over() {
    let hidden = HiddenHints::from_names(["issues", "later-build", "bots"]);
    assert!(hidden.is_hidden(Hint::Bots));
    assert!(hidden.is_hidden(Hint::Issues));
    assert!(!hidden.is_hidden(Hint::Agents));
    assert_eq!(hidden.names(), vec!["bots", "issues"]);
    assert_eq!(hidden.hidden(), vec![Hint::Bots, Hint::Issues]);
}
