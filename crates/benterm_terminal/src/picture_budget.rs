//! How many bytes of pictures made from the images of all the terminals
//! may be held at once, and whose go to make room for another.

/// The bytes of pictures all the panes of the app may hold together:
/// eight screens full of images at the limit of one screen
/// ([`benterm_core::image_limits::SCREEN_IMAGE_BYTES`]).
pub const PICTURE_BYTES: usize = 8 * benterm_core::image_limits::SCREEN_IMAGE_BYTES;

struct Entry {
    owner: u64,
    key: u64,
    bytes: usize,
    /// The frame the picture was last drawn in.
    drawn: u64,
}

/// The pictures that are held, each by the pane (`owner`) that draws it
/// and the key of its image.
///
/// A pane that is on view draws its pictures in every frame, so a
/// picture not drawn in the frame being drawn belongs to a pane that is
/// not on view, and goes first.
pub struct PictureBudget {
    limit: usize,
    entries: Vec<Entry>,
    bytes: usize,
    frame: u64,
}

impl PictureBudget {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            entries: Vec::new(),
            bytes: 0,
            frame: 0,
        }
    }

    /// A new frame is being drawn.
    pub fn frame_drawn(&mut self) {
        self.frame += 1;
    }

    /// The bytes of all the pictures held.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// The picture of image `key` of `owner`, of `bytes`, is drawn in
    /// this frame. Returns the pictures, as `(owner, key)`, that must be
    /// dropped to make room for it, or `None` if it does not fit without
    /// dropping a picture drawn in this frame; then nothing is dropped
    /// and the picture is not to be drawn.
    pub fn draw(&mut self, owner: u64, key: u64, bytes: usize) -> Option<Vec<(u64, u64)>> {
        let frame = self.frame;
        if let Some(entry) = self.entry_mut(owner, key) {
            entry.drawn = frame;
            return Some(Vec::new());
        }
        let mut old: Vec<&Entry> = self.entries.iter().filter(|e| e.drawn < frame).collect();
        old.sort_by_key(|entry| entry.drawn);
        let mut room = self.limit.saturating_sub(self.bytes);
        let mut dropped = Vec::new();
        for entry in old {
            if room >= bytes {
                break;
            }
            room += entry.bytes;
            dropped.push((entry.owner, entry.key));
        }
        if room < bytes {
            return None;
        }
        for &(owner, key) in &dropped {
            self.forget(owner, key);
        }
        self.bytes += bytes;
        self.entries.push(Entry {
            owner,
            key,
            bytes,
            drawn: frame,
        });
        Some(dropped)
    }

    /// The picture is no longer held.
    pub fn forget(&mut self, owner: u64, key: u64) {
        if let Some(at) = self
            .entries
            .iter()
            .position(|entry| entry.owner == owner && entry.key == key)
        {
            self.bytes -= self.entries.swap_remove(at).bytes;
        }
    }

    /// No picture of `owner` is held any longer. Returns the keys of the
    /// ones that were.
    pub fn forget_owner(&mut self, owner: u64) -> Vec<u64> {
        let mut keys = Vec::new();
        self.entries.retain(|entry| {
            let keep = entry.owner != owner;
            if !keep {
                keys.push(entry.key);
                self.bytes -= entry.bytes;
            }
            keep
        });
        keys
    }

    fn entry_mut(&mut self, owner: u64, key: u64) -> Option<&mut Entry> {
        self.entries
            .iter_mut()
            .find(|entry| entry.owner == owner && entry.key == key)
    }
}
