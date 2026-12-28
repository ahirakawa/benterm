//! The images each screen keeps and where they are placed, and what a
//! command of the kitty graphics protocol does to them.

use std::ops::Range;
use std::sync::Arc;

use crate::apc::Apc;
use crate::image_limits::{
    PLACEMENT_CELLS, SCREEN_IMAGE_BYTES, SCREEN_IMAGES, SCREEN_PLACEMENTS, TRANSFER_BYTES,
    push_within,
};
use crate::kitty::{
    self, BAD_COMMAND, Command, NO_IMAGE, NOT_DIRECT, NOT_SUPPORTED, Refusal, TOO_LARGE,
};

/// An image a program sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// A number no other image of the same terminal ever has, so that
    /// what is made from the pixels can be kept by it.
    pub key: u64,
    pub width: u32,
    pub height: u32,
    /// Four bytes a pixel, red, green, blue and alpha, row by row from
    /// the top.
    pub pixels: Arc<[u8]>,
}

/// A part of an image, in pixels from its top left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Where an image is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    /// The [`Image::key`] of the image.
    pub image: u64,
    /// The line of the top row, counted so that the first row of the
    /// screen is line
    /// [`images_top_line`](crate::AlacrittyCore::images_top_line). A line
    /// above that has left the screen.
    pub line: u64,
    /// The leftmost column, from 0.
    pub col: u16,
    /// How many columns and rows the image covers.
    pub cols: u32,
    pub rows: u32,
    /// Whether the program named the columns or the rows, so that the
    /// part of the image is stretched over all of them. Otherwise it is
    /// drawn pixel for pixel from `offset` in the first cell.
    pub scaled: bool,
    /// The part of the image that is shown.
    pub source: ImageRect,
    /// Where in its first cell the image starts, in pixels.
    pub offset: (u32, u32),
    /// Below zero the image is under the text.
    pub z: i32,
}

impl Placement {
    fn lines(&self) -> Range<u64> {
        self.line..self.line + u64::from(self.rows)
    }

    fn on_lines(&self, lines: &Range<u64>) -> bool {
        let own = self.lines();
        // No rows are no rows of this placement either.
        !lines.is_empty() && own.start < lines.end && lines.start < own.end
    }

    fn on_col(&self, col: u32) -> bool {
        let start = u32::from(self.col);
        (start..start + self.cols).contains(&col)
    }
}

struct Kept {
    /// The id the program gave the image, or 0.
    id: u32,
    image: Image,
}

struct Placed {
    /// The id the program gave the placement, or 0.
    id: u32,
    shown: Placement,
}

/// The images and the placements of one screen, oldest first.
#[derive(Default)]
struct Store {
    images: Vec<Kept>,
    placements: Vec<Placed>,
    /// The bytes of pixels of all the images.
    bytes: usize,
    /// How often what is kept changed.
    generation: u64,
    /// The line of the first row of the screen, where the core does not
    /// count the rows that leave it.
    top: u64,
}

impl Store {
    fn key_of(&self, id: u32) -> Option<u64> {
        let kept = self.images.iter().find(|kept| id != 0 && kept.id == id)?;
        Some(kept.image.key)
    }

    fn image(&self, key: u64) -> Option<&Image> {
        let kept = self.images.iter().find(|kept| kept.image.key == key)?;
        Some(&kept.image)
    }

    /// Keeps `image` in place of the one with the same id, and drops the
    /// oldest images until it fits.
    fn add(&mut self, id: u32, image: Image) {
        if let Some(key) = self.key_of(id) {
            self.remove_image(key);
        }
        while self.images.len() >= SCREEN_IMAGES
            || self.bytes + image.pixels.len() > SCREEN_IMAGE_BYTES
        {
            let Some(oldest) = self.images.first() else {
                break;
            };
            self.remove_image(oldest.image.key);
        }
        self.bytes += image.pixels.len();
        self.images.push(Kept { id, image });
        self.generation += 1;
    }

    fn remove_image(&mut self, key: u64) {
        self.placements.retain(|placed| placed.shown.image != key);
        self.images.retain(|kept| {
            let keep = kept.image.key != key;
            if !keep {
                self.bytes -= kept.image.pixels.len();
            }
            keep
        });
        self.generation += 1;
    }

    /// Adds a placement, in place of the one of the same image with the
    /// same id, and drops the oldest placements beyond the limit.
    fn place(&mut self, id: u32, shown: Placement) {
        self.placements
            .retain(|placed| id == 0 || placed.id != id || placed.shown.image != shown.image);
        let room = SCREEN_PLACEMENTS - 1;
        if self.placements.len() > room {
            self.placements.drain(..self.placements.len() - room);
        }
        self.placements.push(Placed { id, shown });
        self.generation += 1;
    }

    /// Removes the placements `gone` is true of. With `free`, the images
    /// they were of go too, unless another placement shows them.
    fn remove(&mut self, free: bool, gone: impl Fn(&Placed) -> bool) {
        let mut freed = Vec::new();
        self.placements.retain(|placed| {
            let gone = gone(placed);
            if gone {
                freed.push(placed.shown.image);
            }
            !gone
        });
        if freed.is_empty() {
            return;
        }
        self.generation += 1;
        if free {
            for key in freed {
                self.remove_unplaced(key);
            }
        }
    }

    fn remove_unplaced(&mut self, key: u64) {
        if !self
            .placements
            .iter()
            .any(|placed| placed.shown.image == key)
        {
            self.remove_image(key);
        }
    }

    /// Drops the images no program can name and no placement shows.
    fn sweep(&mut self) {
        let unnamed: Vec<u64> = self
            .images
            .iter()
            .filter(|kept| kept.id == 0)
            .map(|kept| kept.image.key)
            .collect();
        for key in unnamed {
            self.remove_unplaced(key);
        }
    }

    fn clear(&mut self) {
        if !self.images.is_empty() || !self.placements.is_empty() {
            self.generation += 1;
        }
        self.images.clear();
        self.placements.clear();
        self.bytes = 0;
    }
}

/// An image whose parts are still coming.
struct Transfer {
    command: Command,
    /// The parts so far, or why the image is refused once the last part
    /// has come.
    data: Result<Vec<u8>, Refusal>,
}

/// Where the cursor and the screen are when a command is run.
pub(crate) struct At {
    /// The line of the first row of the screen, if the core counts the
    /// rows that leave it. Otherwise the images do, as far as they can.
    pub(crate) top: Option<u64>,
    pub(crate) row: u16,
    pub(crate) col: u16,
    /// How many rows the screen has.
    pub(crate) rows: u16,
}

/// What the core does after a command.
#[derive(Default)]
pub(crate) struct Outcome {
    /// What the program is answered.
    pub(crate) reply: Option<Vec<u8>>,
    /// An image was placed and the cursor goes past it: down this many
    /// rows, scrolling at the bottom, and to this column.
    pub(crate) cursor: Option<(u32, u32)>,
}

/// All the images of one terminal.
#[derive(Default)]
pub(crate) struct Images {
    /// The width and the height of a cell in pixels. Until they are
    /// known, no image is read.
    cell: Option<(u32, u32)>,
    /// The main screen and the alternate one.
    stores: [Store; 2],
    alternate: bool,
    /// How often the screen in use changed.
    switches: u64,
    transfer: Option<Transfer>,
    next_key: u64,
    /// The rows up to this line were known to be dropped.
    evicted: u64,
}

impl Images {
    pub(crate) fn set_cell(&mut self, cell: Option<(u32, u32)>) {
        self.cell = cell;
    }

    pub(crate) fn cell(&self) -> Option<(u32, u32)> {
        self.cell
    }

    /// Whether the screen in use shows any image.
    pub(crate) fn any_placed(&self) -> bool {
        !self.shown_store().placements.is_empty()
    }

    fn store(&mut self) -> &mut Store {
        &mut self.stores[usize::from(self.alternate)]
    }

    fn shown_store(&self) -> &Store {
        &self.stores[usize::from(self.alternate)]
    }

    pub(crate) fn generation(&self) -> u64 {
        self.stores[0].generation + self.stores[1].generation + self.switches
    }

    pub(crate) fn placements(&self) -> Vec<Placement> {
        let placements = self.shown_store().placements.iter();
        placements.map(|placed| placed.shown.clone()).collect()
    }

    pub(crate) fn image(&self, key: u64) -> Option<Image> {
        self.shown_store().image(key).cloned()
    }

    /// The line of the first row of the screen in use, where the images
    /// count it.
    pub(crate) fn top(&self) -> u64 {
        self.shown_store().top
    }

    /// The bytes held: the pixels of both screens and the parts of an
    /// image that is still coming.
    pub(crate) fn held(&self) -> usize {
        let coming = self.transfer.as_ref().and_then(|t| t.data.as_ref().ok());
        self.stores[0].bytes + self.stores[1].bytes + coming.map_or(0, Vec::capacity)
    }

    /// Tells which screen is in use. The alternate screen is empty each
    /// time it is entered, and so are its images.
    pub(crate) fn switch(&mut self, alternate: bool) {
        if self.alternate != alternate {
            self.alternate = alternate;
            self.switches += 1;
            self.stores[1].clear();
            self.stores[1].top = 0;
        }
    }

    /// Drops the placements of the main screen whose rows were all
    /// dropped from the scrollback: the rows above line `kept_from`.
    pub(crate) fn evict(&mut self, kept_from: u64) {
        if std::mem::replace(&mut self.evicted, kept_from) != kept_from {
            let store = &mut self.stores[0];
            store.remove(false, |placed| placed.shown.lines().end <= kept_from);
            store.sweep();
        }
    }

    /// The screen in use scrolled up by `rows` that the core does not
    /// count.
    pub(crate) fn scrolled(&mut self, rows: u64) {
        let store = self.store();
        store.top += rows;
        let top = store.top;
        store.remove(false, |placed| placed.shown.lines().end <= top);
        store.sweep();
    }

    /// Drops the placements on `lines` of the screen in use, which are
    /// erased.
    pub(crate) fn erase(&mut self, lines: Range<u64>) {
        let store = self.store();
        store.remove(false, |placed| placed.shown.on_lines(&lines));
        store.sweep();
    }

    /// Drops everything, as a full reset does.
    pub(crate) fn reset(&mut self) {
        self.transfer = None;
        for store in &mut self.stores {
            store.clear();
        }
    }

    /// Runs the command of an image sequence that has ended.
    pub(crate) fn run(&mut self, apc: Apc, at: &At) -> Outcome {
        let Some(cell) = self.cell else {
            return Outcome::default();
        };
        let (control, payload) = match apc.body.iter().position(|&byte| byte == b';') {
            Some(end) => (&apc.body[..end], &apc.body[end + 1..]),
            None => (&apc.body[..], &[][..]),
        };
        let Some(part) = kitty::parse(control) else {
            // Nothing in it can be gone by, not even whom to answer.
            self.transfer = None;
            return Outcome::default();
        };
        let data = if apc.cut {
            Err(TOO_LARGE)
        } else {
            kitty::decoded(payload)
        };

        let (command, data) = match self.transfer.take() {
            // Every command is a part of the image until the last part.
            Some(mut transfer) => {
                transfer.add(data);
                if part.more {
                    self.transfer = Some(transfer);
                    return Outcome::default();
                }
                (transfer.command, transfer.data)
            }
            None if part.more && matches!(part.action, b't' | b'T' | b'q') => {
                let mut transfer = Transfer {
                    // What is refused anyway keeps no parts.
                    data: sendable(&part).map(|()| Vec::new()),
                    command: part,
                };
                transfer.add(data);
                self.transfer = Some(transfer);
                return Outcome::default();
            }
            None => (part, data),
        };

        let mut outcome = Outcome::default();
        let result = match command.action {
            b't' | b'T' | b'q' => data
                .and_then(|data| self.send(&command, &data, cell, at))
                .map(|cursor| outcome.cursor = cursor),
            b'p' => self
                .put(&command, cell, at)
                .map(|cursor| outcome.cursor = cursor),
            b'd' => {
                self.delete(&command, at);
                return outcome;
            }
            // `f`, `a` and `c` are for animation.
            b'f' | b'a' | b'c' => Err(NOT_SUPPORTED),
            _ => Err(BAD_COMMAND),
        };
        self.store().sweep();
        outcome.reply = reply(&command, result);
        outcome
    }

    /// `a=t`, `a=T` and `a=q`: reads the image, and keeps it unless it
    /// was only asked whether it can be read.
    fn send(
        &mut self,
        command: &Command,
        data: &[u8],
        cell: (u32, u32),
        at: &At,
    ) -> Result<Option<(u32, u32)>, Refusal> {
        sendable(command)?;
        let query = command.action == b'q';
        // One image larger than all a screen keeps would drop every
        // other image and still not fit.
        let most = if query {
            usize::MAX
        } else {
            SCREEN_IMAGE_BYTES
        };
        let pixels = kitty::pixels(command, data, most)?;
        if query {
            return Ok(None);
        }
        let key = self.next_key;
        let placement = (command.action == b'T')
            .then(|| self.placement(command, key, (pixels.width, pixels.height), cell, at))
            .transpose()?;
        self.next_key += 1;
        let image = Image {
            key,
            width: pixels.width,
            height: pixels.height,
            pixels: Arc::from(pixels.rgba),
        };
        self.store().add(command.id, image);
        Ok(placement.and_then(|shown| self.place(command, shown)))
    }

    /// `a=p`: places an image that was sent before.
    fn put(
        &mut self,
        command: &Command,
        cell: (u32, u32),
        at: &At,
    ) -> Result<Option<(u32, u32)>, Refusal> {
        if command.unsupported {
            return Err(NOT_SUPPORTED);
        }
        let store = self.shown_store();
        let image = store
            .key_of(command.id)
            .and_then(|key| store.image(key))
            .ok_or(NO_IMAGE)?;
        let size = (image.width, image.height);
        let shown = self.placement(command, image.key, size, cell, at)?;
        Ok(self.place(command, shown))
    }

    /// Keeps a placement, and tells where the cursor goes.
    fn place(&mut self, command: &Command, shown: Placement) -> Option<(u32, u32)> {
        let cursor = (shown.rows - 1, u32::from(shown.col) + shown.cols);
        self.store().place(command.placement, shown);
        (!command.cursor_stays).then_some(cursor)
    }

    /// The placement `command` asks for, of an image of `size` pixels, at
    /// the cursor.
    fn placement(
        &self,
        command: &Command,
        image: u64,
        size: (u32, u32),
        cell: (u32, u32),
        at: &At,
    ) -> Result<Placement, Refusal> {
        let (x, y) = (command.x, command.y);
        if x >= size.0 || y >= size.1 {
            return Err(BAD_COMMAND);
        }
        let rest = (size.0 - x, size.1 - y);
        let width = if command.w == 0 {
            rest.0
        } else {
            command.w.min(rest.0)
        };
        let height = if command.h == 0 {
            rest.1
        } else {
            command.h.min(rest.1)
        };
        let offset = (command.x_offset, command.y_offset);
        if offset.0 >= cell.0 || offset.1 >= cell.1 {
            return Err(BAD_COMMAND);
        }
        if command.cols > PLACEMENT_CELLS || command.rows > PLACEMENT_CELLS {
            return Err(BAD_COMMAND);
        }
        // In 64 bits none of these products comes near overflowing.
        let (width64, height64) = (u64::from(width), u64::from(height));
        let (cell_w, cell_h) = (u64::from(cell.0), u64::from(cell.1));
        let (cols, rows) = match (u64::from(command.cols), u64::from(command.rows)) {
            (0, 0) => (
                (u64::from(offset.0) + width64).div_ceil(cell_w),
                (u64::from(offset.1) + height64).div_ceil(cell_h),
            ),
            // One of them keeps the shape of the image.
            (cols, 0) => (cols, (height64 * cols * cell_w).div_ceil(width64 * cell_h)),
            (0, rows) => ((width64 * rows * cell_h).div_ceil(height64 * cell_w), rows),
            given => given,
        };
        let cells = |count: u64| count.clamp(1, u64::from(PLACEMENT_CELLS)) as u32;
        Ok(Placement {
            image,
            line: self.top_at(at) + u64::from(at.row),
            col: at.col,
            cols: cells(cols),
            rows: cells(rows),
            scaled: command.cols != 0 || command.rows != 0,
            source: ImageRect {
                x,
                y,
                width,
                height,
            },
            offset,
            z: command.z,
        })
    }

    fn top_at(&self, at: &At) -> u64 {
        at.top.unwrap_or_else(|| self.top())
    }

    /// `a=d`: removes placements, and with a capital letter the images
    /// that are left without one.
    fn delete(&mut self, command: &Command, at: &At) {
        let free = command.delete.is_ascii_uppercase();
        let top = self.top_at(at);
        // Cells are counted from 1.
        let line_of = |row: u32| row.checked_sub(1).map(|row| top + u64::from(row));
        let col = command.x.checked_sub(1);
        let (id, placement, z) = (command.id, command.placement, command.z);
        let image = self.shown_store().key_of(id);
        let store = self.store();
        match command.delete.to_ascii_lowercase() {
            b'a' => {
                let screen = top..top + u64::from(at.rows);
                store.remove(free, |placed| placed.shown.on_lines(&screen));
            }
            b'i' => {
                let Some(image) = image else {
                    return;
                };
                store.remove(free, |placed| {
                    placed.shown.image == image && (placement == 0 || placed.id == placement)
                });
                if free {
                    store.remove_unplaced(image);
                }
            }
            b'c' => {
                let line = top + u64::from(at.row);
                let col = u32::from(at.col);
                store.remove(free, |placed| {
                    placed.shown.lines().contains(&line) && placed.shown.on_col(col)
                });
            }
            b'p' => {
                let (Some(line), Some(col)) = (line_of(command.y), col) else {
                    return;
                };
                store.remove(free, |placed| {
                    placed.shown.lines().contains(&line) && placed.shown.on_col(col)
                });
            }
            b'x' => {
                let Some(col) = col else {
                    return;
                };
                store.remove(free, |placed| placed.shown.on_col(col));
            }
            b'y' => {
                let Some(line) = line_of(command.y) else {
                    return;
                };
                store.remove(free, |placed| placed.shown.lines().contains(&line));
            }
            b'z' => store.remove(free, |placed| placed.shown.z == z),
            // By image number, by range of ids, by cell and z, and of
            // animation frames.
            _ => {}
        }
        store.sweep();
    }
}

impl Transfer {
    /// Adds a part, unless the image is refused already. The parts
    /// together hold no more than [`TRANSFER_BYTES`].
    fn add(&mut self, part: Result<Vec<u8>, Refusal>) {
        let Ok(data) = &mut self.data else {
            return;
        };
        self.data = match part {
            Ok(part) if push_within(data, &part, TRANSFER_BYTES) => return,
            Ok(_) => Err(TOO_LARGE),
            Err(refusal) => Err(refusal),
        };
    }
}

/// Whether the image of `command` is one that is read at all.
fn sendable(command: &Command) -> Result<(), Refusal> {
    match command.medium {
        b'd' => {}
        // A file, a temporary file and shared memory. None is opened.
        b'f' | b't' | b's' => return Err(NOT_DIRECT),
        _ => return Err(BAD_COMMAND),
    }
    if command.unsupported {
        return Err(NOT_SUPPORTED);
    }
    Ok(())
}

/// The answer to a command, if the program named an image to answer
/// about and did not ask for silence. It holds the ids, which are
/// numbers, and a fixed text.
fn reply<T>(command: &Command, result: Result<T, Refusal>) -> Option<Vec<u8>> {
    if command.id == 0 {
        return None;
    }
    let text = match result {
        Ok(_) if command.quiet == 0 => "OK",
        Err(refusal) if command.quiet < 2 => refusal,
        _ => return None,
    };
    let placed = matches!(command.action, b'T' | b'p') && command.placement != 0;
    let placement = if placed {
        format!(",p={}", command.placement)
    } else {
        String::new()
    };
    Some(format!("\x1b_Gi={}{placement};{text}\x1b\\", command.id).into_bytes())
}
