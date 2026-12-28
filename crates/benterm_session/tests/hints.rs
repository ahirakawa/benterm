//! The hints file: which hints of the empty screens the user hid, kept
//! beside the session file.

use std::ffi::OsStr;
use std::fs;
use std::path::Path;

use benterm_session::{hints_path_from, read_hidden_hints, write_hidden_hints};

#[test]
fn the_file_is_beside_the_session_file() {
    assert_eq!(
        hints_path_from(Some(OsStr::new("/home/u"))).as_deref(),
        Some(Path::new(
            "/home/u/Library/Application Support/benterm/hints.json"
        ))
    );
    assert_eq!(hints_path_from(Some(OsStr::new("home/u"))), None);
    assert_eq!(hints_path_from(None), None);
}

#[test]
fn the_names_written_are_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state").join("hints.json");
    write_hidden_hints(&path, &["bots".to_owned(), "issues".to_owned()]).unwrap();
    assert_eq!(read_hidden_hints(&path), vec!["bots", "issues"]);
    write_hidden_hints(&path, &[]).unwrap();
    assert!(read_hidden_hints(&path).is_empty());
}

#[test]
fn a_missing_or_broken_file_hides_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hints.json");
    assert!(read_hidden_hints(&path).is_empty());
    fs::write(&path, "{ not json").unwrap();
    assert!(read_hidden_hints(&path).is_empty());
    fs::write(&path, r#"{"hidden": [1, "bots"]}"#).unwrap();
    assert!(read_hidden_hints(&path).is_empty());
}
