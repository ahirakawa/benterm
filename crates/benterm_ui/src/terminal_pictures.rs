//! The pictures the terminals draw their images with, held for all the
//! panes of the app together within [`PICTURE_BYTES`].

use std::collections::HashMap;
use std::sync::Arc;

use benterm_core::Image;
use benterm_terminal::{PICTURE_BYTES, PictureBudget};
use gpui::{App, Global, RenderImage, Window};

struct Pictures {
    budget: PictureBudget,
    /// By the pane that draws them and the key of their image.
    made: HashMap<(u64, u64), Arc<RenderImage>>,
}

impl Default for Pictures {
    fn default() -> Self {
        Self {
            budget: PictureBudget::new(PICTURE_BYTES),
            made: HashMap::new(),
        }
    }
}

impl Global for Pictures {}

/// A new frame is being drawn: a picture not drawn in it belongs to a
/// pane that is not on view.
pub(crate) fn frame_drawn(cx: &mut App) {
    if cx.has_global::<Pictures>() && !cx.global::<Pictures>().made.is_empty() {
        cx.global_mut::<Pictures>().budget.frame_drawn();
    }
}

/// The picture of `image` that pane `owner` draws in this frame. `None`
/// when it does not fit beside the pictures drawn in this frame.
pub(crate) fn draw(
    owner: u64,
    image: &Image,
    window: &mut Window,
    cx: &mut App,
) -> Option<Arc<RenderImage>> {
    let pictures = cx.default_global::<Pictures>();
    let id = (owner, image.key);
    let dropped = pictures.budget.draw(owner, image.key, image.pixels.len())?;
    let gone: Vec<_> = dropped
        .into_iter()
        .filter_map(|id| pictures.made.remove(&id))
        .collect();
    let picture = match pictures.made.get(&id) {
        Some(picture) => Some(picture.clone()),
        None => match make(image) {
            Some(picture) => {
                pictures.made.insert(id, picture.clone());
                Some(picture)
            }
            None => {
                pictures.budget.forget(owner, image.key);
                None
            }
        },
    };
    for old in gone {
        cx.drop_image(old, Some(window));
    }
    picture
}

/// Drops the pictures of `owner` of the images of `keys`.
pub(crate) fn forget(
    owner: u64,
    keys: impl IntoIterator<Item = u64>,
    window: Option<&mut Window>,
    cx: &mut App,
) {
    if !cx.has_global::<Pictures>() {
        return;
    }
    let pictures = cx.global_mut::<Pictures>();
    let gone: Vec<_> = keys
        .into_iter()
        .filter_map(|key| {
            pictures.budget.forget(owner, key);
            pictures.made.remove(&(owner, key))
        })
        .collect();
    let mut window = window;
    for old in gone {
        cx.drop_image(old, window.as_deref_mut());
    }
}

/// Drops every picture of `owner`, whose pane is gone.
pub(crate) fn forget_owner(owner: u64, cx: &mut App) {
    if !cx.has_global::<Pictures>() {
        return;
    }
    let pictures = cx.global_mut::<Pictures>();
    let keys = pictures.budget.forget_owner(owner);
    let gone: Vec<_> = keys
        .into_iter()
        .filter_map(|key| pictures.made.remove(&(owner, key)))
        .collect();
    for old in gone {
        cx.drop_image(old, None);
    }
}

/// The pixels of `image` in the order the GPU takes them.
fn make(image: &Image) -> Option<Arc<RenderImage>> {
    let mut bgra = image.pixels.to_vec();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let buffer = ::image::RgbaImage::from_raw(image.width, image.height, bgra)?;
    Some(Arc::new(RenderImage::new([::image::Frame::new(buffer)])))
}
