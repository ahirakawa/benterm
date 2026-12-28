//! Images sent with the kitty graphics protocol (`ESC _ G ... ESC \`):
//! what is read, where it is placed, and what is refused.

use std::io::Cursor;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use benterm_core::image_limits::{
    APC_BYTES, IMAGE_SIDE, SCREEN_IMAGE_BYTES, SCREEN_IMAGES, SCREEN_PLACEMENTS, TRANSFER_BYTES,
};
use benterm_core::{AlacrittyCore, GridSize, ImageRect, Placement, TerminalCore};
use proptest::prelude::*;

const MIB: usize = 1024 * 1024;

/// The answer to every way of sending that is not in the sequence itself.
const NOT_DIRECT: &str = "ENOTSUP:only direct transmission is supported";

/// A core of 10 rows and 40 columns whose cells are 10 by 20 pixels.
fn core() -> AlacrittyCore {
    let mut core = AlacrittyCore::new(GridSize::new(10, 40), 100);
    core.set_cell_pixels(10, 20);
    core
}

fn apc(control: &str, payload: &[u8]) -> Vec<u8> {
    let mut bytes = format!("\x1b_G{control};").into_bytes();
    bytes.extend(STANDARD.encode(payload).into_bytes());
    bytes.extend(b"\x1b\\");
    bytes
}

fn replies(core: &mut AlacrittyCore) -> String {
    String::from_utf8(core.take_pty_replies()).unwrap()
}

fn ok(id: u32) -> String {
    format!("\x1b_Gi={id};OK\x1b\\")
}

fn error(id: u32, text: &str) -> String {
    format!("\x1b_Gi={id};{text}\x1b\\")
}

/// Whether the only answer is an error for `id` that starts with `code`.
fn refused(core: &mut AlacrittyCore, id: u32, code: &str) -> bool {
    let reply = replies(core);
    reply.starts_with(&format!("\x1b_Gi={id};{code}:"))
        && reply.ends_with("\x1b\\")
        && reply.matches("\x1b_G").count() == 1
}

fn zlib(bytes: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(bytes, 1)
}

fn png(width: u32, height: u32, pixel: [u8; 4]) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(width, height, image::Rgba(pixel));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    bytes
}

/// The start of a PNG that says it is `width` by `height`, with no pixels.
fn png_header(width: u32, height: u32) -> Vec<u8> {
    fn crc(bytes: &[u8]) -> u32 {
        let mut crc = u32::MAX;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
            }
        }
        !crc
    }
    let mut chunk = b"IHDR".to_vec();
    chunk.extend(width.to_be_bytes());
    chunk.extend(height.to_be_bytes());
    // 8 bits, RGBA, and the only compression, filter and interlace.
    chunk.extend([8, 6, 0, 0, 0]);
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(13u32.to_be_bytes());
    bytes.extend(&chunk);
    bytes.extend(crc(&chunk).to_be_bytes());
    bytes
}

fn only(core: &AlacrittyCore) -> Placement {
    let placements = core.placements();
    assert_eq!(placements.len(), 1, "{placements:?}");
    placements[0].clone()
}

fn first_row(core: &AlacrittyCore) -> String {
    core.snapshot().rows[0].text().trim_end().to_owned()
}

#[test]
fn nothing_is_read_until_the_size_of_a_cell_is_known() {
    let mut core = AlacrittyCore::new(GridSize::new(10, 40), 100);
    core.feed(&apc("a=q,i=1,f=24,s=1,v=1", &[1, 2, 3]));
    core.feed(&apc("a=T,i=1,f=24,s=1,v=1", &[1, 2, 3]));
    core.feed(b"text");
    assert_eq!(replies(&mut core), "");
    assert!(core.placements().is_empty());
    assert_eq!(core.image_memory(), 0);
    assert_eq!(first_row(&core), "text");
}

#[test]
fn rgb_pixels_are_read_and_placed_at_the_cursor() {
    let mut core = core();
    core.feed(b"ab");
    let generation = core.image_generation();
    core.feed(&apc("a=T,i=7,f=24,s=2,v=1", &[1, 2, 3, 4, 5, 6]));

    assert_eq!(replies(&mut core), ok(7));
    assert_ne!(core.image_generation(), generation);
    let placement = only(&core);
    assert_eq!(placement.line, core.images_top_line());
    assert_eq!(placement.col, 2);
    assert_eq!((placement.cols, placement.rows), (1, 1));
    assert!(!placement.scaled);
    let source = ImageRect {
        x: 0,
        y: 0,
        width: 2,
        height: 1,
    };
    assert_eq!(placement.source, source);
    let image = core.image(placement.image).unwrap();
    assert_eq!((image.width, image.height), (2, 1));
    assert_eq!(&image.pixels[..], [1, 2, 3, 255, 4, 5, 6, 255]);
}

#[test]
fn rgba_pixels_are_the_format_when_none_is_named() {
    let mut core = core();
    core.feed(&apc("a=T,s=1,v=2", &[1, 2, 3, 4, 5, 6, 7, 8]));
    // No id was given, so there is nobody to answer.
    assert_eq!(replies(&mut core), "");
    let image = core.image(only(&core).image).unwrap();
    assert_eq!((image.width, image.height), (1, 2));
    assert_eq!(&image.pixels[..], [1, 2, 3, 4, 5, 6, 7, 8]);
}

#[test]
fn a_png_is_read() {
    let mut core = core();
    core.feed(&apc("a=T,i=1,f=100", &png(3, 2, [9, 8, 7, 6])));
    assert_eq!(replies(&mut core), ok(1));
    let image = core.image(only(&core).image).unwrap();
    assert_eq!((image.width, image.height), (3, 2));
    assert_eq!(&image.pixels[..], [9, 8, 7, 6].repeat(6));
}

#[test]
fn compressed_pixels_are_read() {
    let mut core = core();
    let pixels: Vec<u8> = (0..48).collect();
    core.feed(&apc("a=T,i=1,f=24,o=z,s=4,v=4", &zlib(&pixels)));
    assert_eq!(replies(&mut core), ok(1));
    let image = core.image(only(&core).image).unwrap();
    assert_eq!(image.pixels.len(), 64);
    assert_eq!(image.pixels[..8], [0, 1, 2, 255, 3, 4, 5, 255]);

    core.feed(&apc("a=T,i=2,f=100,o=z", &zlib(&png(1, 1, [1, 2, 3, 4]))));
    assert_eq!(replies(&mut core), ok(2));
}

#[test]
fn an_image_sent_in_parts_is_read_when_the_last_part_comes() {
    let mut core = core();
    let pixels: Vec<u8> = (0..24).collect();
    core.feed(&apc("a=T,i=3,f=24,s=4,v=2,m=1", &pixels[..9]));
    core.feed(&apc("m=1", &pixels[9..18]));
    assert_eq!(replies(&mut core), "");
    assert!(core.placements().is_empty());
    core.feed(&apc("m=0", &pixels[18..]));

    assert_eq!(replies(&mut core), ok(3));
    let image = core.image(only(&core).image).unwrap();
    assert_eq!(image.pixels[..8], [0, 1, 2, 255, 3, 4, 5, 255]);
    assert_eq!(image.pixels.len(), 32);
}

#[test]
fn a_sequence_cut_anywhere_between_feeds_reads_the_same() {
    let mut bytes = b"ab".to_vec();
    bytes.extend(apc("a=T,i=7,f=24,s=2,v=1", &[1, 2, 3, 4, 5, 6]));
    bytes.extend(b"cd");
    let mut whole = core();
    whole.feed(&bytes);
    let mut cut = core();
    for byte in &bytes {
        cut.feed(std::slice::from_ref(byte));
    }
    assert_eq!(cut.snapshot(), whole.snapshot());
    assert_eq!(cut.placements(), whole.placements());
    assert_eq!(replies(&mut cut), replies(&mut whole));
}

#[test]
fn an_image_is_sent_first_and_placed_later() {
    let mut core = core();
    core.feed(&apc("a=t,i=5,f=24,s=1,v=1", &[1, 2, 3]));
    assert_eq!(replies(&mut core), ok(5));
    assert!(core.placements().is_empty());
    // Sending alone writes nothing and leaves the cursor.
    assert_eq!(core.cursor().col, 0);

    core.feed(b"\x1b[3;5H\x1b_Ga=p,i=5,p=2,c=4,r=2,z=-1\x1b\\");
    assert_eq!(replies(&mut core), "\x1b_Gi=5,p=2;OK\x1b\\");
    let placement = only(&core);
    assert_eq!(placement.line, core.images_top_line() + 2);
    assert_eq!(placement.col, 4);
    assert_eq!((placement.cols, placement.rows), (4, 2));
    assert!(placement.scaled);
    assert_eq!(placement.z, -1);

    // The same placement id moves the placement.
    core.feed(b"\x1b[1;1H\x1b_Ga=p,i=5,p=2\x1b\\");
    assert_eq!(only(&core).line, core.images_top_line());
    // No placement id makes another one.
    core.feed(b"\x1b_Ga=p,i=5\x1b\\");
    assert_eq!(core.placements().len(), 2);

    core.take_pty_replies();
    core.feed(b"\x1b_Ga=p,i=6\x1b\\");
    assert!(refused(&mut core, 6, "ENOENT"));
}

#[test]
fn placing_moves_the_cursor_past_the_image_unless_told_not_to() {
    let mut core = core();
    // 25 by 45 pixels take 3 columns and 3 rows of 10 by 20 cells.
    let pixels = vec![0; 25 * 45 * 3];
    core.feed(b"ab");
    core.feed(&apc("a=T,f=24,s=25,v=45", &pixels));
    assert_eq!((only(&core).cols, only(&core).rows), (3, 3));
    assert_eq!((core.cursor().row, core.cursor().col), (2, 5));

    core.feed(&apc("a=T,f=24,s=25,v=45,C=1", &pixels));
    assert_eq!((core.cursor().row, core.cursor().col), (2, 5));
}

#[test]
fn a_part_of_the_image_can_be_placed() {
    let mut core = core();
    core.feed(&apc("a=T,f=24,s=30,v=40,x=10,y=20,w=15", &[0; 30 * 40 * 3]));
    let source = ImageRect {
        x: 10,
        y: 20,
        width: 15,
        height: 20,
    };
    assert_eq!(only(&core).source, source);
    assert_eq!((only(&core).cols, only(&core).rows), (2, 1));

    core.feed(&apc("a=T,i=2,f=24,s=30,v=40,x=30", &[0; 30 * 40 * 3]));
    assert!(refused(&mut core, 2, "EINVAL"));
}

#[test]
fn a_query_answers_without_keeping_the_image() {
    let mut core = core();
    core.feed(&apc("a=q,i=31,f=24,s=1,v=1", &[1, 2, 3]));
    assert_eq!(replies(&mut core), ok(31));
    assert_eq!(core.image_memory(), 0);
    core.feed(b"\x1b_Ga=p,i=31\x1b\\");
    assert!(refused(&mut core, 31, "ENOENT"));

    core.feed(&apc("a=q,i=31,f=24,s=2,v=1", &[1, 2, 3]));
    assert!(refused(&mut core, 31, "ENODATA"));
}

#[test]
fn answers_are_left_out_when_the_program_asks() {
    let mut core = core();
    core.feed(&apc("a=t,i=1,q=1,f=24,s=1,v=1", &[1, 2, 3]));
    assert_eq!(replies(&mut core), "");
    core.feed(&apc("a=t,i=1,q=1,f=24,s=2,v=1", &[1, 2, 3]));
    assert!(refused(&mut core, 1, "ENODATA"));
    core.feed(&apc("a=t,i=1,q=2,f=24,s=2,v=1", &[1, 2, 3]));
    assert_eq!(replies(&mut core), "");
}

#[test]
fn deleting_removes_placements_and_with_a_capital_the_image() {
    let mut core = core();
    core.feed(&apc("a=T,i=1,f=24,s=1,v=1", &[1, 2, 3]));
    core.feed(&apc("a=T,i=2,f=24,s=1,v=1", &[1, 2, 3]));
    assert_eq!(core.placements().len(), 2);

    core.feed(b"\x1b_Ga=d,d=i,i=1\x1b\\");
    assert_eq!(core.placements().len(), 1);
    core.take_pty_replies();
    // The image is still there to be placed.
    core.feed(b"\x1b_Ga=p,i=1\x1b\\");
    assert_eq!(replies(&mut core), ok(1));

    core.feed(b"\x1b_Ga=d,d=I,i=1\x1b\\");
    core.feed(b"\x1b_Ga=p,i=1\x1b\\");
    assert!(refused(&mut core, 1, "ENOENT"));

    // Without `d`, every placement on the screen goes.
    core.feed(b"\x1b_Ga=d\x1b\\");
    assert!(core.placements().is_empty());
    core.feed(b"\x1b_Ga=p,i=2\x1b\\");
    assert_eq!(replies(&mut core), ok(2));
    core.feed(b"\x1b_Ga=d,d=A\x1b\\");
    assert_eq!(core.image_memory(), 0);
}

#[test]
fn deleting_by_cell_removes_what_covers_it() {
    let mut core = core();
    core.feed(&apc("a=t,i=1,f=24,s=1,v=1", &[1, 2, 3]));
    // Columns 5 to 8 of rows 3 and 4, counted from 1.
    core.feed(b"\x1b[3;5H\x1b_Ga=p,i=1,c=4,r=2\x1b\\");
    core.feed(b"\x1b_Ga=d,d=p,x=4,y=3\x1b\\");
    core.feed(b"\x1b_Ga=d,d=x,x=9\x1b\\");
    core.feed(b"\x1b_Ga=d,d=y,y=5\x1b\\");
    core.feed(b"\x1b_Ga=d,d=z,z=3\x1b\\");
    core.feed(b"\x1b[1;1H\x1b_Ga=d,d=c\x1b\\");
    assert_eq!(core.placements().len(), 1);
    core.feed(b"\x1b_Ga=d,d=p,x=8,y=4\x1b\\");
    assert!(core.placements().is_empty());
}

#[test]
fn sending_an_id_again_replaces_the_image_and_drops_its_placements() {
    let mut core = core();
    core.feed(&apc("a=T,i=1,f=24,s=1,v=1", &[1, 2, 3]));
    core.feed(&apc("a=t,i=1,f=24,s=1,v=1", &[4, 5, 6]));
    assert!(core.placements().is_empty());
    core.feed(b"\x1b_Ga=p,i=1\x1b\\");
    let image = core.image(only(&core).image).unwrap();
    assert_eq!(&image.pixels[..], [4, 5, 6, 255]);
}

#[test]
fn files_and_shared_memory_are_refused_without_being_opened() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pixels.rgba");
    std::fs::write(&path, [1, 2, 3, 4]).unwrap();
    let name = path.to_str().unwrap();

    for medium in ["f", "t", "s"] {
        let mut core = core();
        let control = format!("a=T,i=3,t={medium},f=32,s=1,v=1");
        core.feed(&apc(&control, name.as_bytes()));
        assert_eq!(replies(&mut core), error(3, NOT_DIRECT));
        assert!(core.placements().is_empty());
        assert_eq!(core.image_memory(), 0);

        core.feed(&apc(&control.replace("a=T", "a=q"), name.as_bytes()));
        assert_eq!(replies(&mut core), error(3, NOT_DIRECT));
    }
    // kitty deletes a temporary file once it has read it.
    assert_eq!(std::fs::read(&path).unwrap(), [1, 2, 3, 4]);
}

#[test]
fn answers_hold_nothing_that_the_program_sent() {
    let mut core = core();
    let mut sent = Vec::new();
    for control in [
        "a=T,i=9,t=f,f=32,s=1,v=1",
        "a=T,i=9,f=32,s=1,v=1",
        "a=T,i=9,f=100",
        "a=T,i=9,f=24,o=z,s=1,v=1",
        "a=f,i=9",
        "a=p,i=9",
        "a=T,i=9,f=77,s=1,v=1",
    ] {
        core.feed(&apc(control, b"/home/u/\x1b]0;evil\x07\nrm -rf"));
        sent.push(replies(&mut core));
    }
    // Other bytes in place of the base64 are not echoed either.
    core.feed(b"\x1b_Ga=T,i=9,f=24,s=1,v=1;\n\recho evil\n\x1b\\");
    sent.push(replies(&mut core));

    for reply in sent {
        let text = reply
            .strip_prefix("\x1b_Gi=9;E")
            .and_then(|rest| rest.strip_suffix("\x1b\\"))
            .unwrap_or_else(|| panic!("{reply:?}"));
        assert!(
            text.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b' ' || byte == b':'),
            "{reply:?}"
        );
        assert!(!text.contains("evil") && !text.contains("home"));
    }
}

#[test]
fn what_is_not_made_yet_is_refused() {
    let mut core = core();
    // Animation.
    for action in ["f", "a", "c"] {
        core.feed(&apc(&format!("a={action},i=1"), b""));
        assert!(refused(&mut core, 1, "ENOTSUP"));
    }
    // Image numbers, Unicode placeholders and placements relative to
    // another.
    for key in ["I=4", "i=1,U=1", "i=1,P=2,Q=1"] {
        core.feed(&apc(&format!("a=T,f=24,s=1,v=1,{key}"), &[1, 2, 3]));
        let reply = replies(&mut core);
        assert!(reply.is_empty() || reply.contains(";ENOTSUP:"), "{reply:?}");
    }
    assert!(core.placements().is_empty());
    assert_eq!(core.image_memory(), 0);
}

#[test]
fn a_sequence_longer_than_the_limit_is_refused_and_not_kept() {
    let mut core = core();
    core.feed(b"\x1b_Ga=T,i=4,f=24,s=1,v=1;");
    let piece = vec![b'A'; 64 * 1024];
    for _ in 0..(APC_BYTES / piece.len() + 16) {
        core.feed(&piece);
        assert!(core.image_memory() <= APC_BYTES);
    }
    core.feed(b"\x1b\\ok");

    assert!(refused(&mut core, 4, "EFBIG"));
    assert!(core.placements().is_empty());
    assert_eq!(core.image_memory(), 0);
    assert_eq!(first_row(&core), "ok");
}

#[test]
fn a_sequence_that_never_ends_keeps_no_more_than_the_limit() {
    let mut core = core();
    core.feed(b"\x1b_Ga=T,i=4,f=24,s=1,v=1;");
    let piece = vec![b'A'; MIB];
    for _ in 0..12 {
        core.feed(&piece);
        assert!(core.image_memory() <= APC_BYTES);
    }
    // CAN ends the sequence, and what follows is text again.
    core.feed(b"\x18shown");
    assert_eq!(replies(&mut core), "");
    assert_eq!(core.image_memory(), 0);
    assert_eq!(first_row(&core), "shown");

    core.feed(&apc("a=T,i=4,f=24,s=1,v=1", &[1, 2, 3]));
    assert_eq!(replies(&mut core), ok(4));
}

#[test]
fn parts_of_one_image_beyond_the_limit_are_refused() {
    let mut core = core();
    let part = vec![0; 2 * MIB];
    let parts = TRANSFER_BYTES / part.len() + 1;
    let first = apc("a=T,i=2,f=24,s=10,v=10,m=1", &part);
    let more = apc("m=1", &part);
    core.feed(&first);
    for _ in 1..parts {
        core.feed(&more);
        assert!(core.image_memory() <= TRANSFER_BYTES);
    }
    assert_eq!(replies(&mut core), "");
    core.feed(&apc("m=0", &[0; 3]));

    assert!(refused(&mut core, 2, "EFBIG"));
    assert_eq!(core.image_memory(), 0);
    assert!(core.placements().is_empty());

    // The next image is read as usual.
    core.feed(&apc("a=T,i=2,f=24,s=1,v=1", &[1, 2, 3]));
    assert_eq!(replies(&mut core), ok(2));
}

#[test]
fn an_image_wider_or_taller_than_the_limit_is_refused() {
    let mut core = core();
    let over = IMAGE_SIDE + 1;
    core.feed(&apc(&format!("a=T,i=1,f=24,s={over},v=1"), &[0; 3]));
    assert!(refused(&mut core, 1, "EFBIG"));
    core.feed(&apc(&format!("a=T,i=1,f=24,s=1,v={over}"), &[0; 3]));
    assert!(refused(&mut core, 1, "EFBIG"));
    core.feed(&apc("a=T,i=1,f=100", &png(over, 1, [0; 4])));
    assert!(refused(&mut core, 1, "EFBIG"));
    // A size that does not fit the number is no way around it.
    core.feed(&apc("a=T,i=1,f=32,s=4294967295,v=4294967295", &[0; 4]));
    assert!(refused(&mut core, 1, "EFBIG"));
    core.feed(&apc("a=T,i=1,f=32,s=4294967297,v=1", &[0; 4]));
    assert_eq!(replies(&mut core), "");
    assert!(core.placements().is_empty());

    core.feed(&apc(&format!("a=T,i=1,f=100,s={over}"), &png(1, 1, [0; 4])));
    assert_eq!(replies(&mut core), ok(1));
}

#[test]
fn an_image_of_more_bytes_than_the_limit_is_refused_before_it_is_unpacked() {
    let mut core = core();
    // 4,100 by 4,100 pixels are 64.1 MiB of RGBA, with both sides within
    // the limit.
    core.feed(&apc("a=T,i=1,f=32,s=4100,v=4100", &[0; 4]));
    assert!(refused(&mut core, 1, "EFBIG"));
    core.feed(&apc("a=T,i=1,f=24,o=z,s=4100,v=4100", &zlib(&[0; 64])));
    assert!(refused(&mut core, 1, "EFBIG"));
    // The PNG has no pixels at all: its size alone refuses it.
    core.feed(&apc("a=T,i=1,f=100", &png_header(4100, 4100)));
    assert!(refused(&mut core, 1, "EFBIG"));
    core.feed(&apc("a=T,i=1,f=100", &png_header(8, 8)));
    assert!(refused(&mut core, 1, "EBADPNG"));
    assert_eq!(core.image_memory(), 0);
}

#[test]
fn pixels_must_be_exactly_as_many_as_the_size_says() {
    let mut core = core();
    for (control, pixels) in [
        ("f=24,s=2,v=2", 11),
        ("f=24,s=2,v=2", 13),
        ("f=32,s=2,v=2", 12),
        ("f=24,s=0,v=2", 0),
        ("f=24,s=2", 6),
    ] {
        core.feed(&apc(&format!("a=T,i=1,{control}"), &vec![0; pixels]));
        let reply = replies(&mut core);
        assert!(
            reply.contains(";ENODATA:") || reply.contains(";EINVAL:"),
            "{control}: {reply:?}"
        );
    }
    // Compressed pixels that unpack to more than the size says.
    core.feed(&apc("a=T,i=1,f=24,o=z,s=2,v=2", &zlib(&vec![0; MIB])));
    assert!(refused(&mut core, 1, "ENODATA"));
    core.feed(&apc("a=T,i=1,f=24,o=z,s=2,v=2", &zlib(&[0; 11])));
    assert!(refused(&mut core, 1, "ENODATA"));
    assert!(core.placements().is_empty());
}

#[test]
fn a_screen_keeps_no_more_pixels_than_the_limit_and_drops_the_oldest() {
    let mut core = core();
    // 4 MiB of RGBA each.
    let packed = zlib(&vec![0; 4 * MIB]);
    let images = SCREEN_IMAGE_BYTES / (4 * MIB) + 1;
    for id in 1..=images {
        core.feed(&apc(&format!("a=T,i={id},o=z,s=1024,v=1024,C=1"), &packed));
        assert_eq!(replies(&mut core), ok(id as u32));
        assert!(core.image_memory() <= SCREEN_IMAGE_BYTES);
    }
    assert_eq!(core.image_memory(), SCREEN_IMAGE_BYTES);
    // The first image went, with its placement.
    assert_eq!(core.placements().len(), images - 1);
    core.feed(b"\x1b_Ga=p,i=1\x1b\\");
    assert!(refused(&mut core, 1, "ENOENT"));
    core.feed(b"\x1b_Ga=p,i=2\x1b\\");
    assert_eq!(replies(&mut core), ok(2));

    // One image larger than all a screen keeps is refused, and nothing
    // is dropped for it. 3,000 by 3,000 pixels are 34.3 MiB.
    let large = zlib(&vec![0; 3000 * 3000 * 3]);
    core.feed(&apc("a=T,i=99,f=24,o=z,s=3000,v=3000", &large));
    assert!(refused(&mut core, 99, "EFBIG"));
    assert_eq!(core.image_memory(), SCREEN_IMAGE_BYTES);
}

#[test]
fn a_screen_keeps_no_more_images_than_the_limit() {
    let mut core = core();
    for id in 1..=SCREEN_IMAGES + 1 {
        core.feed(&apc(&format!("a=t,i={id},q=1,f=24,s=1,v=1"), &[1, 2, 3]));
    }
    assert_eq!(core.image_memory(), SCREEN_IMAGES * 4);
    core.feed(b"\x1b_Ga=p,i=1\x1b\\");
    assert!(refused(&mut core, 1, "ENOENT"));
    core.feed(b"\x1b_Ga=p,i=2\x1b\\");
    assert_eq!(replies(&mut core), ok(2));
}

#[test]
fn a_screen_keeps_no_more_placements_than_the_limit() {
    let mut core = core();
    core.feed(&apc("a=t,i=1,q=1,f=24,s=1,v=1", &[1, 2, 3]));
    core.feed(b"\x1b_Ga=p,i=1,q=1,z=-7\x1b\\");
    for _ in 0..SCREEN_PLACEMENTS {
        core.feed(b"\x1b_Ga=p,i=1,q=1\x1b\\");
    }
    let placements = core.placements();
    assert_eq!(placements.len(), SCREEN_PLACEMENTS);
    // The oldest one went.
    assert!(placements.iter().all(|placement| placement.z == 0));
}

#[test]
fn broken_sequences_are_dropped_and_the_text_goes_on() {
    let mut core = core();
    let broken: [&[u8]; 12] = [
        b"\x1b_G\x1b\\",
        b"\x1b_G;\x1b\\",
        b"\x1b_Ga=T,i=1\x1b\\",
        b"\x1b_Ga=T,,i=1;AAAA\x1b\\",
        b"\x1b_Ga=TT,i=1;AAAA\x1b\\",
        b"\x1b_Gi=-1,a=T;AAAA\x1b\\",
        b"\x1b_Gi=1,a=T,s=99999999999999999999;AAAA\x1b\\",
        b"\x1b_Ga=T,i=1,f=24,s=1,v=1;A\x1b\\",
        b"\x1b_Ga=T,i=1,f=24,s=1,v=1;AQID;AQID\x1b\\",
        b"\x1b_Ga=T,i=1,f=24,s=1,v=1;\xff\xfe\x00\x07\x1b\\",
        b"\x1b_Gm=0;AQID\x1b\\",
        b"\x1b_Ga=T,i=1,f=24,s=1,v=1,m=1;AQI\x1b\\\x1b_Gm=0;D\x1b\\",
    ];
    for (index, bytes) in broken.iter().enumerate() {
        core.feed(bytes);
        assert!(core.placements().is_empty(), "sequence {index}");
        assert_eq!(core.image_memory(), 0, "sequence {index}");
    }
    // A sequence cut off by another one, and by the end of the output.
    core.feed(b"\x1b_Ga=T,i=1,f=24,s=1,v=1;AQ\x1b[1mID\x1b\\");
    core.feed(b"\x1b_Ga=T,i=1,f=24,s=1,v=1;AQ\x1b_Ga=T,i=2,f=24,s=1,v=1;AQID\x1b\\");
    core.take_pty_replies();
    assert_eq!(only(&core).line, core.images_top_line());
    core.feed(b"\x1b_Ga=d,d=A\x1b\\\x1b_Ga=T,i=1,f=24,s=1,v=1;AQ");
    assert!(core.placements().is_empty());
    assert_eq!(first_row(&core), "ID");
}

#[test]
fn other_sequences_of_the_same_kind_are_dropped_as_before() {
    let mut core = core();
    core.feed(b"a\x1b_not an image\x1b\\b\x1b^private\x1b\\c\x1bXstring\x1b\\d");
    assert_eq!(first_row(&core), "abcd");
    assert_eq!(replies(&mut core), "");
}

#[test]
fn output_without_images_reads_as_it_does_with_images_off() {
    let bytes = "plain \x1b[31mred\x1b[0m\r\nあい\u{301}う\x1b]0;title\x07\x1b[2;3Hx\x1b_Z\x1b\\y";
    let mut on = core();
    let mut off = AlacrittyCore::new(GridSize::new(10, 40), 100);
    on.feed(bytes.as_bytes());
    off.feed(bytes.as_bytes());
    assert_eq!(on.snapshot(), off.snapshot());
    assert_eq!(on.take_events(), off.take_events());
}

#[test]
fn a_placement_goes_up_with_its_line_and_is_dropped_with_it() {
    let mut core = core();
    core.feed(&apc("a=T,i=1,f=24,s=1,v=1", &[1, 2, 3]));
    core.feed(&apc("a=T,f=24,s=1,v=1", &[1, 2, 3]));
    let line = core.placements()[0].line;
    assert_eq!(line, core.images_top_line());

    // Fifteen lines later the row is in the scrollback, six rows up.
    core.feed(&b"\r\n".repeat(15));
    assert_eq!(core.placements()[0].line, line);
    assert_eq!(core.images_top_line(), line + 6);
    assert_eq!(core.placements().len(), 2);

    // More lines than the scrollback keeps drop the row.
    let generation = core.image_generation();
    core.feed(&b"\r\n".repeat(120));
    assert!(core.scrollback_evicted() > 0);
    assert!(core.placements().is_empty());
    assert_ne!(core.image_generation(), generation);
    // The image that had no id went with its placement; the other one
    // can be placed again.
    assert_eq!(core.image_memory(), 4);
    core.take_pty_replies();
    core.feed(b"\x1b_Ga=p,i=1\x1b\\");
    assert_eq!(replies(&mut core), ok(1));
}

#[test]
fn an_image_taller_than_the_room_below_scrolls_the_screen() {
    let mut core = core();
    core.feed(b"\x1b[9;1H");
    let top = core.images_top_line();
    // 100 pixels are 5 rows; the cursor is on the ninth of 10.
    core.feed(&apc("a=T,f=24,s=1,v=100", &[0; 300]));
    assert_eq!(only(&core).line, top + 8);
    assert_eq!(core.images_top_line(), top + 3);
    assert_eq!(core.cursor().row, 9);
}

#[test]
fn erasing_the_screen_drops_the_placements_on_the_erased_rows() {
    let mut core = core();
    core.feed(&apc("a=t,i=1,q=2,f=24,s=1,v=1", &[1, 2, 3]));
    let place = |core: &mut AlacrittyCore, row: u16| {
        core.feed(format!("\x1b[{row};1H\x1b_Ga=p,i=1,q=2,z={row}\x1b\\").as_bytes());
    };
    let rows = |core: &AlacrittyCore| -> Vec<i32> {
        core.placements()
            .iter()
            .map(|placement| placement.z)
            .collect()
    };
    for row in [2, 5, 8] {
        place(&mut core, row);
    }
    // Below the cursor, from the start of its row.
    core.feed(b"\x1b[5;1H\x1b[J");
    assert_eq!(rows(&core), [2]);

    place(&mut core, 8);
    // Above the cursor, with its row.
    core.feed(b"\x1b[5;3H\x1b[1J");
    assert_eq!(rows(&core), [8]);

    place(&mut core, 2);
    core.feed(b"text\x1b[2J");
    assert!(core.placements().is_empty());
    // The image itself stays until it is deleted.
    core.feed(b"\x1b_Ga=p,i=1\x1b\\");
    assert_eq!(core.placements().len(), 1);
}

#[test]
fn a_reset_drops_every_image_and_what_was_being_sent() {
    let mut core = core();
    core.feed(&apc("a=T,i=1,f=24,s=1,v=1", &[1, 2, 3]));
    core.feed(&apc("a=T,i=2,f=24,s=2,v=1,m=1", &[1, 2, 3]));
    core.feed(b"\x1bc");
    assert!(core.placements().is_empty());
    assert_eq!(core.image_memory(), 0);
    core.take_pty_replies();
    core.feed(b"\x1b_Ga=p,i=1\x1b\\");
    assert!(refused(&mut core, 1, "ENOENT"));
    // The rest of the image that was being sent is not a part anymore.
    core.feed(&apc("m=0", &[4, 5, 6]));
    assert!(core.placements().is_empty());
}

#[test]
fn each_screen_keeps_its_own_images() {
    let mut core = core();
    core.feed(&apc("a=T,i=1,f=24,s=1,v=1", &[1, 2, 3]));
    core.take_pty_replies();
    let generation = core.image_generation();

    core.feed(b"\x1b[?1049h");
    assert!(core.placements().is_empty());
    assert_ne!(core.image_generation(), generation);
    core.feed(b"\x1b_Ga=p,i=1\x1b\\");
    assert!(refused(&mut core, 1, "ENOENT"));
    core.feed(&apc("a=T,i=2,f=24,s=1,v=1", &[4, 5, 6]));
    let image = core.image(only(&core).image).unwrap();
    assert_eq!(&image.pixels[..], [4, 5, 6, 255]);

    core.feed(b"\x1b[?1049l");
    let image = core.image(only(&core).image).unwrap();
    assert_eq!(&image.pixels[..], [1, 2, 3, 255]);
    // What the other screen had is gone when it is left.
    assert_eq!(core.image_memory(), 4);
    core.feed(b"\x1b[?1049h");
    assert!(core.placements().is_empty());
}

#[test]
fn erasing_below_the_last_row_keeps_an_image_that_reaches_past_it() {
    let mut core = core();
    core.feed(&apc("a=t,i=1,q=2,f=24,s=1,v=1", &[1, 2, 3]));
    // Five rows from the ninth of 10, with the cursor left in place.
    core.feed(b"\x1b[9;1H\x1b_Ga=p,i=1,q=2,r=5,C=1\x1b\\");
    // The cursor is past the start of the last row: nothing below it.
    core.feed(b"\x1b[10;5H\x1b[J");
    assert_eq!(core.placements().len(), 1);
    core.feed(b"\x1b[10;1H\x1b[J");
    assert!(core.placements().is_empty());
}

/// Pieces that image sequences are made of, and bytes that are not.
fn piece() -> impl Strategy<Value = Vec<u8>> {
    let fixed: Vec<&[u8]> = vec![
        b"\x1b_G",
        b"\x1b\\",
        b"\x1b",
        b"\x18",
        b";",
        b",",
        b"=",
        b"a=T",
        b"a=t",
        b"a=p",
        b"a=d",
        b"a=q",
        b"m=1",
        b"m=0",
        b"i=1",
        b"i=2",
        b"p=1",
        b"f=24",
        b"f=32",
        b"f=100",
        b"o=z",
        b"s=1",
        b"v=1",
        b"s=2",
        b"v=10000",
        b"s=10000",
        b"c=1000",
        b"r=1000",
        b"x=1",
        b"y=1",
        b"z=-1",
        b"C=1",
        b"d=A",
        b"d=i",
        b"d=p",
        b"q=2",
        b"t=f",
        b"AQID",
        b"AAAA",
        b"/w==",
        b"\r\n",
        b"\x1b[2J",
        b"\x1b[J",
        b"\x1bc",
        b"\x1b[?1049h",
        b"\x1b[?1049l",
        b"text",
    ];
    prop_oneof![
        4 => proptest::sample::select(fixed).prop_map(<[u8]>::to_vec),
        1 => proptest::collection::vec(any::<u8>(), 0..8),
    ]
}

proptest! {
    #[test]
    fn any_bytes_are_read_within_the_limits(
        pieces in proptest::collection::vec(piece(), 0..200),
        cuts in proptest::collection::vec(1..40usize, 1..8),
    ) {
        let bytes = pieces.concat();
        let mut core = core();
        let mut rest = &bytes[..];
        for cut in cuts.iter().cycle() {
            if rest.is_empty() {
                break;
            }
            let (now, later) = rest.split_at((*cut).min(rest.len()));
            core.feed(now);
            rest = later;
            prop_assert!(core.placements().len() <= SCREEN_PLACEMENTS);
            prop_assert!(
                core.image_memory() <= 2 * SCREEN_IMAGE_BYTES + TRANSFER_BYTES + APC_BYTES
            );
            for placement in core.placements() {
                prop_assert!(core.image(placement.image).is_some());
            }
        }
    }
}

/// Places an image of one row at row `row` (from 1) and leaves the
/// cursor on the last row.
fn place_at_row(core: &mut AlacrittyCore, row: u16) -> Placement {
    core.feed(format!("\x1b[{row};1H").as_bytes());
    core.feed(&apc("a=T,f=24,s=1,v=1,q=2", &[1, 2, 3]));
    core.feed(b"\x1b[10;1H");
    only(core)
}

/// The row of the screen the placement's top row is on, if it is on it.
fn screen_row(core: &AlacrittyCore, placement: &Placement) -> Option<u64> {
    placement.line.checked_sub(core.images_top_line())
}

#[test]
fn on_the_alternate_screen_a_placement_goes_up_with_new_lines() {
    let mut core = core();
    core.feed(b"\x1b[?1049h");
    let placed = place_at_row(&mut core, 5);
    assert_eq!(screen_row(&core, &placed), Some(4));

    core.feed(b"\n\n");
    assert_eq!(screen_row(&core, &only(&core)), Some(2));
    // A line written past the right edge of the last row wraps, and the
    // screen goes up with it.
    core.feed(&[b'x'; 41]);
    assert_eq!(screen_row(&core, &only(&core)), Some(1));
    core.feed(b"\x1b[1S");
    assert_eq!(screen_row(&core, &only(&core)), Some(0));

    let generation = core.image_generation();
    core.feed(b"\n");
    assert!(core.placements().is_empty());
    assert_ne!(core.image_generation(), generation);
}

#[test]
fn without_a_scrollback_a_placement_goes_up_with_new_lines() {
    let mut core = AlacrittyCore::new(GridSize::new(10, 40), 0);
    core.set_cell_pixels(10, 20);
    let placed = place_at_row(&mut core, 5);
    assert_eq!(screen_row(&core, &placed), Some(4));

    core.feed(b"\r\n\r\n\r\n");
    assert_eq!(screen_row(&core, &only(&core)), Some(1));
    core.feed(b"\x1bD");
    assert_eq!(screen_row(&core, &only(&core)), Some(0));
    core.feed(b"\r\n");
    assert!(core.placements().is_empty());
}

#[test]
fn lines_in_a_scrolling_region_leave_a_placement_where_it_was() {
    let mut core = core();
    core.feed(b"\x1b[?1049h");
    place_at_row(&mut core, 2);
    // Rows 6 to 10 scroll by themselves.
    core.feed(b"\x1b[6;10r\x1b[10;1H\n\n\n");
    assert_eq!(screen_row(&core, &only(&core)), Some(1));
}

#[test]
fn the_size_of_a_cell_is_told_back() {
    let mut core = core();
    assert_eq!(core.cell_pixels(), Some((10, 20)));
    core.set_cell_pixels(0, 20);
    assert_eq!(core.cell_pixels(), None);
}
