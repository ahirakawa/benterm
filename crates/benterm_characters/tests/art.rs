//! The pictures in `characters/`: 24 of them, one for each name, each a
//! square of 128 by 128 pixels on a clear background.

use std::collections::BTreeSet;
use std::path::Path;

use benterm_characters::{Character, NAMES, SIDE, decode};

fn folder() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("characters")
}

#[test]
fn there_are_24_pictures_one_for_each_name() {
    let files: BTreeSet<String> = std::fs::read_dir(folder())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    let names: BTreeSet<String> = NAMES.iter().map(|name| format!("{name}.png")).collect();
    assert_eq!(files.len(), 24, "{files:?}");
    assert_eq!(files, names);
}

#[test]
fn each_picture_is_a_square_of_128_on_a_clear_background() {
    assert_eq!(SIDE, 128);
    for name in NAMES {
        let bytes = std::fs::read(folder().join(format!("{name}.png"))).unwrap();
        let picture = decode(&bytes).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!((picture.width, picture.height), (SIDE, SIDE), "{name}");
        let last = SIDE - 1;
        for (x, y) in [(0, 0), (last, 0), (0, last), (last, last)] {
            assert_eq!(picture.alpha(x, y), 0, "{name} is not clear at {x},{y}");
        }
        // The pictures are near solid, not wholly: their strongest
        // pixels may be 253 or 254 of 255.
        assert!(
            (0..SIDE).any(|y| (0..SIDE).any(|x| picture.alpha(x, y) >= 128)),
            "{name} has nothing to see"
        );
    }
}

#[test]
fn the_app_has_the_pictures_in_the_folder() {
    for character in Character::all() {
        let bytes = std::fs::read(folder().join(format!("{}.png", character.name()))).unwrap();
        assert_eq!(character.png(), bytes.as_slice(), "{}", character.name());
        assert_eq!(character.picture().width, SIDE);
    }
}
