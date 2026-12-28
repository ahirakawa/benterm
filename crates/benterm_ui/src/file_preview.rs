//! What the file browser shows of a file: the start of its text, its
//! image or the first page of its PDF, or why it shows none. Files are
//! opened for reading only. No more than the start of a text is read, and
//! an image or a PDF is read whole only up to the limit of its size.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

pub use benterm_media::{Failure, Format, Image, Limits, PdfPage, Picture};
use benterm_media::{decode_image, format_of, pdf_page};

use crate::markdown::{Block, parse};

/// How many bytes of a text are read at most.
pub const PREVIEW_LIMIT: usize = 64 * 1024;

/// How large an image or a PDF is read and decoded at most.
pub const MEDIA_LIMITS: Limits = Limits::DEFAULT;

/// How many bytes the format of a file is told by.
const MARK_BYTES: u64 = 16;

/// What is shown of a file.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Text(String),
    /// The text of a Markdown file, formatted.
    Markdown(Vec<Block>),
    /// An image, made small enough to show.
    Image(Image),
    /// A page of a PDF, and the whole PDF, to draw its other pages from.
    Pdf {
        page: PdfPage,
        document: Arc<[u8]>,
    },
    /// An image or a PDF of which nothing is shown, and why.
    NotShown(Failure),
    /// A file that is not text, of which nothing is shown.
    NotText,
    /// Not a regular file, such as a folder, a device or a named pipe,
    /// which is not opened.
    NotRegularFile,
    /// Why the file could not be read.
    Unreadable(String),
}

/// A file as the browser shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    pub content: Content,
    /// The size of the whole file in bytes.
    pub size: u64,
    /// Only the start of the text is shown.
    pub truncated: bool,
}

/// Reads the first `limit` bytes of `path` and tells what to show of them,
/// or, of an image or a PDF, reads it whole and decodes it.
///
/// Only a regular file is opened, as the symbolic links lead. Opening a
/// named pipe waits until something writes to it, and opening a device
/// can wait or do something, so neither is opened.
pub fn read_preview(path: &Path, limit: usize) -> Preview {
    match std::fs::metadata(path) {
        Ok(meta) if !meta.is_file() => {
            return Preview {
                content: Content::NotRegularFile,
                size: 0,
                truncated: false,
            };
        }
        Ok(_) => {}
        Err(error) => {
            return Preview {
                content: Content::Unreadable(error.to_string()),
                size: 0,
                truncated: false,
            };
        }
    }
    read(path, limit).unwrap_or_else(|error| Preview {
        content: Content::Unreadable(error.to_string()),
        size: 0,
        truncated: false,
    })
}

/// What to show of the file at `path`. The format is told by its first
/// bytes; a file of no format shown is read as text, to `limit` bytes.
/// One byte more is read to tell whether there is more, in case the file
/// grew.
fn read(path: &Path, limit: usize) -> std::io::Result<Preview> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut bytes = Vec::new();
    (&mut file).take(MARK_BYTES).read_to_end(&mut bytes)?;
    if let Some(format) = format_of(&bytes) {
        return Ok(Preview {
            content: media(file, bytes, size, format)?,
            size,
            truncated: false,
        });
    }
    let more = (limit as u64 + 1).saturating_sub(bytes.len() as u64);
    file.take(more).read_to_end(&mut bytes)?;
    let truncated = bytes.len() > limit;
    bytes.truncate(limit);
    let content = match text_of(bytes, truncated) {
        Content::Text(text) if is_markdown(path) => Content::Markdown(parse(&text)),
        content => content,
    };
    Ok(Preview {
        content,
        size,
        truncated,
    })
}

/// The image or the first page of the PDF of `file`, of `size` bytes,
/// whose first bytes, of `format`, are `bytes`. A file over the limit is
/// read no further.
fn media(file: File, mut bytes: Vec<u8>, size: u64, format: Format) -> std::io::Result<Content> {
    let limit = MEDIA_LIMITS.file_bytes;
    if size > limit {
        return Ok(Content::NotShown(Failure::FileTooLarge { size, limit }));
    }
    let more = (limit + 1).saturating_sub(bytes.len() as u64);
    file.take(more).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Ok(Content::NotShown(Failure::FileTooLarge {
            size: bytes.len() as u64,
            limit,
        }));
    }
    let shown = if format == Format::Pdf {
        pdf_page(&bytes, 0).map(|page| Content::Pdf {
            page,
            document: bytes.into(),
        })
    } else {
        decode_image(&bytes, MEDIA_LIMITS).map(Content::Image)
    };
    Ok(shown.unwrap_or_else(Content::NotShown))
}

/// The text of `bytes`, or `NotText` if they are not UTF-8 or hold a NUL.
/// A character cut by the end of a truncated start is left out.
fn text_of(mut bytes: Vec<u8>, truncated: bool) -> Content {
    if bytes.contains(&0) {
        return Content::NotText;
    }
    match std::str::from_utf8(&bytes) {
        Ok(_) => {}
        Err(error) if truncated && error.error_len().is_none() => {
            bytes.truncate(error.valid_up_to());
        }
        Err(_) => return Content::NotText,
    }
    String::from_utf8(bytes).map_or(Content::NotText, Content::Text)
}

/// Whether `path` is named as a Markdown file.
fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["md", "markdown"]
                .iter()
                .any(|md| extension.eq_ignore_ascii_case(md))
        })
}
