//! The character in a bot's record: picked by its name when the bot is
//! made, chosen again by the form, and missing from older records.

use std::fs;
use std::path::PathBuf;

use benterm_characters::Character;
use benterm_task::{BotStore, BotValues, bots_path_beside};

struct Place {
    _dir: tempfile::TempDir,
    session: PathBuf,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let session = dir.path().join("state/session.json");
        Self { _dir: dir, session }
    }

    fn store(&self) -> BotStore {
        BotStore::open(Some(&bots_path_beside(&self.session)))
    }
}

fn values(name: &str, character: Option<&str>) -> BotValues {
    BotValues {
        name: name.to_owned(),
        character: character.map(str::to_owned),
        ..BotValues::default()
    }
}

#[test]
fn a_bot_made_without_a_character_has_the_one_its_name_picks() {
    let place = Place::new();
    let bot = place.store().create(values("keeper", None)).unwrap();
    let picked = Character::of_bot("keeper").name();
    assert_eq!(bot.character.as_deref(), Some(picked));
    let text = fs::read_to_string(bots_path_beside(&place.session)).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["bots"][0]["character"], picked);
}

#[test]
fn a_bot_made_with_a_character_keeps_it_after_a_restart() {
    let place = Place::new();
    place
        .store()
        .create(values("keeper", Some("tofu-kozo")))
        .unwrap();
    let bots = place.store().bots().unwrap();
    assert_eq!(bots[0].character.as_deref(), Some("tofu-kozo"));
}

#[test]
fn the_character_is_chosen_again_and_stays_through_a_new_name() {
    let place = Place::new();
    let store = place.store();
    store.create(values("keeper", Some("tofu-kozo"))).unwrap();
    let changed = store
        .change("keeper", values("keeper", Some("shrimp-ryu")))
        .unwrap();
    assert_eq!(changed.character.as_deref(), Some("shrimp-ryu"));
    let renamed = store.change("keeper", values("watcher", None)).unwrap();
    assert_eq!(renamed.character.as_deref(), Some("shrimp-ryu"));
}

#[test]
fn a_record_without_a_character_is_read_as_it_is() {
    let place = Place::new();
    let file = bots_path_beside(&place.session);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(
        &file,
        r#"{"version":1,"bots":[{"name":"keeper","purpose":"","home":"/home/u/state/bots/keeper"}]}"#,
    )
    .unwrap();
    let bots = place.store().bots().unwrap();
    assert_eq!(bots[0].name, "keeper");
    assert_eq!(bots[0].character, None);
}
