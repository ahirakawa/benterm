//! The themes built into the app, chosen by name with `theme` in `[ui]`,
//! `[light]` or `[dark]`.
//!
//! Each theme is the terminal colors of its official port, and the
//! palette of the rest of the window is made from them the way `benterm
//! theme import` makes it. Where each theme comes from, what was changed
//! and the text of its license are in `THEMES.md` beside `Cargo.toml`.

use toml::{Table, Value};

use crate::color::Rgba;
use crate::schema::Appearance;
use crate::theme_import::{ANSI, Colors, palette};

/// A theme built into the app.
#[derive(Debug, PartialEq, Eq)]
pub struct BuiltinTheme {
    /// What `theme` is set to in the file.
    pub name: &'static str,
    /// The appearance the theme is made for.
    pub appearance: Appearance,
    background: u32,
    foreground: u32,
    cursor: u32,
    /// `None` where the port has none: the default then follows the
    /// palette.
    cursor_text: Option<u32>,
    selection_background: Option<u32>,
    /// The ANSI colors 0 to 15.
    ansi: [u32; 16],
}

const fn rgb(v: u32) -> Rgba {
    Rgba::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

impl BuiltinTheme {
    /// The terminal colors, by their key in `[colors.terminal]`.
    fn terminal(&self) -> Colors {
        let mut colors = Colors::new();
        colors.insert("background", rgb(self.background));
        colors.insert("foreground", rgb(self.foreground));
        colors.insert("cursor", rgb(self.cursor));
        if let Some(c) = self.cursor_text {
            colors.insert("cursor_text", rgb(c));
        }
        if let Some(c) = self.selection_background {
            colors.insert("selection_background", rgb(c));
        }
        for (key, c) in ANSI.iter().zip(self.ansi) {
            colors.insert(key, rgb(c));
        }
        colors
    }

    /// The `[palette]` table of the theme.
    pub(crate) fn palette_table(&self) -> Table {
        palette(&self.terminal())
            .into_iter()
            .map(|(key, color, _)| (key.to_owned(), Value::String(color.to_string())))
            .collect()
    }

    /// The `[colors]` table of the theme, with its `terminal` table only.
    pub(crate) fn colors_table(&self) -> Table {
        let terminal: Table = self
            .terminal()
            .into_iter()
            .map(|(key, color)| (key.to_owned(), Value::String(color.to_string())))
            .collect();
        Table::from_iter([("terminal".to_owned(), Value::Table(terminal))])
    }
}

/// The themes built into the app, dark ones first.
pub fn builtin_themes() -> &'static [BuiltinTheme] {
    &THEMES
}

/// The built-in theme called `name`.
pub fn builtin_theme(name: &str) -> Option<&'static BuiltinTheme> {
    THEMES.iter().find(|theme| theme.name == name)
}

const THEMES: [BuiltinTheme; 6] = [
    // dracula/ghostty, the file `dracula`.
    BuiltinTheme {
        name: "dracula",
        appearance: Appearance::Dark,
        background: 0x282a36,
        foreground: 0xf8f8f2,
        cursor: 0xf8f8f2,
        cursor_text: Some(0x282a36),
        selection_background: Some(0x44475a),
        ansi: [
            0x21222c, 0xff5555, 0x50fa7b, 0xf1fa8c, 0xbd93f9, 0xff79c6, 0x8be9fd, 0xf8f8f2,
            0x6272a4, 0xff6e6e, 0x69ff94, 0xffffa5, 0xd6acff, 0xff92df, 0xa4ffff, 0xffffff,
        ],
    },
    // catppuccin/ghostty, the file `themes/catppuccin-mocha.conf`.
    BuiltinTheme {
        name: "catppuccin-mocha",
        appearance: Appearance::Dark,
        background: 0x1e1e2e,
        foreground: 0xcdd6f4,
        cursor: 0xf5e0dc,
        cursor_text: Some(0x11111b),
        selection_background: Some(0x353749),
        ansi: [
            0x45475a, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xa6adc8,
            0x585b70, 0xf37799, 0x89d88b, 0xebd391, 0x74a8fc, 0xf2aede, 0x6bd7ca, 0xbac2de,
        ],
    },
    // catppuccin/ghostty, the file `themes/catppuccin-macchiato.conf`.
    BuiltinTheme {
        name: "catppuccin-macchiato",
        appearance: Appearance::Dark,
        background: 0x24273a,
        foreground: 0xcad3f5,
        cursor: 0xf4dbd6,
        cursor_text: Some(0x181926),
        selection_background: Some(0x3a3e53),
        ansi: [
            0x494d64, 0xed8796, 0xa6da95, 0xeed49f, 0x8aadf4, 0xf5bde6, 0x8bd5ca, 0xa5adcb,
            0x5b6078, 0xec7486, 0x8ccf7f, 0xe1c682, 0x78a1f6, 0xf2a9dd, 0x63cbc0, 0xb8c0e0,
        ],
    },
    // altercation/solarized, the file `xresources/solarized`.
    BuiltinTheme {
        name: "solarized-dark",
        appearance: Appearance::Dark,
        background: 0x002b36,
        foreground: 0x839496,
        cursor: 0x93a1a1,
        cursor_text: None,
        selection_background: None,
        ansi: [
            0x073642, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0xeee8d5,
            0x002b36, 0xcb4b16, 0x586e75, 0x657b83, 0x839496, 0x6c71c4, 0x93a1a1, 0xfdf6e3,
        ],
    },
    // catppuccin/ghostty, the file `themes/catppuccin-latte.conf`.
    BuiltinTheme {
        name: "catppuccin-latte",
        appearance: Appearance::Light,
        background: 0xeff1f5,
        foreground: 0x4c4f69,
        cursor: 0xdc8a78,
        cursor_text: Some(0xeff1f5),
        selection_background: Some(0xd8dae1),
        ansi: [
            0x5c5f77, 0xd20f39, 0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299, 0xacb0be,
            0x6c6f85, 0xde293e, 0x49af3d, 0xeea02d, 0x456eff, 0xfe85d8, 0x2d9fa8, 0xbcc0cc,
        ],
    },
    // altercation/solarized, the file `xresources/solarized` with the
    // base colors of its light block. The foreground is base01, one step
    // darker than the base00 of the file, which is too light to read.
    BuiltinTheme {
        name: "solarized-light",
        appearance: Appearance::Light,
        background: 0xfdf6e3,
        foreground: 0x586e75,
        cursor: 0x586e75,
        cursor_text: None,
        selection_background: None,
        ansi: [
            0xeee8d5, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0x073642,
            0xfdf6e3, 0xcb4b16, 0x93a1a1, 0x839496, 0x657b83, 0x6c71c4, 0x586e75, 0x002b36,
        ],
    },
];
