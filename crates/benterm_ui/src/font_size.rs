//! The commands that change the size of the terminal's text in every
//! pane of the window, as Ghostty, kitty and iTerm2 do with Cmd-+, Cmd--
//! and Cmd-0. The config file is not written: the size lasts until the
//! app quits.

use gpui::{App, KeyBinding, actions};

use crate::sidebar;

actions!(
    font_size,
    [
        /// Makes the terminal's text a point larger, up to the limit of
        /// the config.
        Increase,
        /// Makes the terminal's text a point smaller, down to the limit
        /// of the config.
        Decrease,
        /// Takes the terminal's text back to the size of the config.
        Reset,
    ]
);

/// Binds the keys in the whole window.
pub fn bind_keys(cx: &mut App) {
    let context = Some(sidebar::KEY_CONTEXT);
    cx.bind_keys([
        // The key of + without shift, then as macOS reports it with
        // shift. The palette shows the binding added last.
        KeyBinding::new("cmd-=", Increase, context),
        KeyBinding::new("cmd-+", Increase, context),
        KeyBinding::new("cmd--", Decrease, context),
        KeyBinding::new("cmd-0", Reset, context),
    ]);
}
