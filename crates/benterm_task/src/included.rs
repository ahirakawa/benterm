//! The files of `.worktreeinclude`: files git ignores, such as `.env`,
//! that a new worktree gets from the main checkout.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use crate::git::{private_dirs, said};
use crate::{Git, TaskError};

/// The file at the top of the repository that names, as `.gitignore`
/// does, the ignored files a new worktree gets.
pub const INCLUDE_FILE: &str = ".worktreeinclude";

/// The largest file that is copied.
pub const MAX_INCLUDED_BYTES: u64 = 10 << 20;

/// The most files that are copied into one worktree. When more are
/// named, none is copied.
pub const MAX_INCLUDED_FILES: usize = 100;

/// What was copied into a worktree from `.worktreeinclude`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Included {
    /// The files copied, by their paths in the repository.
    pub copied: Vec<PathBuf>,
    pub not_copied: Vec<NotCopied>,
    /// How many files were named, when they were more than
    /// [`MAX_INCLUDED_FILES`] and so none was copied.
    pub too_many: Option<usize>,
}

/// A file that `.worktreeinclude` names and that was not copied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotCopied {
    /// Its path in the repository.
    pub path: PathBuf,
    pub reason: NotCopiedReason,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotCopiedReason {
    /// It, or a folder it is in, is a symbolic link.
    Link,
    /// It would be put outside the worktree.
    Outside,
    /// It is larger than [`MAX_INCLUDED_BYTES`].
    TooLarge,
    /// It is not a regular file.
    NotAFile,
    /// The worktree has a file of that name already.
    There,
    /// It could not be read or written, for this reason.
    Failed(String),
}

/// Copies into `worktree` the files of the main checkout `repository`
/// that its `.worktreeinclude` names and git ignores. Without the file,
/// nothing is copied and there is nothing to say.
///
/// No link is followed, in the main checkout or in the worktree, and
/// nothing is put outside the worktree. Files git tracks are left to
/// the branch.
pub fn copy_included(
    git: &Git,
    repository: &Path,
    worktree: &Path,
) -> Result<Option<Included>, TaskError> {
    let patterns = repository.join(INCLUDE_FILE);
    let Ok(meta) = patterns.symlink_metadata() else {
        return Ok(None);
    };
    let mut included = Included::default();
    if !meta.is_file() {
        let reason = if meta.file_type().is_symlink() {
            NotCopiedReason::Link
        } else {
            NotCopiedReason::NotAFile
        };
        included.not_copied.push(NotCopied {
            path: INCLUDE_FILE.into(),
            reason,
        });
        return Ok(Some(included));
    }
    let mut exclude_from = OsString::from("--exclude-from=");
    exclude_from.push(&patterns);
    let named = list(
        git,
        repository,
        &[
            OsStr::new("--others"),
            OsStr::new("--ignored"),
            &exclude_from,
        ],
    )?;
    // Folders git ignores whole are given once, with a slash at the end.
    let ignored = list(
        git,
        repository,
        &[
            OsStr::new("--others"),
            OsStr::new("--ignored"),
            OsStr::new("--exclude-standard"),
            OsStr::new("--directory"),
        ],
    )?;
    let is_ignored = |path: &[u8]| {
        ignored.iter().any(|entry| {
            entry.as_slice() == path
                || (entry.ends_with(b"/") && path.starts_with(entry.as_slice()))
        })
    };
    let mut files: Vec<PathBuf> = named
        .iter()
        .filter(|path| is_ignored(path))
        .map(|path| PathBuf::from(OsStr::from_bytes(path)))
        .collect();
    files.sort();
    if files.len() > MAX_INCLUDED_FILES {
        included.too_many = Some(files.len());
        return Ok(Some(included));
    }
    let into = worktree.canonicalize().map_err(|error| {
        TaskError::new(format!(
            "the worktree could not be found ({}): {}",
            error.kind(),
            worktree.display()
        ))
    })?;
    for path in files {
        match copy_one(repository, &into, &path) {
            Ok(()) => included.copied.push(path),
            Err(reason) => included.not_copied.push(NotCopied { path, reason }),
        }
    }
    Ok(Some(included))
}

/// The paths `git ls-files` gives with `options`, as git writes them.
fn list(git: &Git, repository: &Path, options: &[&OsStr]) -> Result<Vec<Vec<u8>>, TaskError> {
    let mut arguments = vec![OsStr::new("ls-files"), OsStr::new("-z")];
    arguments.extend_from_slice(options);
    let output = git.run(repository, &arguments)?;
    if !output.status.success() {
        return Err(TaskError::new(said(&output)));
    }
    Ok(output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(<[u8]>::to_vec)
        .collect())
}

/// Whether `path` stays below the folder it is taken from.
fn stays_inside(path: &Path) -> bool {
    path.components()
        .all(|part| matches!(part, Component::Normal(_)))
}

/// Copies the file `path` of `repository` to the same place in `into`,
/// with its permissions.
fn copy_one(repository: &Path, into: &Path, path: &Path) -> Result<(), NotCopiedReason> {
    if !stays_inside(path) {
        return Err(NotCopiedReason::Outside);
    }
    let failed = |error: io::Error| NotCopiedReason::Failed(error.kind().to_string());
    // The folders above it, in the main checkout and in the worktree.
    let mut from = repository.to_owned();
    let mut to = into.to_owned();
    let parts: Vec<_> = path.components().collect();
    let (name, folders) = parts.split_last().ok_or(NotCopiedReason::NotAFile)?;
    for part in folders {
        from.push(part);
        to.push(part);
        let meta = from.symlink_metadata().map_err(failed)?;
        if meta.file_type().is_symlink() {
            return Err(NotCopiedReason::Link);
        }
        match to.symlink_metadata() {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(NotCopiedReason::Outside),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                private_dirs(false).create(&to).map_err(failed)?;
            }
            Err(error) => return Err(failed(error)),
        }
    }
    from.push(name);
    to.push(name);
    // Looked at again through the links of the folders above, which
    // there are none of by now.
    let parent = to.parent().ok_or(NotCopiedReason::Outside)?;
    if !parent.canonicalize().map_err(failed)?.starts_with(into) {
        return Err(NotCopiedReason::Outside);
    }
    let meta = from.symlink_metadata().map_err(failed)?;
    if meta.file_type().is_symlink() {
        return Err(NotCopiedReason::Link);
    }
    if !meta.is_file() {
        return Err(NotCopiedReason::NotAFile);
    }
    let source = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&from)
        .map_err(failed)?;
    let meta = source.metadata().map_err(failed)?;
    if !meta.is_file() {
        return Err(NotCopiedReason::NotAFile);
    }
    if meta.len() > MAX_INCLUDED_BYTES {
        return Err(NotCopiedReason::TooLarge);
    }
    let mut target = File::options()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(meta.permissions().mode() & 0o777)
        .open(&to)
        .map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => NotCopiedReason::There,
            _ => failed(error),
        })?;
    // A file that grows while it is read is cut at the limit.
    match io::copy(&mut (&source).take(MAX_INCLUDED_BYTES + 1), &mut target) {
        Ok(written) if written <= MAX_INCLUDED_BYTES => Ok(()),
        outcome => {
            drop(target);
            let _ = std::fs::remove_file(&to);
            Err(outcome.map_or_else(failed, |_| NotCopiedReason::TooLarge))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_that_goes_up_or_starts_at_the_top_is_not_inside() {
        assert!(stays_inside(Path::new("app/.env")));
        assert!(!stays_inside(Path::new("../.env")));
        assert!(!stays_inside(Path::new("app/../../.env")));
        assert!(!stays_inside(Path::new("/home/u/.env")));
        assert!(!stays_inside(Path::new("./.env")));
    }

    #[test]
    fn a_path_that_goes_up_is_not_copied() {
        let dir = tempfile::tempdir().unwrap();
        let into = dir.path().join("tree");
        std::fs::create_dir(&into).unwrap();
        std::fs::write(dir.path().join(".env"), "x").unwrap();
        let repository = dir.path().join("repo");
        std::fs::create_dir(&repository).unwrap();

        let copied = copy_one(&repository, &into, Path::new("../.env"));

        assert_eq!(copied, Err(NotCopiedReason::Outside));
        assert_eq!(std::fs::read_dir(&into).unwrap().count(), 0);
    }
}
