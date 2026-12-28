//! Which character a bot is shown with, and how a picture is made
//! smaller.

use benterm_characters::{Character, NAMES, Picture, SIDE, middle, scaled};

#[test]
fn the_same_name_picks_the_same_character() {
    assert_eq!(Character::of_bot("keeper"), Character::of_bot("keeper"));
    // Fixed, so that a picture does not change with a new build.
    assert_eq!(Character::of_bot("keeper").name(), PICKED_FOR_KEEPER);
}

const PICKED_FOR_KEEPER: &str = "inari-kitsune";

#[test]
fn names_pick_many_characters() {
    let picked: std::collections::BTreeSet<&str> = (0..200)
        .map(|at| Character::of_bot(&format!("bot{at}")).name())
        .collect();
    assert!(picked.len() >= 20, "{picked:?}");
}

#[test]
fn a_character_is_found_by_its_name() {
    for name in NAMES {
        assert_eq!(Character::named(name).unwrap().name(), name);
    }
    assert_eq!(Character::named("gone"), None);
}

#[test]
fn a_bot_is_shown_with_its_character_or_the_one_its_name_picks() {
    assert_eq!(
        Character::shown(Some("tofu-kozo"), "keeper").name(),
        "tofu-kozo"
    );
    assert_eq!(
        Character::shown(Some("gone"), "keeper"),
        Character::of_bot("keeper")
    );
    assert_eq!(
        Character::shown(None, "keeper"),
        Character::of_bot("keeper")
    );
}

/// A picture `side` square, red and solid left of `edge` and clear
/// right of it.
fn half(side: u32, edge: u32) -> Picture {
    let mut rgba = Vec::new();
    for _ in 0..side {
        for x in 0..side {
            rgba.extend(if x < edge {
                [255, 0, 0, 255]
            } else {
                [0, 0, 0, 0]
            });
        }
    }
    Picture {
        width: side,
        height: side,
        rgba,
    }
}

/// The pixel at `x`, `y` of the RGBA `pixels`, `side` wide.
fn at(pixels: &[u8], side: u32, x: u32, y: u32) -> [u8; 4] {
    let start = ((y * side + x) * 4) as usize;
    pixels[start..start + 4].try_into().unwrap()
}

#[test]
fn made_smaller_a_picture_has_as_many_pixels_as_asked() {
    let picture = Character::named("rice-oni").unwrap().picture();
    for side in [16, 24, 32, 48, 64, 128] {
        assert_eq!(scaled(picture, side).len(), (side * side * 4) as usize);
    }
}

#[test]
fn made_smaller_a_solid_part_keeps_its_color_and_a_clear_part_stays_clear() {
    let picture = half(128, 64);
    let pixels = scaled(&picture, 24);
    assert_eq!(at(&pixels, 24, 0, 5), [255, 0, 0, 255]);
    assert_eq!(at(&pixels, 24, 23, 5), [0, 0, 0, 0]);
}

#[test]
fn an_edge_made_smaller_is_blended_over_one_pixel_at_most() {
    // 128 to 24 does not split the pixels evenly, so the edges fall in
    // the middle of a pixel of the smaller picture as often as not.
    for edge in 1..128 {
        let pixels = scaled(&half(128, edge), 24);
        let between = (0..24)
            .filter(|x| {
                let alpha = at(&pixels, 24, *x, 0)[3];
                alpha != 0 && alpha != 255
            })
            .count();
        assert!(between <= 1, "the edge at {edge} is blended over {between}");
        // The color at the edge is the color of the picture, not darker
        // for the clear pixels next to it.
        for x in 0..24 {
            let [r, g, b, alpha] = at(&pixels, 24, x, 0);
            if alpha > 0 {
                assert_eq!([r, g, b], [255, 0, 0], "at {x} for the edge at {edge}");
            }
        }
    }
}

#[test]
fn at_its_own_size_a_picture_is_as_it_is() {
    let picture = Character::named("plum-tengu").unwrap().picture();
    assert_eq!(scaled(picture, SIDE), picture.rgba);
}

/// A picture `side` square, clear but for a solid red pixel at `x`, `y`.
fn dot(side: u32, x: u32, y: u32) -> Picture {
    let mut rgba = vec![0; (side * side * 4) as usize];
    let start = ((y * side + x) * 4) as usize;
    rgba[start..start + 4].copy_from_slice(&[255, 0, 0, 255]);
    Picture {
        width: side,
        height: side,
        rgba,
    }
}

#[test]
fn the_middle_of_a_picture_is_the_share_asked_of_each_side() {
    let picture = Character::named("rice-oni").unwrap().picture();
    let part = middle(picture, 0.8);
    // 80% of 128, rounded, with as much left off each side.
    assert_eq!((part.width, part.height), (102, 102));
    assert_eq!(part.rgba.len(), 102 * 102 * 4);
}

#[test]
fn the_middle_keeps_what_is_in_it_and_leaves_the_edges_out() {
    // 13 pixels are left off each side of 128 for 80%.
    let inside = middle(&dot(128, 13, 64), 0.8);
    assert_eq!(inside.alpha(0, 51), 255);
    let outside = middle(&dot(128, 12, 64), 0.8);
    assert!(outside.rgba.iter().all(|byte| *byte == 0));
}

#[test]
fn the_whole_of_a_picture_is_its_middle_at_a_share_of_one() {
    let picture = Character::named("plum-tengu").unwrap().picture();
    assert_eq!(&middle(picture, 1.), picture);
}

#[test]
fn a_character_made_small_from_its_middle_has_as_many_pixels_as_asked() {
    let character = Character::named("plum-tengu").unwrap();
    for side in [20, 24, 26] {
        let pixels = character.scaled_middle(side, 0.8);
        assert_eq!(pixels.len(), (side * side * 4) as usize);
        assert_eq!(pixels, scaled(&middle(character.picture(), 0.8), side));
    }
}
