//! The `[window]` section: how the window's background is drawn.

use toml::Table;

use crate::read::Reader;

/// How the window's background is drawn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowSettings {
    /// Whether what is behind the window shows through it, blurred. The
    /// backgrounds of the window, the sidebar, the tab bar and the
    /// terminals then keep the alpha of their colors, and tint the blur.
    /// Off draws them opaque and ignores their alpha.
    pub blur: bool,
}

impl WindowSettings {
    pub(crate) const KEYS: &'static [&'static str] = &["blur"];

    pub(crate) fn read(r: &mut Reader, table: Option<&Table>) -> Self {
        let d = Self::default();
        let path = "window";
        r.unknown_keys(table, path, Self::KEYS);
        Self {
            blur: r.boolean(table, path, "blur", d.blur),
        }
    }
}
