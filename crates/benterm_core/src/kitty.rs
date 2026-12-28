//! The commands of the kitty graphics protocol: what the control data of
//! one says, and the pixels its payload holds.
//!
//! Nothing here opens a file, and no answer holds anything the program
//! sent: an answer that echoed a name or a payload would let whoever
//! wrote those bytes type into the terminal.

use std::borrow::Cow;
use std::io::Cursor;

use base64::Engine;
use base64::alphabet::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use image::{ImageError, ImageFormat, ImageReader};
use miniz_oxide::inflate::{TINFLStatus, decompress_to_vec_zlib_with_limit};

use crate::image_limits::{IMAGE_BYTES, IMAGE_SIDE, TRANSFER_BYTES};

/// The answers to a command that is refused. They are fixed texts.
pub(crate) type Refusal = &'static str;
pub(crate) const BAD_COMMAND: Refusal = "EINVAL:bad command";
pub(crate) const BAD_DATA: Refusal = "EINVAL:bad data";
pub(crate) const NOT_DIRECT: Refusal = "ENOTSUP:only direct transmission is supported";
pub(crate) const NOT_SUPPORTED: Refusal = "ENOTSUP:not supported";
pub(crate) const TOO_LARGE: Refusal = "EFBIG:too large";
pub(crate) const WRONG_SIZE: Refusal = "ENODATA:data does not match the size";
pub(crate) const BAD_PNG: Refusal = "EBADPNG:bad png";
pub(crate) const NO_IMAGE: Refusal = "ENOENT:no such image";

/// The control data of one command. A key that is left out has the value
/// the protocol gives it, which is zero for all numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Command {
    /// `a`: what to do.
    pub(crate) action: u8,
    /// `q`: 1 leaves out the answer `OK`, 2 leaves out errors too.
    pub(crate) quiet: u32,
    /// `f`: 24 for RGB, 32 for RGBA, 100 for PNG.
    pub(crate) format: u32,
    /// `t`: where the pixels are.
    pub(crate) medium: u8,
    /// `o=z`: the payload is compressed with zlib.
    pub(crate) compressed: bool,
    /// `m=1`: more parts of the payload follow.
    pub(crate) more: bool,
    /// `s` and `v`: the size of the image in pixels.
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// `i`: the image.
    pub(crate) id: u32,
    /// `p`: the placement.
    pub(crate) placement: u32,
    /// `x`, `y`, `w` and `h`: the part of the image that is placed. When
    /// deleting, `x` and `y` are a cell.
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) w: u32,
    pub(crate) h: u32,
    /// `X` and `Y`: where in its first cell the image starts.
    pub(crate) x_offset: u32,
    pub(crate) y_offset: u32,
    /// `c` and `r`: the columns and rows to fill.
    pub(crate) cols: u32,
    pub(crate) rows: u32,
    /// `z`: below zero the image is under the text.
    pub(crate) z: i32,
    /// `C=1`: the cursor stays where it is.
    pub(crate) cursor_stays: bool,
    /// `d`: what to delete.
    pub(crate) delete: u8,
    /// A key that is read but not acted on was given: an image number
    /// (`I`), a Unicode placeholder (`U`) or a placement relative to
    /// another (`P`, `Q`, `H`, `V`).
    pub(crate) unsupported: bool,
}

impl Default for Command {
    fn default() -> Self {
        Command {
            action: b't',
            quiet: 0,
            format: 32,
            medium: b'd',
            compressed: false,
            more: false,
            width: 0,
            height: 0,
            id: 0,
            placement: 0,
            x: 0,
            y: 0,
            w: 0,
            h: 0,
            x_offset: 0,
            y_offset: 0,
            cols: 0,
            rows: 0,
            z: 0,
            cursor_stays: false,
            delete: b'a',
            unsupported: false,
        }
    }
}

/// Reads control data (`key=value,key=value`). `None` for anything that
/// is not exactly that, or has a key or a value the protocol does not.
pub(crate) fn parse(control: &[u8]) -> Option<Command> {
    let mut command = Command::default();
    if control.is_empty() {
        return Some(command);
    }
    for item in control.split(|&byte| byte == b',') {
        let [key, b'=', value @ ..] = item else {
            return None;
        };
        let letter = || match value {
            [letter] if letter.is_ascii_alphabetic() => Some(*letter),
            _ => None,
        };
        let number = || {
            // `parse` alone would take a sign.
            let digits = value.iter().all(u8::is_ascii_digit);
            let text = std::str::from_utf8(value).ok().filter(|_| digits)?;
            text.parse::<u32>().ok()
        };
        let signed = || {
            let digits = value.strip_prefix(b"-").unwrap_or(value);
            let digits = digits.iter().all(u8::is_ascii_digit);
            let text = std::str::from_utf8(value).ok().filter(|_| digits)?;
            text.parse::<i32>().ok()
        };
        let flag = || number().filter(|&value| value <= 1).map(|value| value == 1);
        match key {
            b'a' => command.action = letter()?,
            b'q' => command.quiet = number().filter(|&quiet| quiet <= 2)?,
            b'f' => command.format = number()?,
            b't' => command.medium = letter()?,
            b'o' if letter()? == b'z' => command.compressed = true,
            b'o' => return None,
            b'm' => command.more = flag()?,
            b's' => command.width = number()?,
            b'v' => command.height = number()?,
            b'i' => command.id = number()?,
            b'p' => command.placement = number()?,
            b'x' => command.x = number()?,
            b'y' => command.y = number()?,
            b'w' => command.w = number()?,
            b'h' => command.h = number()?,
            b'X' => command.x_offset = number()?,
            b'Y' => command.y_offset = number()?,
            b'c' => command.cols = number()?,
            b'r' => command.rows = number()?,
            b'z' => command.z = signed()?,
            b'C' => command.cursor_stays = flag()?,
            b'd' => command.delete = letter()?,
            // The size and the offset of what a file holds.
            b'S' | b'O' => drop(number()?),
            b'I' | b'U' | b'P' | b'Q' => command.unsupported |= number()? != 0,
            b'H' | b'V' => command.unsupported |= signed()? != 0,
            _ => return None,
        }
    }
    Some(command)
}

/// The bytes a payload stands for, with or without padding at its end.
pub(crate) fn decoded(payload: &[u8]) -> Result<Vec<u8>, Refusal> {
    const PADDING_OR_NOT: GeneralPurpose = GeneralPurpose::new(
        &STANDARD,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    PADDING_OR_NOT.decode(payload).map_err(|_| BAD_DATA)
}

/// The pixels of an image, four bytes each, red, green, blue and alpha,
/// row by row from the top.
pub(crate) struct Pixels {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Vec<u8>,
}

/// The pixels `data` holds in the format `command` names, if they take
/// no more than `most` bytes and no more than [`IMAGE_BYTES`].
///
/// The size is known and checked before anything is unpacked: from the
/// command for raw pixels, and from the header for a PNG.
pub(crate) fn pixels(command: &Command, data: &[u8], most: usize) -> Result<Pixels, Refusal> {
    let most = most.min(IMAGE_BYTES);
    match command.format {
        24 | 32 => {
            let (width, height) = (command.width, command.height);
            if width == 0 || height == 0 {
                return Err(BAD_COMMAND);
            }
            let count = pixel_count(width, height, most)?;
            let rgb = command.format == 24;
            // No larger than `most`, which fits.
            let expected = count * if rgb { 3 } else { 4 };
            let raw = if command.compressed {
                Cow::Owned(unpacked(data, expected).map_err(|refusal| {
                    // More than the size says is not a larger image.
                    if refusal == TOO_LARGE {
                        WRONG_SIZE
                    } else {
                        refusal
                    }
                })?)
            } else {
                Cow::Borrowed(data)
            };
            // A length that is not checked would have what reads the
            // pixels run past them.
            if raw.len() != expected {
                return Err(WRONG_SIZE);
            }
            let rgba = if rgb {
                let mut rgba = Vec::with_capacity(count * 4);
                for pixel in raw.as_chunks::<3>().0 {
                    rgba.extend_from_slice(pixel);
                    rgba.push(u8::MAX);
                }
                rgba
            } else {
                raw.into_owned()
            };
            Ok(Pixels {
                width,
                height,
                rgba,
            })
        }
        100 if command.compressed => png(&unpacked(data, TRANSFER_BYTES)?, most),
        100 => png(data, most),
        _ => Err(BAD_COMMAND),
    }
}

/// How many pixels an image of this size has, if each side is within
/// [`IMAGE_SIDE`] and the pixels take no more than `most` bytes.
fn pixel_count(width: u32, height: u32, most: usize) -> Result<usize, Refusal> {
    if width > IMAGE_SIDE || height > IMAGE_SIDE {
        return Err(TOO_LARGE);
    }
    // Checked: a product that wrapped would pass for a small image.
    let count = usize::try_from(width)
        .ok()
        .zip(usize::try_from(height).ok())
        .and_then(|(width, height)| width.checked_mul(height))
        .ok_or(TOO_LARGE)?;
    let bytes = count.checked_mul(4).ok_or(TOO_LARGE)?;
    if bytes > most {
        return Err(TOO_LARGE);
    }
    Ok(count)
}

/// What `data`, compressed with zlib, unpacks to, if that is no more than
/// `most` bytes. No more memory than that is taken.
fn unpacked(data: &[u8], most: usize) -> Result<Vec<u8>, Refusal> {
    decompress_to_vec_zlib_with_limit(data, most).map_err(|error| match error.status {
        TINFLStatus::HasMoreOutput => TOO_LARGE,
        _ => BAD_DATA,
    })
}

fn png(file: &[u8], most: usize) -> Result<Pixels, Refusal> {
    // The size is at a fixed place, right after the signature: the
    // length and the name of the first chunk, then the width and the
    // height.
    let header = file
        .strip_prefix(b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR")
        .and_then(|rest| rest.first_chunk::<8>())
        .ok_or(BAD_PNG)?;
    let [w0, w1, w2, w3, h0, h1, h2, h3] = *header;
    let width = u32::from_be_bytes([w0, w1, w2, w3]);
    let height = u32::from_be_bytes([h0, h1, h2, h3]);
    let count = pixel_count(width, height, most)?;

    // The decoder is held to the same size, whatever the rest of the
    // file says.
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(width);
    limits.max_image_height = Some(height);
    limits.max_alloc = Some(IMAGE_BYTES as u64);
    let mut reader = ImageReader::with_format(Cursor::new(file), ImageFormat::Png);
    reader.limits(limits);
    let image = reader.decode().map_err(|error| match error {
        ImageError::Limits(_) => TOO_LARGE,
        _ => BAD_PNG,
    })?;
    if (image.width(), image.height()) != (width, height) {
        return Err(BAD_PNG);
    }
    let rgba = image.into_rgba8().into_raw();
    if rgba.len() != count * 4 {
        return Err(BAD_PNG);
    }
    Ok(Pixels {
        width,
        height,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_data_is_read_key_by_key() {
        let command = parse(b"a=T,f=24,s=3,v=4,i=9,z=-2,C=1,m=1,o=z,q=2").unwrap();
        assert_eq!(command.action, b'T');
        assert_eq!((command.format, command.width, command.height), (24, 3, 4));
        assert_eq!((command.id, command.z, command.quiet), (9, -2, 2));
        assert!(command.cursor_stays && command.more && command.compressed);
        assert_eq!(parse(b""), Some(Command::default()));
        assert!(parse(b"I=1").unwrap().unsupported);
        assert!(!parse(b"I=0,U=0,H=0").unwrap().unsupported);
    }

    #[test]
    fn control_data_that_is_not_well_formed_is_not_read() {
        for control in [
            &b"a"[..],
            b"a=",
            b"a=tt",
            b"a=1",
            b"aa=t",
            b"a=t,",
            b",a=t",
            b"i=+1",
            b"i=-1",
            b"i= 1",
            b"i=4294967296",
            b"z=--1",
            b"z=2147483648",
            b"m=2",
            b"q=3",
            b"o=x",
            b"C=2",
            b"k=1",
            b"i=1;",
            b"i=\xff",
        ] {
            assert_eq!(parse(control), None, "{control:?}");
        }
    }

    #[test]
    fn a_size_whose_product_does_not_fit_is_too_large() {
        assert_eq!(pixel_count(u32::MAX, u32::MAX, usize::MAX), Err(TOO_LARGE));
        assert_eq!(
            pixel_count(IMAGE_SIDE, IMAGE_SIDE, usize::MAX),
            Ok(100_000_000)
        );
        assert_eq!(pixel_count(4, 4, 63), Err(TOO_LARGE));
        assert_eq!(pixel_count(4, 4, 64), Ok(16));
    }
}
