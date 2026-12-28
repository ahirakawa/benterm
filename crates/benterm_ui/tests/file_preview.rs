//! What the file browser shows of a file: the start of a large one, and
//! nothing of one that is not text.

use std::fs;
use std::path::Path;

use benterm_ui::file_preview::{Content, PREVIEW_LIMIT, read_preview};

#[test]
fn a_small_text_file_is_shown_whole() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    fs::write(&path, "hello\nworld\n").unwrap();
    let preview = read_preview(&path, PREVIEW_LIMIT);
    assert_eq!(preview.content, Content::Text("hello\nworld\n".into()));
    assert_eq!(preview.size, 12);
    assert!(!preview.truncated);
}

#[test]
fn an_empty_file_is_empty_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("empty");
    fs::write(&path, "").unwrap();
    let preview = read_preview(&path, PREVIEW_LIMIT);
    assert_eq!(preview.content, Content::Text(String::new()));
    assert!(!preview.truncated);
}

#[test]
fn a_large_file_shows_its_start_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.log");
    fs::write(&path, "line\n".repeat(1000)).unwrap();
    let preview = read_preview(&path, 100);
    assert_eq!(preview.content, Content::Text("line\n".repeat(20)));
    assert_eq!(preview.size, 5000);
    assert!(preview.truncated);
}

#[test]
fn a_file_of_exactly_the_limit_is_whole() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("exact");
    fs::write(&path, "x".repeat(100)).unwrap();
    let preview = read_preview(&path, 100);
    assert!(!preview.truncated);
}

#[test]
fn a_character_cut_by_the_limit_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ja.txt");
    // Three bytes each, so the limit of 7 cuts the third character.
    fs::write(&path, "日本語です").unwrap();
    let preview = read_preview(&path, 7);
    assert_eq!(preview.content, Content::Text("日本".into()));
    assert!(preview.truncated);
}

#[test]
fn a_file_with_a_nul_byte_is_not_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.bin");
    fs::write(&path, b"abc\0def").unwrap();
    let preview = read_preview(&path, PREVIEW_LIMIT);
    assert_eq!(preview.content, Content::NotText);
    assert_eq!(preview.size, 7);
}

#[test]
fn a_file_that_is_not_utf8_is_not_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("image.png");
    fs::write(&path, [0x89, b'P', b'N', b'G', 0xff, 0xfe, b'\n']).unwrap();
    let preview = read_preview(&path, PREVIEW_LIMIT);
    assert_eq!(preview.content, Content::NotText);
}

/// A device is not opened: opening one can wait or have effects.
#[test]
fn a_device_is_not_a_regular_file() {
    let preview = read_preview(Path::new("/dev/zero"), 1000);
    assert_eq!(preview.content, Content::NotRegularFile);
}

/// Makes a named pipe at `path`.
fn mkfifo(path: &Path) {
    let status = std::process::Command::new("mkfifo")
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success());
}

/// Reads the preview of `path` on another thread, and fails if it takes
/// more than two seconds, so that a pipe that is opened fails the test
/// instead of hanging it.
fn read_in_time(path: &Path) -> benterm_ui::file_preview::Preview {
    let (sender, receiver) = std::sync::mpsc::channel();
    let read = path.to_owned();
    std::thread::spawn(move || {
        let _ = sender.send(read_preview(&read, PREVIEW_LIMIT));
    });
    receiver
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("reading returns in time")
}

/// Opening a named pipe for reading waits until something opens it for
/// writing, which would stop the app. It is not opened.
#[test]
fn a_named_pipe_is_not_opened_and_says_it_is_not_a_regular_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pipe");
    mkfifo(&path);
    assert_eq!(read_in_time(&path).content, Content::NotRegularFile);
}

/// A symbolic link counts as what it points to.
#[test]
fn a_link_to_a_named_pipe_is_not_a_regular_file_and_a_link_to_a_file_is() {
    let dir = tempfile::tempdir().unwrap();
    mkfifo(&dir.path().join("pipe"));
    fs::write(dir.path().join("file"), "text").unwrap();
    std::os::unix::fs::symlink(dir.path().join("pipe"), dir.path().join("to-pipe")).unwrap();
    std::os::unix::fs::symlink(dir.path().join("file"), dir.path().join("to-file")).unwrap();
    let to_pipe = read_in_time(&dir.path().join("to-pipe"));
    assert_eq!(to_pipe.content, Content::NotRegularFile);
    let to_file = read_preview(&dir.path().join("to-file"), PREVIEW_LIMIT);
    assert_eq!(to_file.content, Content::Text("text".into()));
}

#[test]
fn a_missing_file_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let preview = read_preview(&dir.path().join("gone"), PREVIEW_LIMIT);
    assert!(matches!(preview.content, Content::Unreadable(_)));
}

#[test]
fn a_folder_cannot_be_shown_as_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let preview = read_preview(dir.path(), PREVIEW_LIMIT);
    assert_eq!(preview.content, Content::NotRegularFile);
}

#[path = "../../benterm_media/tests/common/pdf.rs"]
mod pdf;

use benterm_ui::file_preview::{Failure, Format, MEDIA_LIMITS};

/// A PNG of `width` by `height` pixels.
fn png(width: u32, height: u32) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(width, height, image::Rgba([9, 99, 199, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

/// A JPEG of `width` by `height` pixels.
fn jpeg(width: u32, height: u32) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(width, height, image::Rgb([9, 99, 199]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, image::ImageFormat::Jpeg)
        .unwrap();
    bytes.into_inner()
}

#[test]
fn an_image_is_shown_with_its_format_and_size() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.png");
    fs::write(&path, png(5, 3)).unwrap();
    let preview = read_preview(&path, PREVIEW_LIMIT);
    let Content::Image(image) = &preview.content else {
        panic!("not an image: {:?}", preview.content);
    };
    assert_eq!(image.format, Format::Png);
    assert_eq!((image.width, image.height), (5, 3));
    assert!(!preview.truncated);
}

/// The whole image is read, not only the start that text is cut to.
#[test]
fn an_image_larger_than_the_start_of_text_is_read_whole() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.png");
    let bytes = png(64, 64);
    fs::write(&path, &bytes).unwrap();
    let preview = read_preview(&path, 16);
    assert!(
        matches!(preview.content, Content::Image(_)),
        "{:?}",
        preview.content
    );
    assert!(!preview.truncated);
    assert_eq!(preview.size, bytes.len() as u64);
}

#[test]
fn the_format_comes_from_the_contents_and_not_the_name() {
    let dir = tempfile::tempdir().unwrap();
    let jpeg_as_png = dir.path().join("photo.png");
    fs::write(&jpeg_as_png, jpeg(4, 2)).unwrap();
    let Content::Image(image) = read_preview(&jpeg_as_png, PREVIEW_LIMIT).content else {
        panic!("a JPEG named .png is not shown as an image");
    };
    assert_eq!(image.format, Format::Jpeg);

    let text_as_jpg = dir.path().join("photo.jpg");
    fs::write(&text_as_jpg, "not a photo\n").unwrap();
    assert_eq!(
        read_preview(&text_as_jpg, PREVIEW_LIMIT).content,
        Content::Text("not a photo\n".into())
    );

    let png_as_pdf = dir.path().join("paper.pdf");
    fs::write(&png_as_pdf, png(2, 2)).unwrap();
    assert!(matches!(
        read_preview(&png_as_pdf, PREVIEW_LIMIT).content,
        Content::Image(_)
    ));

    let binary_as_pdf = dir.path().join("other.pdf");
    fs::write(&binary_as_pdf, [0u8, 1, 2, 3, 255]).unwrap();
    assert_eq!(
        read_preview(&binary_as_pdf, PREVIEW_LIMIT).content,
        Content::NotText
    );
}

#[test]
fn a_broken_image_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("broken.png");
    let mut bytes = png(8, 8);
    bytes.truncate(bytes.len() / 2);
    fs::write(&path, bytes).unwrap();
    assert_eq!(
        read_preview(&path, PREVIEW_LIMIT).content,
        Content::NotShown(Failure::Broken {
            format: Format::Png
        })
    );
}

#[test]
fn an_image_over_the_limit_of_pixels_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wide.png");
    fs::write(&path, png(MEDIA_LIMITS.side + 1, 1)).unwrap();
    assert_eq!(
        read_preview(&path, PREVIEW_LIMIT).content,
        Content::NotShown(Failure::TooManyPixels {
            width: MEDIA_LIMITS.side + 1,
            height: 1,
            limit: MEDIA_LIMITS.side,
        })
    );
}

/// A file over the limit is not read: only its start, to tell its format.
#[test]
fn a_file_over_the_limit_says_why_and_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("huge.png");
    fs::write(&path, png(2, 2)).unwrap();
    // A sparse file, which takes no room on the disk.
    let size = MEDIA_LIMITS.file_bytes + 1;
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(size)
        .unwrap();
    let preview = read_preview(&path, PREVIEW_LIMIT);
    assert_eq!(
        preview.content,
        Content::NotShown(Failure::FileTooLarge {
            size,
            limit: MEDIA_LIMITS.file_bytes,
        })
    );
    assert_eq!(preview.size, size);
}

#[test]
fn a_pdf_shows_its_first_page_and_how_many_it_has() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("paper.pdf");
    fs::write(&path, pdf::pdf(&[(100, 100), (100, 50), (50, 100)])).unwrap();
    let preview = read_preview(&path, PREVIEW_LIMIT);
    let Content::Pdf { page, .. } = &preview.content else {
        panic!("not a PDF: {:?}", preview.content);
    };
    assert_eq!((page.index, page.count), (0, 3));
    assert!(!preview.truncated);
}

#[test]
fn a_broken_pdf_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("paper.pdf");
    fs::write(&path, "%PDF-1.7\nthis is no PDF\n").unwrap();
    assert_eq!(
        read_preview(&path, PREVIEW_LIMIT).content,
        Content::NotShown(Failure::Broken {
            format: Format::Pdf
        })
    );
}
