//! The picture of a bot's character. It is made smaller in
//! `benterm_characters`, by the mean of what each pixel covers, to as
//! many pixels of the screen as it takes, and drawn one pixel of it to
//! each of the screen. GPUI's own scaling takes a few pixels of the
//! picture alone, which leaves the lines of a big picture made small
//! broken.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use benterm_characters::Character;
use gpui::{Bounds, Corners, ParentElement, RenderImage, Styled, canvas, div, point, px, size};

/// The side of the picture in the sidebar and the Needs You list, in
/// points.
pub(crate) const SIDE: f32 = 32.;

/// The side of the picture in the header of a pane, in points.
pub(crate) const HEADER_SIDE: f32 = 16.;

/// Below this side, in points, a picture is made from its middle, whose
/// lines are thick enough to read at that size.
pub(crate) const MIDDLE_BELOW: f32 = 28.;

/// How much of each side of the picture its middle is.
const MIDDLE_SHARE: f32 = 0.8;

thread_local! {
    /// The pictures made smaller, by character and by side in pixels of
    /// the screen. They are few: a side for each place and each scale of
    /// the screens.
    static MADE: RefCell<HashMap<(usize, u32, bool), Arc<RenderImage>>> =
        RefCell::new(HashMap::new());
}

/// The picture of `character`, `pixels` square, as GPUI draws it: made
/// from its middle with `middle`.
fn made(character: Character, pixels: u32, middle: bool) -> Option<Arc<RenderImage>> {
    MADE.with(|made| {
        if let Some(image) = made.borrow().get(&(character.index(), pixels, middle)) {
            return Some(image.clone());
        }
        // GPUI takes BGRA.
        let mut bgra = if middle {
            character.scaled_middle(pixels, MIDDLE_SHARE)
        } else {
            character.scaled(pixels)
        };
        for pixel in bgra.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let buffer = image::RgbaImage::from_raw(pixels, pixels, bgra)?;
        let image = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
        made.borrow_mut()
            .insert((character.index(), pixels, middle), image.clone());
        Some(image)
    })
}

/// The picture of `character`, `side` points square.
pub(crate) fn picture(character: Character, side: f32) -> gpui::Div {
    drawn(character, side, false)
}

/// The picture of `character`, `side` points square, made from its
/// middle below [`MIDDLE_BELOW`].
pub(crate) fn small_picture(character: Character, side: f32) -> gpui::Div {
    drawn(character, side, side < MIDDLE_BELOW)
}

fn drawn(character: Character, side: f32, middle: bool) -> gpui::Div {
    div().flex_none().size(px(side)).child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let scale = window.scale_factor();
                let pixels = (side * scale).round().max(1.) as u32;
                let Some(image) = made(character, pixels, middle) else {
                    return;
                };
                let left = (f32::from(bounds.origin.x) * scale).round() / scale;
                let top = (f32::from(bounds.origin.y) * scale).round() / scale;
                let at = Bounds::new(
                    point(px(left), px(top)),
                    size(px(pixels as f32 / scale), px(pixels as f32 / scale)),
                );
                let _ = window.paint_image(at, at, Corners::default(), image, 0, false);
            },
        )
        .size_full(),
    )
}
