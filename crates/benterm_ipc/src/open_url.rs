//! The `benterm://` URLs the app takes from macOS: from Shortcuts, the
//! `open` command and links in other apps, and so from any web page.
//!
//! So a URL can ask for one thing only, to open a folder that is there
//! in a new workspace: `benterm://open?path=/absolute/folder`. Anything
//! else, another action, another argument or a path that is not such a
//! folder, is refused, not passed over.

use std::fmt;
use std::path::{Component, PathBuf};

/// The scheme Info.plist registers for the app.
pub const URL_SCHEME: &str = "benterm";

/// The one action a URL may ask for.
const OPEN: &str = "open";

/// The one argument of [`OPEN`].
const PATH: &str = "path";

/// Why a URL opens nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenUrlError {
    /// Not a `benterm://` URL, or not one with only an action and a query.
    NotBenterm,
    UnknownAction(String),
    UnknownArgument(String),
    NoPath,
    PathTwice,
    /// The path is not percent-encoded UTF-8, or has control characters.
    BadPath,
    NotAbsolute(PathBuf),
    /// The path has a `..`, which may lead somewhere it does not say.
    GoesUp(PathBuf),
    Missing(PathBuf),
    NotAFolder(PathBuf),
}

/// What the window shows when it refuses a URL.
impl fmt::Display for OpenUrlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotBenterm => write!(f, "benterm://open?path=... の形の URL ではありません。"),
            Self::UnknownAction(action) => write!(
                f,
                "URL の操作「{action}」は受け付けていません。受け付けるのは open だけです。"
            ),
            Self::UnknownArgument(name) => write!(
                f,
                "URL の引数「{name}」は受け付けていません。受け付けるのは path だけです。"
            ),
            Self::NoPath => write!(f, "URL に path がありません。"),
            Self::PathTwice => write!(f, "URL に path が2つあります。"),
            Self::BadPath => write!(f, "URL の path を読めませんでした。"),
            Self::NotAbsolute(path) => {
                write!(f, "{} は絶対パスではありません。", path.display())
            }
            Self::GoesUp(path) => write!(
                f,
                "{} は .. を含んでいます。.. のないパスで指定してください。",
                path.display()
            ),
            Self::Missing(path) => write!(f, "{} というフォルダーはありません。", path.display()),
            Self::NotAFolder(path) => write!(f, "{} はフォルダーではありません。", path.display()),
        }
    }
}

impl std::error::Error for OpenUrlError {}

/// The folder `url` asks to open in a new workspace, if it asks for
/// nothing else and the folder is there.
pub fn folder_to_open(url: &str) -> Result<PathBuf, OpenUrlError> {
    let path = requested_path(url)?;
    if !path.is_absolute() {
        return Err(OpenUrlError::NotAbsolute(path));
    }
    if path.components().any(|part| part == Component::ParentDir) {
        return Err(OpenUrlError::GoesUp(path));
    }
    match path.metadata() {
        Ok(metadata) if metadata.is_dir() => Ok(path),
        Ok(_) => Err(OpenUrlError::NotAFolder(path)),
        Err(_) => Err(OpenUrlError::Missing(path)),
    }
}

/// The path `url` names, before it is looked at on disk.
fn requested_path(url: &str) -> Result<PathBuf, OpenUrlError> {
    let (scheme, rest) = url.split_once(':').ok_or(OpenUrlError::NotBenterm)?;
    if !scheme.eq_ignore_ascii_case(URL_SCHEME) {
        return Err(OpenUrlError::NotBenterm);
    }
    let rest = rest.strip_prefix("//").ok_or(OpenUrlError::NotBenterm)?;
    if rest.contains('#') {
        return Err(OpenUrlError::NotBenterm);
    }
    let (action, query) = rest.split_once('?').unwrap_or((rest, ""));
    if action != OPEN {
        return Err(OpenUrlError::UnknownAction(action.to_string()));
    }
    let mut path = None;
    for argument in query.split('&').filter(|argument| !argument.is_empty()) {
        let (name, value) = match argument.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (argument, None),
        };
        if name != PATH {
            return Err(OpenUrlError::UnknownArgument(name.to_string()));
        }
        if path.is_some() {
            return Err(OpenUrlError::PathTwice);
        }
        path = Some(value);
    }
    let value = path.flatten().ok_or(OpenUrlError::NoPath)?;
    Ok(PathBuf::from(decode(value)?))
}

/// `text` with its `%XX` escapes decoded. A `+` stays a `+`.
fn decode(text: &str) -> Result<String, OpenUrlError> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = bytes
                .get(index + 1..index + 3)
                .filter(|hex| hex.iter().all(u8::is_ascii_hexdigit))
                .and_then(|hex| std::str::from_utf8(hex).ok())
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                .ok_or(OpenUrlError::BadPath)?;
            decoded.push(hex);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    let decoded = String::from_utf8(decoded).map_err(|_| OpenUrlError::BadPath)?;
    if decoded.chars().any(char::is_control) {
        return Err(OpenUrlError::BadPath);
    }
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoding_reads_escapes_in_either_case() {
        assert_eq!(decode("/a%20b%2fc%2F").unwrap(), "/a b/c/");
    }

    #[test]
    fn an_escape_is_two_hex_digits_and_no_sign() {
        assert_eq!(decode("/a%+4b"), Err(OpenUrlError::BadPath));
    }
}
