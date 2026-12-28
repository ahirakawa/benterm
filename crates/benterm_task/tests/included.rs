//! `.worktreeinclude`: a new worktree gets the files of the main
//! checkout that the file names, as `.gitignore` does, and git ignores.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use benterm_task::{
    Git, MAX_INCLUDED_BYTES, MAX_INCLUDED_FILES, NewTask, NotCopied, NotCopiedReason, Task,
    TaskStore, copy_included, create,
};
use common::{Repo, commit, git, repo};

fn task(repo: &Repo, name: &str) -> Task {
    let store = TaskStore::open(Some(&repo.dir.path().join("state/tasks.json")));
    let new = NewTask {
        directory: repo.path.clone(),
        name: name.to_owned(),
        branch: None,
        role: None,
        issue: None,
        batch: None,
        root: repo.root.clone(),
    };
    create(&Git::default(), &store, new).unwrap()
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn paths(list: &[&str]) -> Vec<PathBuf> {
    list.iter().map(PathBuf::from).collect()
}

#[test]
fn only_the_ignored_files_the_file_names_are_copied() {
    let repo = repo();
    commit(
        &repo.path,
        ".gitignore",
        ".env\nsecrets/\n*.local\ntarget/\n",
    );
    commit(
        &repo.path,
        ".worktreeinclude",
        ".env\nsecrets/\n*.local\n!skip.local\n",
    );
    // Tracked, though the patterns name it.
    std::fs::write(repo.path.join("kept.local"), "tracked\n").unwrap();
    git(&repo.path, &["add", "-f", "kept.local"]);
    git(&repo.path, &["commit", "-q", "-m", "kept"]);
    let task = task(&repo, "kanban");
    write(&repo.path.join(".env"), "TOKEN=1\n");
    std::fs::set_permissions(
        repo.path.join(".env"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    write(&repo.path.join("secrets/key"), "key\n");
    write(&repo.path.join("app/db.local"), "db\n");
    write(&repo.path.join("skip.local"), "skip\n");
    write(&repo.path.join("kept.local"), "changed\n");
    // Ignored, but not named.
    write(&repo.path.join("target/out"), "out\n");
    // Named, but not ignored.
    write(&repo.path.join("notes.env"), "notes\n");
    std::fs::write(
        repo.path.join(".worktreeinclude"),
        ".env\nsecrets/\n*.local\n!skip.local\n*.env\n",
    )
    .unwrap();

    let included = copy_included(&Git::default(), &task.repository, &task.worktree)
        .unwrap()
        .expect("the file is there");

    assert_eq!(
        included.copied,
        paths(&[".env", "app/db.local", "secrets/key"])
    );
    assert_eq!(included.not_copied, []);
    assert_eq!(included.too_many, None);
    let tree = &task.worktree;
    assert_eq!(
        std::fs::read_to_string(tree.join(".env")).unwrap(),
        "TOKEN=1\n"
    );
    let mode = tree.join(".env").metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert_eq!(
        std::fs::read_to_string(tree.join("secrets/key")).unwrap(),
        "key\n"
    );
    assert_eq!(
        std::fs::read_to_string(tree.join("app/db.local")).unwrap(),
        "db\n"
    );
    for left in ["skip.local", "target/out", "notes.env"] {
        assert!(!tree.join(left).exists(), "{left} was copied");
    }
    // The tracked file is as the branch has it.
    assert_eq!(
        std::fs::read_to_string(tree.join("kept.local")).unwrap(),
        "tracked\n"
    );
}

#[test]
fn without_the_file_nothing_is_copied() {
    let repo = repo();
    commit(&repo.path, ".gitignore", ".env\n");
    let task = task(&repo, "kanban");
    write(&repo.path.join(".env"), "TOKEN=1\n");

    let included = copy_included(&Git::default(), &task.repository, &task.worktree).unwrap();

    assert_eq!(included, None);
    assert!(!task.worktree.join(".env").exists());
}

#[test]
fn links_are_not_followed_and_large_files_are_not_copied() {
    let repo = repo();
    commit(&repo.path, ".gitignore", ".env*\nconf\n*.db\n");
    commit(&repo.path, ".worktreeinclude", ".env*\nconf\n*.db\n");
    let task = task(&repo, "kanban");
    let outside = repo.dir.path().join("outside");
    write(&outside.join("secret"), "outside\n");
    std::os::unix::fs::symlink(outside.join("secret"), repo.path.join(".env.link")).unwrap();
    std::os::unix::fs::symlink(&outside, repo.path.join("conf")).unwrap();
    let big = std::fs::File::create(repo.path.join("big.db")).unwrap();
    big.set_len(MAX_INCLUDED_BYTES + 1).unwrap();
    let small = std::fs::File::create(repo.path.join("small.db")).unwrap();
    small.set_len(MAX_INCLUDED_BYTES).unwrap();

    let included = copy_included(&Git::default(), &task.repository, &task.worktree)
        .unwrap()
        .unwrap();

    assert_eq!(included.copied, paths(&["small.db"]));
    assert_eq!(
        included.not_copied,
        [
            NotCopied {
                path: ".env.link".into(),
                reason: NotCopiedReason::Link,
            },
            NotCopied {
                path: "big.db".into(),
                reason: NotCopiedReason::TooLarge,
            },
            NotCopied {
                path: "conf".into(),
                reason: NotCopiedReason::Link,
            },
        ]
    );
    for left in [".env.link", "big.db", "conf"] {
        assert!(
            task.worktree.join(left).symlink_metadata().is_err(),
            "{left}"
        );
    }
}

/// A task made when the main checkout has `files` files that
/// `.worktreeinclude` names, and what it got. The repository is
/// removed when the first is dropped.
fn included_with(files: usize) -> (Repo, Task, benterm_task::Included) {
    let repo = repo();
    commit(&repo.path, ".gitignore", "*.env\n");
    commit(&repo.path, ".worktreeinclude", "*.env\n");
    let task = task(&repo, "kanban");
    for n in 0..files {
        write(&repo.path.join(format!("{n:03}.env")), "x\n");
    }
    let included = copy_included(&Git::default(), &task.repository, &task.worktree)
        .unwrap()
        .unwrap();
    (repo, task, included)
}

#[test]
fn as_many_files_as_the_limit_are_all_copied() {
    let (_repo, task, included) = included_with(MAX_INCLUDED_FILES);

    assert_eq!(included.copied.len(), MAX_INCLUDED_FILES);
    assert_eq!(included.too_many, None);
    assert!(
        task.worktree
            .join(format!("{:03}.env", MAX_INCLUDED_FILES - 1))
            .exists()
    );
}

#[test]
fn one_file_past_the_limit_and_none_is_copied() {
    let (_repo, task, included) = included_with(MAX_INCLUDED_FILES + 1);

    assert_eq!(included.copied, Vec::<PathBuf>::new());
    assert_eq!(included.not_copied, []);
    assert_eq!(included.too_many, Some(MAX_INCLUDED_FILES + 1));
    assert!(!task.worktree.join("000.env").exists());
}

/// The branch has a link where the main checkout has a folder: a file
/// in the folder would be put where the link points.
#[test]
fn nothing_is_put_outside_the_worktree() {
    let repo = repo();
    let outside = repo.dir.path().canonicalize().unwrap().join("outside");
    std::fs::create_dir(&outside).unwrap();
    commit(&repo.path, ".gitignore", ".env\n");
    commit(&repo.path, ".worktreeinclude", ".env\n");
    std::os::unix::fs::symlink(&outside, repo.path.join("conf")).unwrap();
    git(&repo.path, &["add", "conf"]);
    git(&repo.path, &["commit", "-q", "-m", "conf"]);
    let task = task(&repo, "kanban");
    std::fs::remove_file(repo.path.join("conf")).unwrap();
    write(&repo.path.join("conf/.env"), "TOKEN=1\n");

    let included = copy_included(&Git::default(), &task.repository, &task.worktree)
        .unwrap()
        .unwrap();

    assert_eq!(included.copied, Vec::<PathBuf>::new());
    assert_eq!(
        included.not_copied,
        [NotCopied {
            path: "conf/.env".into(),
            reason: NotCopiedReason::Outside,
        }]
    );
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
}

/// A `.worktreeinclude` that is a link is not read.
#[test]
fn a_file_of_patterns_that_is_a_link_is_not_read() {
    let repo = repo();
    commit(&repo.path, ".gitignore", ".env\n.worktreeinclude\n");
    let task = task(&repo, "kanban");
    let patterns = repo.dir.path().join("patterns");
    std::fs::write(&patterns, ".env\n").unwrap();
    std::os::unix::fs::symlink(&patterns, repo.path.join(".worktreeinclude")).unwrap();
    write(&repo.path.join(".env"), "TOKEN=1\n");

    let included = copy_included(&Git::default(), &task.repository, &task.worktree)
        .unwrap()
        .unwrap();

    assert_eq!(included.copied, Vec::<PathBuf>::new());
    assert_eq!(
        included.not_copied,
        [NotCopied {
            path: ".worktreeinclude".into(),
            reason: NotCopiedReason::Link,
        }]
    );
    assert!(!task.worktree.join(".env").exists());
}
