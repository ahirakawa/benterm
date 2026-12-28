//! The records of the bots: kept beside the session file as the tasks
//! are, each with a home folder that holds its memory file and nothing
//! else, and still there after a restart.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use benterm_task::{
    BOT_MEMORY_FILE, BotError, BotStore, BotValues, MemoryOnDelete, bot_homes_beside,
    bots_path_beside,
};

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

    fn file(&self) -> PathBuf {
        bots_path_beside(&self.session)
    }

    fn home(&self, name: &str) -> PathBuf {
        bot_homes_beside(&self.session).join(name)
    }
}

fn values(name: &str) -> BotValues {
    BotValues {
        name: name.to_owned(),
        role: None,
        repositories: Vec::new(),
        purpose: String::new(),
        character: None,
        lifted: Vec::new(),
        look_around: Default::default(),
        schedule: Default::default(),
    }
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn the_files_are_beside_the_session_and_the_memory_is_named_once() {
    let session = Path::new("/home/u/state/session.json");
    assert_eq!(
        bots_path_beside(session),
        Path::new("/home/u/state/bots.json")
    );
    assert_eq!(bot_homes_beside(session), Path::new("/home/u/state/bots"));
    assert_eq!(BOT_MEMORY_FILE, "MEMORY.md");
}

#[test]
fn a_bot_is_still_there_after_a_restart_with_all_it_holds() {
    let place = Place::new();
    let store = place.store();
    assert_eq!(store.bots().unwrap(), []);
    let made = store
        .create(BotValues {
            name: "keeper".to_owned(),
            role: Some("reviewer".to_owned()),
            repositories: vec![PathBuf::from("/home/u/src/benterm")],
            purpose: "Issue を読んで、直し方を考える。".to_owned(),
            character: None,
            lifted: Vec::new(),
            look_around: Default::default(),
            schedule: Default::default(),
        })
        .unwrap();
    assert_eq!(made.name, "keeper");
    assert_eq!(made.home, place.home("keeper"));
    assert_eq!(made.memory_path(), place.home("keeper").join("MEMORY.md"));
    drop(store);

    let again = place.store();
    let bots = again.bots().unwrap();
    assert_eq!(bots, [made]);
    let bot = &bots[0];
    assert_eq!(bot.role.as_deref(), Some("reviewer"));
    assert_eq!(bot.repositories, [PathBuf::from("/home/u/src/benterm")]);
    assert_eq!(bot.purpose, "Issue を読んで、直し方を考える。");
}

#[test]
fn the_record_is_written_as_the_tasks_file_is() {
    let place = Place::new();
    place.store().create(values("keeper")).unwrap();
    let text = fs::read_to_string(place.file()).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["version"], 1);
    assert_eq!(json["bots"][0]["name"], "keeper");
    assert_eq!(mode(&place.file()), 0o600);
    assert!(!place.file().with_extension("json.part").exists());
    assert!(place.file().with_extension("lock").exists());
}

#[test]
fn making_a_bot_makes_its_home_with_an_empty_memory_and_no_purpose() {
    let place = Place::new();
    place
        .store()
        .create(BotValues {
            purpose: "見回る".to_owned(),
            ..values("keeper")
        })
        .unwrap();
    let home = place.home("keeper");
    assert_eq!(mode(&home), 0o700);
    let memory = home.join(BOT_MEMORY_FILE);
    assert_eq!(fs::read_to_string(&memory).unwrap(), "");
    assert_eq!(mode(&memory), 0o600);
    // The purpose is in the record alone.
    let names: Vec<_> = fs::read_dir(&home)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, [BOT_MEMORY_FILE]);
}

#[test]
fn a_memory_that_is_there_already_is_not_overwritten() {
    let place = Place::new();
    let home = place.home("keeper");
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join(BOT_MEMORY_FILE), "覚えていること\n").unwrap();
    place.store().create(values("keeper")).unwrap();
    assert_eq!(
        fs::read_to_string(home.join(BOT_MEMORY_FILE)).unwrap(),
        "覚えていること\n"
    );
}

#[test]
fn a_name_that_a_bot_has_is_refused_whatever_its_case() {
    let place = Place::new();
    let store = place.store();
    store.create(values("Keeper")).unwrap();
    for name in ["Keeper", "keeper", " KEEPER "] {
        assert_eq!(
            store.create(values(name)),
            Err(BotError::NameTaken("Keeper".to_owned())),
            "{name:?}"
        );
    }
    assert_eq!(store.bots().unwrap().len(), 1);
}

#[test]
fn a_name_that_is_no_folder_name_is_refused_with_the_reason() {
    let place = Place::new();
    let store = place.store();
    let cases = [
        ("", BotError::NoName),
        ("   ", BotError::NoName),
        (".", BotError::ReservedName(".".to_owned())),
        ("..", BotError::ReservedName("..".to_owned())),
        (".keeper", BotError::StartsWithDot),
        ("a/b", BotError::BadCharacter('/')),
        ("a:b", BotError::BadCharacter(':')),
        ("a\\b", BotError::BadCharacter('\\')),
        ("a\nb", BotError::BadCharacter('\n')),
        ("a\0b", BotError::BadCharacter('\0')),
    ];
    for (name, error) in cases {
        assert_eq!(store.create(values(name)), Err(error), "{name:?}");
    }
    let long = "a".repeat(256);
    assert_eq!(store.create(values(&long)), Err(BotError::NameTooLong));
    assert_eq!(store.bots().unwrap(), []);
    assert!(!bot_homes_beside(&place.session).exists());
}

#[test]
fn the_blanks_around_a_name_are_left_out() {
    let place = Place::new();
    let made = place.store().create(values("  keeper  ")).unwrap();
    assert_eq!(made.name, "keeper");
    assert_eq!(made.home, place.home("keeper"));
}

#[test]
fn a_repository_has_one_bot_at_most() {
    let place = Place::new();
    let store = place.store();
    let benterm = PathBuf::from("/home/u/src/benterm");
    let other = PathBuf::from("/home/u/src/other");
    store
        .create(BotValues {
            repositories: vec![benterm.clone()],
            ..values("keeper")
        })
        .unwrap();
    assert_eq!(
        store.create(BotValues {
            repositories: vec![other.clone(), benterm.clone()],
            ..values("second")
        }),
        Err(BotError::RepositoryTaken {
            repository: benterm.clone(),
            bot: "keeper".to_owned(),
        })
    );
    assert_eq!(store.bots().unwrap().len(), 1);
    // The bot that has it keeps it when it is changed.
    let changed = store
        .change(
            "keeper",
            BotValues {
                repositories: vec![benterm.clone(), other.clone()],
                ..values("keeper")
            },
        )
        .unwrap();
    assert_eq!(changed.repositories, [benterm, other]);
}

#[test]
fn a_repository_is_named_by_an_absolute_path_and_once() {
    let place = Place::new();
    let store = place.store();
    assert_eq!(
        store.create(BotValues {
            repositories: vec![PathBuf::from("src/benterm")],
            ..values("keeper")
        }),
        Err(BotError::RepositoryNotAbsolute(PathBuf::from(
            "src/benterm"
        )))
    );
    let made = store
        .create(BotValues {
            repositories: vec![
                PathBuf::from("/home/u/src/benterm"),
                PathBuf::from("/home/u/src/benterm"),
            ],
            ..values("keeper")
        })
        .unwrap();
    assert_eq!(made.repositories, [PathBuf::from("/home/u/src/benterm")]);
}

#[test]
fn changing_a_bot_renames_its_home_and_keeps_its_memory() {
    let place = Place::new();
    let store = place.store();
    store.create(values("keeper")).unwrap();
    fs::write(place.home("keeper").join(BOT_MEMORY_FILE), "メモ\n").unwrap();
    let changed = store
        .change(
            "keeper",
            BotValues {
                name: "watcher".to_owned(),
                role: Some("reviewer".to_owned()),
                repositories: vec![PathBuf::from("/home/u/src/benterm")],
                purpose: "PR を見る".to_owned(),
                character: None,
                lifted: Vec::new(),
                look_around: Default::default(),
                schedule: Default::default(),
            },
        )
        .unwrap();
    assert_eq!(changed.name, "watcher");
    assert_eq!(changed.home, place.home("watcher"));
    assert_eq!(changed.purpose, "PR を見る");
    assert!(!place.home("keeper").exists());
    assert_eq!(
        fs::read_to_string(place.home("watcher").join(BOT_MEMORY_FILE)).unwrap(),
        "メモ\n"
    );
    assert_eq!(place.store().bots().unwrap(), [changed]);
}

#[test]
fn a_bot_can_change_the_case_of_its_name() {
    let place = Place::new();
    let store = place.store();
    store.create(values("keeper")).unwrap();
    let changed = store.change("keeper", values("Keeper")).unwrap();
    assert_eq!(changed.name, "Keeper");
    assert_eq!(store.bots().unwrap(), [changed]);
}

#[test]
fn a_change_to_a_taken_name_or_folder_changes_nothing() {
    let place = Place::new();
    let store = place.store();
    store.create(values("keeper")).unwrap();
    store.create(values("watcher")).unwrap();
    assert_eq!(
        store.change("keeper", values("WATCHER")),
        Err(BotError::NameTaken("watcher".to_owned()))
    );
    assert_eq!(
        store.change("keeper", values("a/b")),
        Err(BotError::BadCharacter('/'))
    );
    // The memory a deleted bot left is not taken over by a rename.
    fs::create_dir_all(place.home("old")).unwrap();
    assert_eq!(
        store.change("keeper", values("old")),
        Err(BotError::HomeTaken(place.home("old")))
    );
    assert_eq!(
        store.change("nobody", values("x")),
        Err(BotError::NoBot("nobody".to_owned()))
    );
    let names: Vec<String> = store.bots().unwrap().into_iter().map(|b| b.name).collect();
    assert_eq!(names, ["keeper", "watcher"]);
    assert!(place.home("keeper").exists());
}

#[test]
fn deleting_a_bot_keeps_its_memory_or_removes_it() {
    let place = Place::new();
    let store = place.store();
    store.create(values("keeper")).unwrap();
    store.create(values("watcher")).unwrap();
    fs::write(place.home("keeper").join(BOT_MEMORY_FILE), "メモ\n").unwrap();

    store.delete("keeper", MemoryOnDelete::Keep).unwrap();
    assert_eq!(
        fs::read_to_string(place.home("keeper").join(BOT_MEMORY_FILE)).unwrap(),
        "メモ\n"
    );
    store.delete("watcher", MemoryOnDelete::Remove).unwrap();
    assert!(!place.home("watcher").exists());
    assert_eq!(place.store().bots().unwrap(), []);
    assert_eq!(
        store.delete("watcher", MemoryOnDelete::Keep),
        Err(BotError::NoBot("watcher".to_owned()))
    );

    // A bot made again with the name has the memory that was kept.
    store.create(values("keeper")).unwrap();
    assert_eq!(
        fs::read_to_string(place.home("keeper").join(BOT_MEMORY_FILE)).unwrap(),
        "メモ\n"
    );
}

#[test]
fn removing_the_memory_leaves_what_else_is_in_the_home() {
    let place = Place::new();
    let store = place.store();
    store.create(values("keeper")).unwrap();
    fs::write(place.home("keeper").join("notes.txt"), "x").unwrap();
    store.delete("keeper", MemoryOnDelete::Remove).unwrap();
    assert!(!place.home("keeper").join(BOT_MEMORY_FILE).exists());
    assert!(place.home("keeper").join("notes.txt").exists());
}

#[test]
fn a_file_from_a_newer_benterm_is_left_as_it_is() {
    let place = Place::new();
    fs::create_dir_all(place.file().parent().unwrap()).unwrap();
    let newer = r#"{"version": 2, "bots": []}"#;
    fs::write(place.file(), newer).unwrap();
    let store = place.store();
    assert!(matches!(store.bots(), Err(BotError::Failed(_))));
    assert!(matches!(
        store.create(values("keeper")),
        Err(BotError::Failed(_))
    ));
    assert_eq!(fs::read_to_string(place.file()).unwrap(), newer);
}

#[test]
fn what_a_newer_build_wrote_is_kept() {
    let place = Place::new();
    fs::create_dir_all(place.file().parent().unwrap()).unwrap();
    fs::write(
        place.file(),
        r#"{"version": 1, "later": true, "bots": [
            {"name": "keeper", "home": "/home/u/state/bots/keeper", "purpose": "", "colour": "red"}
        ]}"#,
    )
    .unwrap();
    let store = place.store();
    store.create(values("watcher")).unwrap();
    let json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(place.file()).unwrap()).unwrap();
    assert_eq!(json["later"], true);
    assert_eq!(json["bots"][0]["colour"], "red");
}

#[test]
fn a_window_that_keeps_no_records_makes_no_bot() {
    let store = BotStore::open(None);
    assert_eq!(store.bots().unwrap(), []);
    assert_eq!(store.create(values("keeper")), Err(BotError::NotSaved));
}

#[test]
fn a_stopped_bot_is_still_stopped_after_a_restart_and_a_change() {
    let place = Place::new();
    place.store().create(values("keeper")).unwrap();
    place.store().create(values("other")).unwrap();
    assert!(!place.store().bots().unwrap()[0].stopped);

    let stopped = place.store().set_stopped("keeper", true).unwrap();
    assert!(stopped.stopped);
    let bots = place.store().bots().unwrap();
    assert!(bots[0].stopped);
    assert!(!bots[1].stopped, "only the bot stopped is");

    // Its form saves what it holds, and it stays stopped.
    place.store().change("keeper", values("keeper")).unwrap();
    assert!(place.store().bots().unwrap()[0].stopped);

    place.store().set_stopped("keeper", false).unwrap();
    assert!(!place.store().bots().unwrap()[0].stopped);
    assert_eq!(
        place.store().set_stopped("nobody", true),
        Err(BotError::NoBot("nobody".into()))
    );
}

#[test]
fn a_bot_that_is_not_stopped_writes_nothing_of_it() {
    let place = Place::new();
    place.store().create(values("keeper")).unwrap();
    let text = fs::read_to_string(place.file()).unwrap();
    assert!(!text.contains("stopped"), "{text}");
}
