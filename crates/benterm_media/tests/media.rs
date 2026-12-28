//! Images and PDF pages made small enough to show, from small files made
//! here, and the reasons none is shown of files too big or broken.

use std::io::Cursor;

use benterm_media::{Failure, Format, Limits, SHOWN_SIDE, decode_image, format_of, pdf_page};
use image::{ImageFormat, Rgba, RgbaImage};

#[path = "common/pdf.rs"]
mod pdf;
use pdf::pdf;

/// `image` of `width` by `height`, all of `color`, written as `format`.
fn encoded(width: u32, height: u32, color: [u8; 4], format: ImageFormat) -> Vec<u8> {
    let image = RgbaImage::from_pixel(width, height, Rgba(color));
    let mut bytes = Cursor::new(Vec::new());
    if format == ImageFormat::Jpeg {
        image::DynamicImage::ImageRgba8(image)
            .to_rgb8()
            .write_to(&mut bytes, format)
            .unwrap();
    } else {
        image.write_to(&mut bytes, format).unwrap();
    }
    bytes.into_inner()
}

/// The color of the pixel at `x`, `y` of `rgba`, `width` pixels wide.
fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * width + x) * 4) as usize;
    rgba[at..at + 4].try_into().unwrap()
}

#[test]
fn the_format_is_told_by_the_first_bytes() {
    let red = [255, 0, 0, 255];
    assert_eq!(
        format_of(&encoded(2, 2, red, ImageFormat::Png)),
        Some(Format::Png)
    );
    assert_eq!(
        format_of(&encoded(2, 2, red, ImageFormat::Jpeg)),
        Some(Format::Jpeg)
    );
    assert_eq!(
        format_of(&encoded(2, 2, red, ImageFormat::Gif)),
        Some(Format::Gif)
    );
    assert_eq!(
        format_of(&encoded(2, 2, red, ImageFormat::WebP)),
        Some(Format::WebP)
    );
    assert_eq!(format_of(&pdf(&[(10, 10)])), Some(Format::Pdf));
    assert_eq!(format_of(b"hello"), None);
    assert_eq!(format_of(b""), None);
    // The start of the mark of PNG is not enough.
    assert_eq!(
        format_of(&[0x89, b'P', b'N', b'G', 0xff, 0xfe, b'\n']),
        None
    );
    // RIFF holds other things than WebP.
    assert_eq!(format_of(b"RIFF\0\0\0\0WAVEfmt "), None);
}

#[test]
fn each_format_of_image_is_read_with_its_size_and_colors() {
    let red = [255, 0, 0, 255];
    for format in [
        ImageFormat::Png,
        ImageFormat::Jpeg,
        ImageFormat::Gif,
        ImageFormat::WebP,
    ] {
        let image = decode_image(&encoded(6, 4, red, format), Limits::default())
            .unwrap_or_else(|failure| panic!("{format:?}: {failure:?}"));
        assert_eq!((image.width, image.height), (6, 4), "{format:?}");
        assert_eq!(
            (image.picture.width, image.picture.height),
            (6, 4),
            "{format:?}"
        );
        assert_eq!(image.picture.rgba.len(), 6 * 4 * 4, "{format:?}");
        let [r, g, b, a] = pixel(&image.picture.rgba, 6, 3, 2);
        assert!(r > 200 && g < 60 && b < 60 && a == 255, "{format:?}");
    }
}

#[test]
fn the_format_read_is_the_one_of_the_bytes() {
    let image = decode_image(
        &encoded(3, 3, [0, 0, 255, 255], ImageFormat::Jpeg),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(image.format, Format::Jpeg);
}

#[test]
fn a_gif_shows_its_first_frame() {
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Frame};
    let mut bytes = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut bytes);
        for color in [[0, 255, 0, 255], [0, 0, 255, 255]] {
            let frame = Frame::from_parts(
                RgbaImage::from_pixel(4, 4, Rgba(color)),
                0,
                0,
                Delay::from_numer_denom_ms(100, 1),
            );
            encoder.encode_frame(frame).unwrap();
        }
    }
    let image = decode_image(&bytes, Limits::default()).unwrap();
    let [r, g, b, _] = pixel(&image.picture.rgba, 4, 1, 1);
    assert!(g > 200 && r < 60 && b < 60);
}

#[test]
fn a_large_image_is_made_small_enough_to_show() {
    let bytes = encoded(SHOWN_SIDE * 2, 16, [0, 0, 0, 255], ImageFormat::Png);
    let image = decode_image(&bytes, Limits::default()).unwrap();
    assert_eq!((image.width, image.height), (SHOWN_SIDE * 2, 16));
    assert_eq!((image.picture.width, image.picture.height), (SHOWN_SIDE, 8));
    assert_eq!(image.picture.rgba.len(), (SHOWN_SIDE * 8 * 4) as usize);
}

#[test]
fn an_image_over_the_limit_of_pixels_says_so_and_is_not_decoded() {
    let limits = Limits::default();
    assert_eq!(limits.side, 8192);
    let bytes = encoded(limits.side + 1, 1, [0, 0, 0, 255], ImageFormat::Png);
    assert_eq!(
        decode_image(&bytes, limits).unwrap_err(),
        Failure::TooManyPixels {
            width: limits.side + 1,
            height: 1,
            limit: limits.side,
        }
    );
    let small = Limits { side: 3, ..limits };
    assert_eq!(
        decode_image(&encoded(2, 4, [0, 0, 0, 255], ImageFormat::Gif), small).unwrap_err(),
        Failure::TooManyPixels {
            width: 2,
            height: 4,
            limit: 3,
        }
    );
}

#[test]
fn the_limit_of_a_file_is_32_mib() {
    assert_eq!(Limits::default().file_bytes, 32 * 1024 * 1024);
}

#[test]
fn a_broken_image_says_so() {
    let mut png = encoded(8, 8, [1, 2, 3, 255], ImageFormat::Png);
    png.truncate(png.len() / 2);
    assert_eq!(
        decode_image(&png, Limits::default()).unwrap_err(),
        Failure::Broken {
            format: Format::Png
        }
    );
    let mut webp = b"RIFF\x10\0\0\0WEBPVP8 ".to_vec();
    webp.extend([0xff; 8]);
    assert_eq!(
        decode_image(&webp, Limits::default()).unwrap_err(),
        Failure::Broken {
            format: Format::WebP
        }
    );
    let jpeg = [0xff, 0xd8, 0xff, 0xe0, 0, 0, 0, 0];
    assert_eq!(
        decode_image(&jpeg, Limits::default()).unwrap_err(),
        Failure::Broken {
            format: Format::Jpeg
        }
    );
}

#[test]
fn bytes_that_are_no_image_are_not_decoded() {
    assert_eq!(
        decode_image(b"plain text", Limits::default()).unwrap_err(),
        Failure::NotMedia
    );
    assert_eq!(
        decode_image(&pdf(&[(10, 10)]), Limits::default()).unwrap_err(),
        Failure::NotMedia
    );
}

#[test]
fn a_pdf_shows_a_page_and_how_many_it_has() {
    let bytes = pdf(&[(200, 100), (100, 300)]);
    let first = pdf_page(&bytes, 0).unwrap();
    assert_eq!((first.index, first.count), (0, 2));
    let picture = &first.picture;
    assert!(picture.width >= 200, "{}", picture.width);
    assert_eq!(picture.width, picture.height * 2);
    assert!(picture.width <= SHOWN_SIDE && picture.height <= SHOWN_SIDE);
    // The lower half is red, and the rest is drawn on white.
    let [r, g, b, a] = pixel(
        &picture.rgba,
        picture.width,
        picture.width / 2,
        picture.height * 3 / 4,
    );
    assert!(r > 200 && g < 60 && b < 60 && a == 255);
    let [r, g, b, a] = pixel(
        &picture.rgba,
        picture.width,
        picture.width / 2,
        picture.height / 4,
    );
    assert!(r > 200 && g > 200 && b > 200 && a == 255);

    let second = pdf_page(&bytes, 1).unwrap();
    assert_eq!((second.index, second.count), (1, 2));
    assert_eq!(second.picture.height, second.picture.width * 3);
}

#[test]
fn a_page_past_the_last_says_so() {
    let bytes = pdf(&[(50, 50)]);
    assert_eq!(
        pdf_page(&bytes, 1).unwrap_err(),
        Failure::NoSuchPage { index: 1, count: 1 }
    );
}

#[test]
fn a_huge_page_is_made_small_enough_to_show() {
    let first = pdf_page(&pdf(&[(14_400, 7_200)]), 0).unwrap();
    assert_eq!(first.picture.width, SHOWN_SIDE);
    assert_eq!(first.picture.height, SHOWN_SIDE / 2);
}

#[test]
fn a_broken_pdf_says_so() {
    assert_eq!(
        pdf_page(b"%PDF-1.4\nnot a pdf at all", 0).unwrap_err(),
        Failure::Broken {
            format: Format::Pdf
        }
    );
    let mut cut = pdf(&[(50, 50)]);
    cut.truncate(12);
    assert_eq!(
        pdf_page(&cut, 0).unwrap_err(),
        Failure::Broken {
            format: Format::Pdf
        }
    );
}
