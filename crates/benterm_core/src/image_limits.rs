//! How much of the images a program sends is read and kept. A program,
//! or a file that is only shown, can send anything, so every size is
//! limited before memory is taken for it.

/// The most bytes of one image sequence (`ESC _ G ... ESC \`), control
/// data and payload together, that are read. A longer one is refused.
pub const APC_BYTES: usize = 4 * 1024 * 1024;

/// The most bytes of one image sent in parts, all parts together, before
/// they are unpacked.
pub const TRANSFER_BYTES: usize = 16 * 1024 * 1024;

/// The most pixels an image has on each side.
pub const IMAGE_SIDE: u32 = 10_000;

/// The most bytes the pixels of one image take once unpacked, at four
/// bytes a pixel.
pub const IMAGE_BYTES: usize = 64 * 1024 * 1024;

/// The most bytes of pixels one screen keeps. Beyond it the oldest images
/// are dropped.
pub const SCREEN_IMAGE_BYTES: usize = 32 * 1024 * 1024;

/// The most images one screen keeps. Beyond it the oldest are dropped.
pub const SCREEN_IMAGES: usize = 256;

/// The most placements one screen keeps. Beyond it the oldest are
/// dropped.
pub const SCREEN_PLACEMENTS: usize = 1024;

/// The most columns and rows one placement covers. The cursor goes down
/// a row at a time past an image, so a short command must not ask for
/// much more of that than output of its length could.
pub const PLACEMENT_CELLS: u32 = 1_000;

/// Adds to `buffer` as much of `bytes` as leaves it no longer than
/// `limit`, without taking more memory than `limit`. Returns whether all
/// of `bytes` went in.
pub(crate) fn push_within(buffer: &mut Vec<u8>, bytes: &[u8], limit: usize) -> bool {
    let room = limit.saturating_sub(buffer.len());
    let taken = bytes.len().min(room);
    if buffer.capacity() - buffer.len() < taken {
        // A `Vec` left to itself doubles, which may pass the limit.
        let wanted = (buffer.capacity() * 2).max(buffer.len() + taken).min(limit);
        buffer.reserve_exact(wanted - buffer.len());
    }
    buffer.extend_from_slice(&bytes[..taken]);
    taken == bytes.len()
}
