//! Files the app puts in a worker's worktree for its agent, which stay
//! out of the worker's commits: their paths go into the repository's
//! `info/exclude`, which its worktrees share.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The git directory the worktree `worktree` shares with its repository:
/// the one its `.git` file names the common directory of, or its own
/// `.git` folder.
pub fn git_common_dir(worktree: &Path) -> io::Result<PathBuf> {
    let dot_git = worktree.join(".git");
    if dot_git.is_dir() {
        return Ok(dot_git);
    }
    let text = fs::read_to_string(&dot_git)?;
    let named = text
        .lines()
        .find_map(|line| line.strip_prefix("gitdir:"))
        .map(str::trim)
        .ok_or_else(|| io::Error::other(format!("{} names no gitdir", dot_git.display())))?;
    let git_dir = worktree.join(named);
    let common = match fs::read_to_string(git_dir.join("commondir")) {
        Ok(common) => git_dir.join(common.trim()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => git_dir,
        Err(error) => return Err(error),
    };
    common.canonicalize()
}

/// Puts `/relative` in the `info/exclude` of the repository of
/// `worktree`, unless the line is there, keeping the lines that are.
pub fn exclude_from_commits(worktree: &Path, relative: &str) -> io::Result<()> {
    let info = git_common_dir(worktree)?.join("info");
    fs::create_dir_all(&info)?;
    let path = info.join("exclude");
    let line = format!("/{relative}");
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    if text.lines().any(|had| had == line) {
        return Ok(());
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    let start = if text.is_empty() || text.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    writeln!(file, "{start}{line}")
}

/// Writes `contents` to `relative` in `worktree`, making its folders. A
/// file that is there already, the repository's or not, is not written
/// over, as the worker's commits would take the change: the reason is
/// given instead.
pub fn place_worker_file(worktree: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = worktree.join(relative);
    if fs::symlink_metadata(&path).is_ok() {
        return Err(format!(
            "worktree には {relative} がすでにあるので、作業者の設定で上書きしません。"
        ));
    }
    let made = (|| {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?
            .write_all(contents.as_bytes())
    })();
    made.map_err(|error| format!("{relative} を worktree に置けませんでした（{error}）。"))
}
