//! The size of the terminal's text as the keys change it, over the size
//! the config gives. Nothing of it is written to the file: it lasts as
//! long as the app.

use crate::schema::FONT_SIZE_RANGE;

/// How much one press of a key changes the size, in points.
const FONT_SIZE_STEP: f32 = 1.;

/// The size of the config and the size the keys have made of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontZoom {
    configured: f32,
    size: f32,
}

impl FontZoom {
    /// At the size of the config.
    pub fn new(configured: f32) -> Self {
        Self {
            configured,
            size: configured,
        }
    }

    /// The size to draw with.
    pub fn size(&self) -> f32 {
        self.size
    }

    /// A step larger, up to the upper limit. Returns whether it changed.
    pub fn larger(&mut self) -> bool {
        let (_, max) = FONT_SIZE_RANGE;
        // Never smaller, should the size already be over the limit.
        self.set((self.size + FONT_SIZE_STEP).min(max).max(self.size))
    }

    /// A step smaller, down to the lower limit. Returns whether it
    /// changed.
    pub fn smaller(&mut self) -> bool {
        let (min, _) = FONT_SIZE_RANGE;
        self.set((self.size - FONT_SIZE_STEP).max(min).min(self.size))
    }

    /// Back to the size of the config. Returns whether it changed.
    pub fn reset(&mut self) -> bool {
        self.set(self.configured)
    }

    /// Takes the size of a config read again: the size of the keys stays
    /// while the config's is the same, and gives way to another one.
    pub fn follow(&mut self, configured: f32) {
        if configured != self.configured {
            *self = Self::new(configured);
        }
    }

    fn set(&mut self, size: f32) -> bool {
        let changed = size != self.size;
        self.size = size;
        changed
    }
}
