//! Images and PDF pages made into pixels small enough to show, from the
//! bytes of a file. The format is told by the first bytes, not the name.
//! Nothing here reads a file, runs what a file holds, follows a link or
//! asks anything of the network: images are decoded by the `image` crate,
//! and PDF pages are drawn by Core Graphics, which runs no script.

use std::fmt;
use std::io::Cursor;

use image::{DynamicImage, ImageError, ImageFormat, ImageReader};

/// The longest side, in pixels, of what is made to show. A larger image
/// or page is made smaller to fit.
pub const SHOWN_SIDE: u32 = 2048;

/// The formats that are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
    /// Only the first frame is shown.
    Gif,
    WebP,
    Pdf,
}

impl Format {
    /// The name of the format, as people write it.
    pub fn name(self) -> &'static str {
        match self {
            Format::Png => "PNG",
            Format::Jpeg => "JPEG",
            Format::Gif => "GIF",
            Format::WebP => "WebP",
            Format::Pdf => "PDF",
        }
    }

    fn image_format(self) -> Option<ImageFormat> {
        match self {
            Format::Png => Some(ImageFormat::Png),
            Format::Jpeg => Some(ImageFormat::Jpeg),
            Format::Gif => Some(ImageFormat::Gif),
            Format::WebP => Some(ImageFormat::WebP),
            Format::Pdf => None,
        }
    }
}

/// The format whose mark `start`, the first bytes of a file, begins with.
pub fn format_of(start: &[u8]) -> Option<Format> {
    if start.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(Format::Png)
    } else if start.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(Format::Jpeg)
    } else if start.starts_with(b"GIF87a") || start.starts_with(b"GIF89a") {
        Some(Format::Gif)
    } else if start.len() >= 12 && &start[..4] == b"RIFF" && &start[8..12] == b"WEBP" {
        Some(Format::WebP)
    } else if start.starts_with(b"%PDF-") {
        Some(Format::Pdf)
    } else {
        None
    }
}

/// How much is read and decoded at most, so a large file does not take
/// all the memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The size of a file, in bytes.
    pub file_bytes: u64,
    /// The width and the height of an image, each, in pixels.
    pub side: u32,
}

impl Limits {
    pub const DEFAULT: Limits = Limits {
        file_bytes: 32 * 1024 * 1024,
        side: 8192,
    };
}

impl Default for Limits {
    fn default() -> Self {
        Limits::DEFAULT
    }
}

/// Pixels to show, four bytes each, red, green, blue and alpha, row by
/// row from the top.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Picture")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("bytes", &self.rgba.len())
            .finish()
    }
}

/// An image, with its own size and the picture made to show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub format: Format,
    pub width: u32,
    pub height: u32,
    pub picture: Picture,
}

/// A page of a PDF, drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfPage {
    /// The page, from 0.
    pub index: usize,
    /// How many pages the PDF has.
    pub count: usize,
    pub picture: Picture,
}

/// Why nothing is shown of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The file is larger than the limit, and is not read.
    FileTooLarge { size: u64, limit: u64 },
    /// The image is wider or taller than the limit, and is not decoded.
    TooManyPixels { width: u32, height: u32, limit: u32 },
    /// The file starts as `format` but cannot be read as it.
    Broken { format: Format },
    /// The PDF needs a password.
    Locked,
    /// There is no page `index` in a PDF of `count` pages.
    NoSuchPage { index: usize, count: usize },
    /// The bytes are not of an image, or not of a PDF.
    NotMedia,
    /// PDF pages are drawn only on macOS.
    Unsupported,
}

/// Decodes the image of `bytes`, if it is no wider or taller than
/// `limits.side`, and makes it small enough to show.
pub fn decode_image(bytes: &[u8], limits: Limits) -> Result<Image, Failure> {
    let format = format_of(bytes).ok_or(Failure::NotMedia)?;
    let image_format = format.image_format().ok_or(Failure::NotMedia)?;
    let broken = Failure::Broken { format };
    let reader = || ImageReader::with_format(Cursor::new(bytes), image_format);
    let (width, height) = reader().into_dimensions().map_err(|_| broken.clone())?;
    let too_many = Failure::TooManyPixels {
        width,
        height,
        limit: limits.side,
    };
    if width > limits.side || height > limits.side {
        return Err(too_many);
    }
    let mut image_limits = image::Limits::default();
    image_limits.max_image_width = Some(limits.side);
    image_limits.max_image_height = Some(limits.side);
    let mut reader = reader();
    reader.limits(image_limits);
    let decoded = reader.decode().map_err(|error| match error {
        ImageError::Limits(_) => too_many,
        _ => broken,
    })?;
    Ok(Image {
        format,
        width,
        height,
        picture: shown(decoded),
    })
}

/// `image`, made to fit in `SHOWN_SIDE` square if it is larger.
fn shown(image: DynamicImage) -> Picture {
    let image = if image.width() > SHOWN_SIDE || image.height() > SHOWN_SIDE {
        image.thumbnail(SHOWN_SIDE, SHOWN_SIDE)
    } else {
        image
    };
    let rgba = image.into_rgba8();
    Picture {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    }
}

/// Draws page `index`, from 0, of the PDF of `bytes`, at twice its size
/// in points or smaller to fit in `SHOWN_SIDE` square, on white.
#[cfg(target_os = "macos")]
pub fn pdf_page(bytes: &[u8], index: usize) -> Result<PdfPage, Failure> {
    use objc2_core_foundation::{CFData, CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGColorSpace, CGContext, CGDataProvider, CGImageAlphaInfo,
        CGImageByteOrderInfo, CGPDFBox, CGPDFDocument, CGPDFPage,
    };

    if format_of(bytes) != Some(Format::Pdf) {
        return Err(Failure::NotMedia);
    }
    let broken = Failure::Broken {
        format: Format::Pdf,
    };
    let data = CFData::from_bytes(bytes);
    let provider = CGDataProvider::with_cf_data(Some(&data)).ok_or(broken.clone())?;
    let document = CGPDFDocument::with_provider(Some(&provider)).ok_or(broken.clone())?;
    if !CGPDFDocument::is_unlocked(Some(&document)) {
        return Err(Failure::Locked);
    }
    let count = CGPDFDocument::number_of_pages(Some(&document));
    if count == 0 {
        return Err(broken);
    }
    if index >= count {
        return Err(Failure::NoSuchPage { index, count });
    }
    let page = CGPDFDocument::page(Some(&document), index + 1).ok_or(broken.clone())?;
    let rect = CGPDFPage::box_rect(Some(&page), CGPDFBox::CropBox);
    let (mut across, mut down) = (rect.size.width.abs(), rect.size.height.abs());
    if CGPDFPage::rotation_angle(Some(&page)).rem_euclid(180) == 90 {
        (across, down) = (down, across);
    }
    if !(across.is_finite() && down.is_finite() && across >= 1. && down >= 1.) {
        return Err(broken);
    }
    let scale = 2f64.min(f64::from(SHOWN_SIDE) / across.max(down));
    let side = |points: f64| ((points * scale).round() as u32).clamp(1, SHOWN_SIDE);
    let (width, height) = (side(across), side(down));
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    let space = CGColorSpace::new_device_rgb().ok_or(broken.clone())?;
    // SAFETY: `rgba` holds `height` rows of `width * 4` bytes, and outlives
    // the context, which is dropped before it is returned.
    let bitmap = unsafe {
        CGBitmapContextCreate(
            rgba.as_mut_ptr().cast(),
            width as usize,
            height as usize,
            8,
            width as usize * 4,
            Some(&space),
            CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0,
        )
    }
    .ok_or(broken)?;
    let context = Some(&*bitmap);
    let all = CGRect::new(
        CGPoint::new(0., 0.),
        CGSize::new(f64::from(width), f64::from(height)),
    );
    CGContext::set_rgb_fill_color(context, 1., 1., 1., 1.);
    CGContext::fill_rect(context, all);
    CGContext::scale_ctm(context, f64::from(width) / across, f64::from(height) / down);
    let fit = CGPDFPage::drawing_transform(
        Some(&page),
        CGPDFBox::CropBox,
        CGRect::new(CGPoint::new(0., 0.), CGSize::new(across, down)),
        0,
        true,
    );
    CGContext::concat_ctm(context, fit);
    CGContext::draw_pdf_page(context, Some(&page));
    drop(bitmap);
    Ok(PdfPage {
        index,
        count,
        picture: Picture {
            width,
            height,
            rgba,
        },
    })
}

/// PDF pages are drawn only on macOS.
#[cfg(not(target_os = "macos"))]
pub fn pdf_page(bytes: &[u8], _index: usize) -> Result<PdfPage, Failure> {
    if format_of(bytes) != Some(Format::Pdf) {
        return Err(Failure::NotMedia);
    }
    Err(Failure::Unsupported)
}
