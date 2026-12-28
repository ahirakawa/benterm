//! The repositories the form of a bot offers: those found, then the
//! bot's own that were not found, each with the other bot that looks
//! after it, if one does.

use std::path::PathBuf;

use benterm_task::{BotRepositoryChoice, bot_repository_choices};

fn path(text: &str) -> PathBuf {
    PathBuf::from(text)
}

fn choice(root: &str, taken_by: Option<&str>) -> BotRepositoryChoice {
    BotRepositoryChoice {
        root: path(root),
        taken_by: taken_by.map(str::to_owned),
    }
}

#[test]
fn the_found_come_first_and_the_own_not_found_after_them() {
    let found = [path("/home/u/one"), path("/home/u/two")];
    let own = [path("/home/u/two"), path("/home/u/elsewhere")];
    assert_eq!(
        bot_repository_choices(&found, &own, &[]),
        [
            choice("/home/u/one", None),
            choice("/home/u/two", None),
            choice("/home/u/elsewhere", None),
        ]
    );
}

#[test]
fn a_repository_another_bot_looks_after_says_which() {
    let found = [path("/home/u/one"), path("/home/u/two")];
    let others = [("watcher".to_owned(), vec![path("/home/u/two")])];
    assert_eq!(
        bot_repository_choices(&found, &[], &others),
        [
            choice("/home/u/one", None),
            choice("/home/u/two", Some("watcher")),
        ]
    );
}

#[test]
fn a_repository_found_twice_is_offered_once() {
    let found = [path("/home/u/one"), path("/home/u/one")];
    assert_eq!(
        bot_repository_choices(&found, &[path("/home/u/one")], &[]),
        [choice("/home/u/one", None)]
    );
}
