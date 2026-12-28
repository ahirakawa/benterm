//! The characters a bot can have: 24 pictures of 128 by 128 pixels on a
//! clear background, in `characters/` beside this crate, put into the
//! app as they are.
//!
//! A picture is drawn again by putting a new PNG of the same name in its
//! place. A bot made without a character is given the one its name
//! picks, so the same name has the same picture.
//!
//! The sessions that are not bots have flat marks instead, in
//! [`session_mark`].

use std::sync::OnceLock;

pub mod session_mark;

/// How many pixels a side of a picture has.
pub const SIDE: u32 = 128;

/// The names of the characters, in the order the form lists them. Each
/// is the name of its PNG in `characters/`.
pub const NAMES: [&str; 24] = [
    "rice-oni",
    "plum-tengu",
    "egg-rokurokubi",
    "sausage-hitotsume",
    "cucumber-kappa",
    "tomato-chochin",
    "shiitake-karakasa",
    "inari-kitsune",
    "meatball-tanuki",
    "kamaboko-nurikabe",
    "broccoli-kodama",
    "renkon-mokumokuren",
    "norimaki-wanyudo",
    "edamame-zashiki",
    "mikan-hitodama",
    "salmon-ningyo",
    "nori-ittanmomen",
    "kuromame-azukiarai",
    "chikuwa-tsuchinoko",
    "boiled-egg-nopperabo",
    "tofu-kozo",
    "tarako-akaname",
    "shrimp-ryu",
    "apple-nekomata",
];

macro_rules! pngs {
    ($($name:literal),* $(,)?) => {
        [$(include_bytes!(concat!("../characters/", $name, ".png")) as &[u8]),*]
    };
}

/// The PNGs, in the order of [`NAMES`].
static PNGS: [&[u8]; 24] = pngs![
    "rice-oni",
    "plum-tengu",
    "egg-rokurokubi",
    "sausage-hitotsume",
    "cucumber-kappa",
    "tomato-chochin",
    "shiitake-karakasa",
    "inari-kitsune",
    "meatball-tanuki",
    "kamaboko-nurikabe",
    "broccoli-kodama",
    "renkon-mokumokuren",
    "norimaki-wanyudo",
    "edamame-zashiki",
    "mikan-hitodama",
    "salmon-ningyo",
    "nori-ittanmomen",
    "kuromame-azukiarai",
    "chikuwa-tsuchinoko",
    "boiled-egg-nopperabo",
    "tofu-kozo",
    "tarako-akaname",
    "shrimp-ryu",
    "apple-nekomata",
];

static PICTURES: [OnceLock<Picture>; 24] = [const { OnceLock::new() }; 24];

/// A character: its name and its picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Character {
    index: usize,
}

/// The pixels of a picture, row by row from the top, four bytes each:
/// red, green, blue and how solid it is, the color not multiplied by
/// it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Picture {
    /// How solid the pixel at `x`, `y` is, from 0 for clear to 255.
    pub fn alpha(&self, x: u32, y: u32) -> u8 {
        self.rgba[((y * self.width + x) * 4 + 3) as usize]
    }
}

impl Character {
    /// All the characters, in the order of [`NAMES`].
    pub fn all() -> impl Iterator<Item = Self> {
        (0..NAMES.len()).map(|index| Self { index })
    }

    /// The character named `name`.
    pub fn named(name: &str) -> Option<Self> {
        NAMES
            .iter()
            .position(|known| *known == name)
            .map(|index| Self { index })
    }

    /// The character the name of a bot picks. The same name picks the
    /// same one, in every build.
    pub fn of_bot(bot: &str) -> Self {
        // FNV-1a, which does not change between builds as std's does.
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in bot.bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        Self {
            index: (hash % NAMES.len() as u64) as usize,
        }
    }

    /// The character a bot is shown with: the one its record names, or
    /// the one its name picks when the record names none that is here.
    pub fn shown(chosen: Option<&str>, bot: &str) -> Self {
        chosen
            .and_then(Self::named)
            .unwrap_or_else(|| Self::of_bot(bot))
    }

    pub fn name(self) -> &'static str {
        NAMES[self.index]
    }

    /// Its place in [`NAMES`].
    pub fn index(self) -> usize {
        self.index
    }

    /// Its PNG, as it was put into the app.
    pub fn png(self) -> &'static [u8] {
        PNGS[self.index]
    }

    /// Its picture. A PNG that cannot be read is a picture of nothing.
    pub fn picture(self) -> &'static Picture {
        PICTURES[self.index].get_or_init(|| decode(self.png()).unwrap_or_default())
    }

    /// Its picture made `side` pixels square; see [`scaled`].
    pub fn scaled(self, side: u32) -> Vec<u8> {
        scaled(self.picture(), side)
    }

    /// The middle `share` of its picture made `side` pixels square, for
    /// a side too small for the thin lines of the whole picture; see
    /// [`middle`].
    pub fn scaled_middle(self, side: u32, share: f32) -> Vec<u8> {
        scaled(&middle(self.picture(), share), side)
    }
}

/// The square in the middle of `picture` whose sides are `share` of its
/// sides, rounded, with as much left off each side. A share of 1 or more
/// is the whole picture.
pub fn middle(picture: &Picture, share: f32) -> Picture {
    if share >= 1. {
        return picture.clone();
    }
    let width = (picture.width as f32 * share).round() as u32;
    let height = (picture.height as f32 * share).round() as u32;
    let left = (picture.width - width) / 2;
    let top = (picture.height - height) / 2;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in top..top + height {
        let start = ((y * picture.width + left) * 4) as usize;
        rgba.extend_from_slice(&picture.rgba[start..start + (width * 4) as usize]);
    }
    Picture {
        width,
        height,
        rgba,
    }
}

/// How much of each pixel of a row or a column `from` pixels long goes
/// into each pixel of one `to` pixels long: for each of these, the first
/// pixel it takes from and the share of each it takes.
fn shares(from: u32, to: u32) -> Vec<(usize, Vec<f32>)> {
    let step = from as f32 / to as f32;
    (0..to)
        .map(|at| {
            let (start, end) = (at as f32 * step, (at + 1) as f32 * step);
            let first = start.floor() as u32;
            let last = (end.ceil() as u32).min(from);
            let weights = (first..last)
                .map(|pixel| {
                    let covered = end.min((pixel + 1) as f32) - start.max(pixel as f32);
                    covered.max(0.)
                })
                .collect();
            (first as usize, weights)
        })
        .collect()
}

/// `picture` made `side` pixels square, as RGBA in the form of
/// [`Picture::rgba`]. Each of its pixels is the mean of the part of the
/// picture it covers, so an edge is blended over one pixel at most, and
/// a clear pixel next to a solid one does not darken it.
pub fn scaled(picture: &Picture, side: u32) -> Vec<u8> {
    let (width, height) = (picture.width, picture.height);
    if width == side && height == side {
        return picture.rgba.clone();
    }
    let mut out = vec![0; (side * side * 4) as usize];
    if width == 0 || height == 0 || side == 0 {
        return out;
    }
    let (columns, rows) = (shares(width, side), shares(height, side));
    for (y, (top, row_weights)) in rows.iter().enumerate() {
        for (x, (left, column_weights)) in columns.iter().enumerate() {
            // The colors multiplied by how solid they are, so that a
            // clear pixel adds nothing to the color.
            let mut sum = [0f32; 4];
            let mut total = 0f32;
            for (dy, row_weight) in row_weights.iter().enumerate() {
                for (dx, column_weight) in column_weights.iter().enumerate() {
                    let weight = row_weight * column_weight;
                    let at = (((top + dy) * width as usize) + left + dx) * 4;
                    let pixel = &picture.rgba[at..at + 4];
                    let alpha = f32::from(pixel[3]) / 255.;
                    for channel in 0..3 {
                        sum[channel] += f32::from(pixel[channel]) * alpha * weight;
                    }
                    sum[3] += alpha * weight;
                    total += weight;
                }
            }
            let at = (y * side as usize + x) * 4;
            let alpha = sum[3] / total;
            if alpha > 0. {
                for channel in 0..3 {
                    out[at + channel] = (sum[channel] / sum[3]).round().clamp(0., 255.) as u8;
                }
            }
            out[at + 3] = (alpha * 255.).round().clamp(0., 255.) as u8;
        }
    }
    out
}

/// The pixels of the PNG `bytes`.
pub fn decode(bytes: &[u8]) -> Result<Picture, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|error| error.to_string())?;
    let mut buffer = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or("the picture is too big")?
    ];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|error| error.to_string())?;
    let channels = info.color_type.samples();
    let rgba = buffer[..info.buffer_size()]
        .chunks_exact(channels)
        .flat_map(|pixel| match *pixel {
            [gray] => [gray, gray, gray, 255],
            [gray, alpha] => [gray, gray, gray, alpha],
            [r, g, b] => [r, g, b, 255],
            [r, g, b, alpha] => [r, g, b, alpha],
            _ => [0; 4],
        })
        .collect();
    Ok(Picture {
        width: info.width,
        height: info.height,
        rgba,
    })
}
