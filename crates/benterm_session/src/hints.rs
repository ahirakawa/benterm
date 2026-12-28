//! The hints file: the names of the hints of the empty screens that the
//! user hid, beside the session file, so that they stay hidden after a
//! restart and in every window.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The most bytes read from the file; it holds a few short names.
const MAX_BYTES: u64 = 64 * 1024;

#[derive(Serialize, Deserialize)]
struct HintsFile {
    hidden: Vec<String>,
}

/// The hints file for the current environment. See [`hints_path_from`].
pub fn hints_path() -> Option<PathBuf> {
    hints_path_from(std::env::var_os("HOME").as_deref())
}

/// `$HOME/Library/Application Support/benterm/hints.json`, beside the
/// session file. `None` when `HOME` is not an absolute path.
pub fn hints_path_from(home: Option<&OsStr>) -> Option<PathBuf> {
    let home = home.map(Path::new).filter(|home| home.is_absolute())?;
    Some(home.join("Library/Application Support/benterm/hints.json"))
}

/// The names in the file at `path`. A file that is missing, too long or
/// not a list of names hides nothing.
pub fn read_hidden_hints(path: &Path) -> Vec<String> {
    let too_long = fs::metadata(path).map_or(true, |meta| meta.len() > MAX_BYTES);
    if too_long {
        return Vec::new();
    }
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<HintsFile>(&bytes).ok())
        .map(|file| file.hidden)
        .unwrap_or_default()
}

/// Replaces the file at `path` with `names`, making its folder for the
/// user alone if it is not there. The file is written beside and moved
/// into place, so that it is whole at every moment.
pub fn write_hidden_hints(path: &Path, names: &[String]) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no folder"))?;
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let text = serde_json::to_vec(&HintsFile {
        hidden: names.to_vec(),
    })
    .map_err(io::Error::other)?;
    let partial = path.with_extension("json.partial");
    fs::write(&partial, text)?;
    fs::rename(&partial, path)
}
