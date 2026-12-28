//! What a `benterm://` URL may ask for: only to open a folder that is
//! there in a new workspace. Everything else is refused.

use std::path::{Path, PathBuf};

use benterm_ipc::open_url::{OpenUrlError, URL_SCHEME, folder_to_open};

/// The URL that asks to open `path`, with the path percent-encoded as
/// Shortcuts and `open` would send it.
fn url_for(path: &Path) -> String {
    let mut encoded = String::new();
    for byte in path.to_str().unwrap().bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    format!("benterm://open?path={encoded}")
}

fn folder() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    (dir, path)
}

#[test]
fn the_scheme_is_benterm() {
    assert_eq!(URL_SCHEME, "benterm");
}

#[test]
fn a_folder_that_is_there_is_opened() {
    let (_dir, path) = folder();
    assert_eq!(folder_to_open(&url_for(&path)), Ok(path));
}

#[test]
fn a_folder_with_spaces_and_other_letters_is_opened() {
    let (dir, _) = folder();
    let path = dir
        .path()
        .canonicalize()
        .unwrap()
        .join("my notes; $(x) 日本");
    std::fs::create_dir(&path).unwrap();
    assert_eq!(folder_to_open(&url_for(&path)), Ok(path));
}

#[test]
fn a_plus_in_the_path_stays_a_plus() {
    let (dir, _) = folder();
    let path = dir.path().canonicalize().unwrap().join("a+b");
    std::fs::create_dir(&path).unwrap();
    let url = format!("benterm://open?path={}", path.to_str().unwrap());
    assert_eq!(folder_to_open(&url), Ok(path));
}

#[test]
fn the_scheme_may_be_in_capitals() {
    let (_dir, path) = folder();
    let url = url_for(&path).replacen("benterm", "BENTERM", 1);
    assert_eq!(folder_to_open(&url), Ok(path));
}

#[test]
fn a_relative_path_is_refused() {
    assert!(matches!(
        folder_to_open("benterm://open?path=some/folder"),
        Err(OpenUrlError::NotAbsolute(_))
    ));
    assert!(matches!(
        folder_to_open("benterm://open?path="),
        Err(OpenUrlError::NotAbsolute(_))
    ));
}

#[test]
fn a_folder_that_is_not_there_is_refused() {
    let (_dir, path) = folder();
    let missing = path.join("missing");
    assert_eq!(
        folder_to_open(&url_for(&missing)),
        Err(OpenUrlError::Missing(missing))
    );
}

#[test]
fn a_file_is_refused() {
    let (_dir, path) = folder();
    let file = path.join("file.txt");
    std::fs::write(&file, "text").unwrap();
    assert_eq!(
        folder_to_open(&url_for(&file)),
        Err(OpenUrlError::NotAFolder(file))
    );
}

#[test]
fn a_path_that_goes_up_is_refused_even_to_a_folder_that_is_there() {
    let (_dir, path) = folder();
    std::fs::create_dir(path.join("inner")).unwrap();
    for up in [path.join("inner/.."), path.join("inner/../inner")] {
        assert_eq!(
            folder_to_open(&url_for(&up)),
            Err(OpenUrlError::GoesUp(up.clone())),
            "{up:?}"
        );
    }
    // Encoded dots go up too.
    let encoded = format!("benterm://open?path={}/inner/%2E%2E", path.display());
    assert!(matches!(
        folder_to_open(&encoded),
        Err(OpenUrlError::GoesUp(_))
    ));
}

#[test]
fn another_action_is_refused() {
    let (_dir, path) = folder();
    for action in ["run", "send", "agent", "settings", "OPEN", ""] {
        let url = url_for(&path).replacen("//open", &format!("//{action}"), 1);
        assert_eq!(
            folder_to_open(&url),
            Err(OpenUrlError::UnknownAction(action.into())),
            "{url}"
        );
    }
}

#[test]
fn another_argument_is_refused() {
    let (_dir, path) = folder();
    for extra in ["command=ls", "text=hi", "env=A%3D1", "token=x", "path2=/"] {
        let url = format!("{}&{extra}", url_for(&path));
        let name = extra.split('=').next().unwrap();
        assert_eq!(
            folder_to_open(&url),
            Err(OpenUrlError::UnknownArgument(name.into())),
            "{url}"
        );
    }
    let url = format!("benterm://open?command=ls&path={}", path.display());
    assert_eq!(
        folder_to_open(&url),
        Err(OpenUrlError::UnknownArgument("command".into()))
    );
}

#[test]
fn a_path_given_twice_is_refused() {
    let (_dir, path) = folder();
    let url = format!("{}&path=/", url_for(&path));
    assert_eq!(folder_to_open(&url), Err(OpenUrlError::PathTwice));
}

#[test]
fn a_url_without_a_path_is_refused() {
    for url in ["benterm://open", "benterm://open?", "benterm://open?path"] {
        assert_eq!(folder_to_open(url), Err(OpenUrlError::NoPath), "{url}");
    }
}

#[test]
fn a_url_with_more_than_the_action_and_the_path_is_refused() {
    let (_dir, path) = folder();
    let good = url_for(&path);
    for url in [
        good.replacen("//open", "//open/run", 1),
        good.replacen("//open", "//open/", 1),
        good.replacen("//open", "//user@open", 1),
        good.replacen("//open", "//open:80", 1),
        format!("{good}#fragment"),
        good.replacen("benterm://", "benterm:", 1),
        good.replacen("benterm://", "https://", 1),
    ] {
        assert!(
            matches!(
                folder_to_open(&url),
                Err(OpenUrlError::NotBenterm | OpenUrlError::UnknownAction(_))
            ),
            "{url}: {:?}",
            folder_to_open(&url)
        );
    }
}

#[test]
fn a_path_that_cannot_be_read_is_refused() {
    for url in [
        "benterm://open?path=/tmp%",
        "benterm://open?path=/tmp%2",
        "benterm://open?path=/tmp%zz",
        "benterm://open?path=/tmp%FF",
        "benterm://open?path=/tmp%00",
        "benterm://open?path=/tmp%0A",
    ] {
        assert_eq!(folder_to_open(url), Err(OpenUrlError::BadPath), "{url}");
    }
}

#[test]
fn each_refusal_says_why_in_japanese() {
    let (_dir, path) = folder();
    for error in [
        OpenUrlError::NotBenterm,
        OpenUrlError::UnknownAction("run".into()),
        OpenUrlError::UnknownArgument("command".into()),
        OpenUrlError::NoPath,
        OpenUrlError::PathTwice,
        OpenUrlError::BadPath,
        OpenUrlError::NotAbsolute("a".into()),
        OpenUrlError::GoesUp(path.join("..")),
        OpenUrlError::Missing(path.join("missing")),
        OpenUrlError::NotAFolder(path.join("file")),
    ] {
        let said = error.to_string();
        assert!(
            said.chars().any(|c| ('\u{3040}'..='\u{30ff}').contains(&c)),
            "{error:?}: {said}"
        );
    }
}
