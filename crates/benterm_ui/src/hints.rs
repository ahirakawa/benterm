//! The hints of the empty screens: a line that tells what can be done
//! there, with a button that hides it. The hidden hints are the same in
//! every window, are kept in the hints file, and come back from the
//! settings screen.

use std::path::PathBuf;

use benterm_core::Rgb;
use benterm_layout::{HiddenHints, Hint};
use gpui::{
    AnyElement, App, AppContext, Global, InteractiveElement, IntoElement, MouseButton,
    ParentElement, SharedString, Styled, div, px,
};

use crate::terminal_view::hsla;

/// The hidden hints of the app, and the file they are kept in.
#[derive(Default)]
struct HintsState {
    hidden: HiddenHints,
    /// `None` keeps them only while the app runs.
    file: Option<PathBuf>,
}

impl Global for HintsState {}

/// Reads the hints hidden before from `file`, and keeps the hints hidden
/// from now on there. Without a file, they are kept while the app runs.
pub fn start_hints(file: Option<PathBuf>, cx: &mut App) {
    let names = file
        .as_deref()
        .map(benterm_session::read_hidden_hints)
        .unwrap_or_default();
    cx.set_global(HintsState {
        hidden: HiddenHints::from_names(names.iter().map(String::as_str)),
        file,
    });
}

pub(crate) fn is_hidden(hint: Hint, cx: &App) -> bool {
    cx.try_global::<HintsState>()
        .is_some_and(|state| state.hidden.is_hidden(hint))
}

/// The hints hidden now, in the order of [`Hint::ALL`].
pub(crate) fn hidden_hints(cx: &App) -> Vec<Hint> {
    cx.try_global::<HintsState>()
        .map(|state| state.hidden.hidden())
        .unwrap_or_default()
}

/// Hides `hint`, or shows it again, in every window, and writes the file
/// on a thread of the background executor.
pub(crate) fn set_hidden(hint: Hint, hidden: bool, cx: &mut App) {
    let state = cx.default_global::<HintsState>();
    if hidden {
        state.hidden.hide(hint);
    } else {
        state.hidden.show(hint);
    }
    if let Some(file) = state.file.clone() {
        let names = state.hidden.names();
        // A file that cannot be written leaves the hint hidden while the
        // app runs.
        cx.background_spawn(async move {
            let _ = benterm_session::write_hidden_hints(&file, &names);
        })
        .detach();
    }
    cx.refresh_windows();
}

/// What the hint is about, as the settings screen lists it.
pub(crate) fn hint_name(hint: Hint) -> &'static str {
    match hint {
        Hint::Bots => "Bot の案内",
        Hint::Agents => "エージェントの案内",
        Hint::Issues => "Issue の案内",
    }
}

/// The names tests find the hint and its button by.
fn selectors(hint: Hint) -> (&'static str, &'static str) {
    match hint {
        Hint::Bots => ("hint-bots", "hint-hide-bots"),
        Hint::Agents => ("hint-agents", "hint-hide-agents"),
        Hint::Issues => ("hint-issues", "hint-hide-issues"),
    }
}

/// The colors a hint is drawn with, from the theme of the screen it is on.
pub(crate) struct HintColors {
    pub text: Rgb,
    pub muted: Rgb,
    pub border: Rgb,
    pub font_size: f32,
}

/// The hint `hint` that says `text`, with the button that hides it, or
/// nothing once it is hidden.
pub(crate) fn hint_line(
    hint: Hint,
    text: impl Into<SharedString>,
    colors: &HintColors,
    cx: &App,
) -> Option<AnyElement> {
    if is_hidden(hint, cx) {
        return None;
    }
    let (line, hide) = selectors(hint);
    let small = px(crate::theme::small_text(colors.font_size));
    Some(
        div()
            .debug_selector(move || line.into())
            .flex()
            .flex_col()
            .gap(px(6.))
            .mt(px(8.))
            .pt(px(8.))
            .border_t_1()
            .border_color(hsla(colors.border))
            .text_color(hsla(colors.text))
            .child(text.into())
            .child(
                div().flex().child(
                    div()
                        .id(hide)
                        .debug_selector(move || hide.into())
                        .text_size(small)
                        .text_color(hsla(colors.muted))
                        .cursor_pointer()
                        .hover(|button| button.text_color(hsla(colors.text)))
                        .child(format!("{}を隠す", hint_name(hint)))
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            cx.stop_propagation();
                            set_hidden(hint, true, cx);
                        }),
                ),
            )
            .into_any_element(),
    )
}
