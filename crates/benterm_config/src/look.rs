//! The corners, gaps, lines and card colors of the mock of 2026-12-26
//! (`mock/real-2026-12-26/r1.html`), for the parts made from it on.
//!
//! Nothing drawn before it reads these: its corners, gaps and lines stay
//! where they are written. The file has no keys for them. The card
//! colors are made from the palette, so the built-in themes and the
//! colors the user writes reach them.

use crate::color::Rgba;
use crate::schema::Palette;

/// Sizes in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    /// The buttons and icons of a header (`.pbtn`, `.ico`).
    pub radius_small: f32,
    /// What sits inside a card, such as its terminal (`.tbody`).
    pub radius_inset: f32,
    /// A row of a list (`.lrow`, `.pr`).
    pub radius_row: f32,
    /// A card, a pane and a workspace of the shelf (`.chip`, `.pane`).
    pub radius_card: f32,
    /// What floats over the window (`.fl`).
    pub radius_float: f32,
    /// More than half the height of what it rounds, which makes its ends
    /// round (`.pill`).
    pub radius_pill: f32,
    /// Between a card and what is inside it.
    pub space_small: f32,
    /// Between cards, and between the panes and the window.
    pub space: f32,
    /// Inside a row, from its edge to its text.
    pub space_large: f32,
    /// The border of a card or a pane.
    pub line: f32,
    /// The border of what is small, such as an icon.
    pub line_thin: f32,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            radius_small: 7.,
            radius_inset: 10.,
            radius_row: 12.,
            radius_card: 14.,
            radius_float: 18.,
            radius_pill: 999.,
            space_small: 4.,
            space: 8.,
            space_large: 12.,
            line: 2.,
            line_thin: 1.5,
        }
    }
}

/// The colors of a card (`--card` and `--line` of the mock), and of the
/// disc behind the picture of a bot (`--yk` and `--ykl`), and of the
/// record of a workspace on the rack (`--disc` and `--groove`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardColors {
    /// Lighter than the background in both appearances.
    pub face: Rgba,
    pub border: Rgba,
    /// Unbleached, light in both appearances, so that the dark lines of
    /// a picture stand out on a dark theme too.
    pub disc: Rgba,
    pub disc_border: Rgba,
    /// Lighter than a dark background and darker than a light one, so
    /// that the round of the record is seen on the rack.
    pub record: Rgba,
    /// The thin line around the record.
    pub record_rim: Rgba,
    /// The light rings of the record's grooves, mostly clear.
    pub groove: Rgba,
}

impl CardColors {
    pub fn from_palette(palette: &Palette) -> Self {
        // On a light background the raised surface of the palette is
        // darker than it, and the mock's cards are white.
        let light = is_light(palette.background);
        let face = if light {
            Rgba::rgb(0xff, 0xff, 0xff)
        } else {
            palette.elevated
        };
        let (disc, disc_border) = if light {
            (Rgba::rgb(0xf6, 0xef, 0xe2), Rgba::rgb(0xe0, 0xd2, 0xb8))
        } else {
            (
                Rgba::rgb(0xf4, 0xec, 0xdc),
                Rgba {
                    r: 0xff,
                    g: 0xff,
                    b: 0xff,
                    a: 0x29,
                },
            )
        };
        let (record, record_rim, groove_alpha) = if light {
            (
                Rgba::rgb(0x4a, 0x43, 0x60),
                Rgba::rgb(0x1c, 0x18, 0x26),
                0x1c,
            )
        } else {
            (
                Rgba::rgb(0x6a, 0x62, 0x90),
                Rgba::rgb(0xb4, 0xad, 0xd6),
                0x24,
            )
        };
        Self {
            face,
            border: palette.border,
            disc,
            disc_border,
            record,
            record_rim,
            groove: Rgba {
                r: 0xff,
                g: 0xff,
                b: 0xff,
                a: groove_alpha,
            },
        }
    }
}

/// The same test as the one the UI makes of its surfaces.
fn is_light(c: Rgba) -> bool {
    0.299 * f32::from(c.r) + 0.587 * f32::from(c.g) + 0.114 * f32::from(c.b) > 140.
}
