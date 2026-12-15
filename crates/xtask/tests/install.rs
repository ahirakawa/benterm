use std::fs;
use std::path::{Path, PathBuf};

use xtask::{Task, install_app, installed_message, parse_args};

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|arg| arg.to_string()).collect()
}

/// Writes a made-up app at `app` whose binary holds `text`.
fn fake_app(app: &Path, text: &str) {
    let macos = app.join("Contents/MacOS");
    fs::create_dir_all(&macos).unwrap();
    fs::write(macos.join("benterm"), text).unwrap();
}

fn binary(app: &Path) -> String {
    fs::read_to_string(app.join("Contents/MacOS/benterm")).unwrap()
}

/// The names in `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn install_goes_to_applications_by_default() {
    assert_eq!(
        parse_args(&args(&["install"])).unwrap(),
        Task::Install {
            runtime_shaders: false,
            dest: PathBuf::from("/Applications"),
        }
    );
}

#[test]
fn install_takes_runtime_shaders_and_another_folder() {
    assert_eq!(
        parse_args(&args(&[
            "install",
            "--runtime-shaders",
            "--dest",
            "/home/u/apps"
        ]))
        .unwrap(),
        Task::Install {
            runtime_shaders: true,
            dest: PathBuf::from("/home/u/apps"),
        }
    );
    assert!(parse_args(&args(&["install", "--dest"])).is_err());
    assert!(parse_args(&args(&["install", "--debug"])).is_err());
}

#[test]
fn install_puts_the_app_in_a_folder_without_one() {
    let dir = tempfile::tempdir().unwrap();
    let built = dir.path().join("release/Benterm.app");
    fake_app(&built, "new");
    let dest = dir.path().join("apps");
    fs::create_dir(&dest).unwrap();

    let installed = install_app(&built, &dest).unwrap();

    assert_eq!(installed, dest.join("Benterm.app"));
    assert_eq!(binary(&installed), "new");
    assert_eq!(names(&dest), ["Benterm.app"]);
    assert_eq!(binary(&built), "new", "the built app stays where it is");
}

#[test]
fn install_replaces_the_old_app_and_leaves_none_of_it() {
    let dir = tempfile::tempdir().unwrap();
    let built = dir.path().join("release/Benterm.app");
    fake_app(&built, "new");
    let dest = dir.path().join("apps");
    let old = dest.join("Benterm.app");
    fake_app(&old, "old");
    fs::write(old.join("Contents/only-in-the-old-one"), "").unwrap();
    fs::write(dest.join("Other.app"), "").unwrap();

    install_app(&built, &dest).unwrap();

    assert_eq!(binary(&old), "new");
    assert!(!old.join("Contents/only-in-the-old-one").exists());
    assert_eq!(names(&dest), ["Benterm.app", "Other.app"]);
}

#[test]
fn a_failed_copy_keeps_the_old_app() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("release/Benterm.app");
    let dest = dir.path().join("apps");
    let old = dest.join("Benterm.app");
    fake_app(&old, "old");

    assert!(install_app(&missing, &dest).is_err());

    assert_eq!(binary(&old), "old");
    assert_eq!(names(&dest), ["Benterm.app"]);
}

#[test]
fn a_missing_folder_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let built = dir.path().join("Benterm.app");
    fake_app(&built, "new");
    assert!(install_app(&built, &dir.path().join("no-such-folder")).is_err());
}

#[test]
fn the_message_says_where_and_that_a_running_app_needs_opening_again() {
    let message = installed_message(Path::new("/home/u/apps/Benterm.app"));
    assert!(message.contains("/home/u/apps/Benterm.app"), "{message}");
    assert!(message.contains("open it again"), "{message}");
    assert!(message.lines().count() <= 2, "{message}");
}
