//! The key help: Cmd-/ shows the keys that work where the keyboard is,
//! by the kind of command, and Escape or Cmd-/ gives the keyboard back.
//!
//! The keys are the ones the command palette shows, so a key of the
//! `[keys]` of the settings is listed as it is bound now.

use gpui::{
    App, AppContext, Context, Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement,
    KeyBinding, ParentElement, Render, ScrollHandle, StatefulInteractiveElement, Styled,
    Subscription, Window, actions, div, px,
};

use crate::BentermWindow;
use crate::command_match::split_category;
use crate::command_palette::{ShownCommand, commands_with_keys};
use crate::sidebar;
use crate::terminal_view::hsla;
use crate::theme::CommandPaletteTheme;

actions!(
    help,
    [
        /// Shows the keys that work where the keyboard is, or closes them
        /// if they are shown.
        ShowKeys,
        CloseKeys,
    ]
);

/// The key context of the view, which its bindings are limited to.
const KEY_CONTEXT: &str = "KeyHelp";

const WIDTH: f32 = 560.;
/// How far below the top of the window the view floats.
const TOP: f32 = 48.;
const MAX_HEIGHT: f32 = 480.;

/// The kind of a command whose name has none.
const NO_KIND: &str = "General";

/// Binds Cmd-/, which works anywhere in the window, and Escape while the
/// view has the keyboard.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-/", ShowKeys, Some(sidebar::KEY_CONTEXT)),
        KeyBinding::new("escape", CloseKeys, Some(KEY_CONTEXT)),
    ]);
}

/// The commands of one kind that have keys, as the view shows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownKeyGroup {
    /// As the palette writes it before the name, such as `Pane`.
    pub kind: String,
    /// Each with its name after the kind, in order of name.
    pub commands: Vec<ShownCommand>,
}

/// The `commands` that have keys, by kind, the kinds in order of name.
fn group_by_kind(commands: Vec<ShownCommand>) -> Vec<ShownKeyGroup> {
    let mut groups: Vec<ShownKeyGroup> = Vec::new();
    for command in commands {
        if command.keys.is_empty() {
            continue;
        }
        let (kind, name) = split_category(&command.name);
        let kind = kind.unwrap_or(NO_KIND);
        let shown = ShownCommand {
            name: name.to_owned(),
            keys: command.keys.clone(),
        };
        match groups.iter_mut().find(|group| group.kind == kind) {
            Some(group) => group.commands.push(shown),
            None => groups.push(ShownKeyGroup {
                kind: kind.to_owned(),
                commands: vec![shown],
            }),
        }
    }
    groups.sort_by(|a, b| a.kind.cmp(&b.kind));
    for group in &mut groups {
        group.commands.sort_by(|a, b| a.name.cmp(&b.name));
    }
    groups
}

/// The view of the keys.
pub struct KeyHelpView {
    groups: Vec<ShownKeyGroup>,
    focus: FocusHandle,
    theme: CommandPaletteTheme,
    scroll: ScrollHandle,
    /// What it says of the buttons of the shelf, while the window has it.
    shelf_note: Option<&'static str>,
}

/// What the view tells the window.
pub enum KeyHelpEvent {
    Dismissed,
}

impl gpui::EventEmitter<KeyHelpEvent> for KeyHelpView {}

impl KeyHelpView {
    fn new(
        commands: Vec<ShownCommand>,
        theme: CommandPaletteTheme,
        shelf_note: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            groups: group_by_kind(commands),
            focus: cx.focus_handle(),
            theme,
            scroll: ScrollHandle::new(),
            shelf_note,
        }
    }

    /// The keys shown, by kind.
    pub fn groups(&self) -> &[ShownKeyGroup] {
        &self.groups
    }

    fn close(&mut self, _: &CloseKeys, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(KeyHelpEvent::Dismissed);
    }

    fn kbd(&self, keys: &str) -> Option<gpui::Div> {
        let theme = &self.theme;
        crate::design::kbd_group(
            keys,
            theme.input_background,
            theme.border,
            theme.secondary_text,
            theme.font_size,
        )
    }
}

impl Render for KeyHelpView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme.clone();
        let small = px(crate::theme::small_text(theme.font_size));
        let mut rows = Vec::new();
        for (index, group) in self.groups.iter().enumerate() {
            rows.push(
                div()
                    .px_3()
                    .pt(px(if index == 0 { 4. } else { 10. }))
                    .pb(px(2.))
                    .text_size(small)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(theme.secondary_text))
                    .child(group.kind.to_uppercase())
                    .into_any_element(),
            );
            for command in &group.commands {
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .px_3()
                        .py(px(3.))
                        .child(div().truncate().child(command.name.clone()))
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .children(self.kbd(&command.keys)),
                        )
                        .into_any_element(),
                );
            }
        }
        div()
            .id("key-help")
            .debug_selector(|| "key-help".into())
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::close))
            .occlude()
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(hsla(theme.background))
            .border_1()
            .border_color(hsla(theme.border))
            .rounded(px(crate::theme::RADIUS_CARD))
            .shadow_lg()
            .font_family(theme.font_family.clone())
            .text_size(px(theme.font_size))
            .text_color(hsla(theme.text))
            .child(crate::design::top_highlight_bar(theme.background))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px_3()
                    .py_2()
                    .bg(hsla(theme.input_background))
                    .border_b_1()
                    .border_color(hsla(theme.input_border))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Keys"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_size(small)
                            .text_color(hsla(theme.secondary_text))
                            .children(self.kbd("Esc"))
                            .child("Close"),
                    ),
            )
            .child(
                div()
                    .px_3()
                    .pt(px(6.))
                    .text_size(small)
                    .text_color(hsla(theme.secondary_text))
                    .child("開く前に使っていた場所で効くキーです。キーのないコマンドも、⌘K のパレットから名前で探せます。"),
            )
            .children(self.shelf_note.map(|note| {
                div()
                    .debug_selector(|| "key-help-shelf".into())
                    .px_3()
                    .pt(px(4.))
                    .text_size(small)
                    .text_color(hsla(theme.secondary_text))
                    .child(note)
            }))
            .child(
                div()
                    .id("key-help-list")
                    .flex()
                    .flex_col()
                    .py_1()
                    .max_h(px(MAX_HEIGHT))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows),
            )
    }
}

/// The view while it is open in a window.
pub(crate) struct OpenKeyHelp {
    view: Entity<KeyHelpView>,
    _subscriptions: [Subscription; 2],
}

impl BentermWindow {
    /// The key help, while it is open.
    pub fn key_help(&self) -> Option<Entity<KeyHelpView>> {
        self.key_help.as_ref().map(|open| open.view.clone())
    }

    /// Opens the key help with the keys of the focused element and gives
    /// it the keyboard, or closes it if it is open.
    pub(crate) fn toggle_key_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.key_help.is_some() {
            self.close_key_help(window, cx);
            return;
        }
        // The keys are those of the pane the palette gives the keyboard
        // back to.
        self.close_command_palette(None, window, cx);
        let commands = commands_with_keys(window, cx);
        let theme = self.settings.theme().command_palette.clone();
        let shelf_note = self
            .shelf_shown()
            .then_some(crate::crew_shelf::SHELF_KEYS_NOTE);
        let view = cx.new(|cx| KeyHelpView::new(commands, theme, shelf_note, cx));
        let events = cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
            KeyHelpEvent::Dismissed => this.close_key_help(window, cx),
        });
        let focus = view.read(cx).focus.clone();
        let shown = view.entity_id();
        // The keyboard went somewhere else, such as a pane that was
        // clicked; the view goes away.
        let blur = cx.on_blur(&focus, window, move |this, _, cx| {
            if this
                .key_help
                .take_if(|open| open.view.entity_id() == shown)
                .is_some()
            {
                cx.notify();
            }
        });
        self.key_help = Some(OpenKeyHelp {
            view,
            _subscriptions: [events, blur],
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Closes the view and gives the keyboard back to the focused pane,
    /// or to the peek it was opened over.
    fn close_key_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.key_help.take().is_none() {
            return;
        }
        if !self.focus_peek(window, cx) {
            self.focus_selected(window, cx);
        }
        cx.notify();
    }

    /// The view floating over the top of the window, while it is open.
    pub(crate) fn key_help_overlay(&self) -> Option<impl IntoElement + use<>> {
        let terminal_bg = self.settings.theme().terminal.background;
        self.key_help.as_ref().map(|open| {
            div()
                .absolute()
                .inset_0()
                .child(crate::design::modal_scrim(terminal_bg))
                .child(
                    div()
                        .absolute()
                        .top(px(TOP))
                        .left_0()
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(crate::browser::covers())
                        .child(open.view.clone()),
                )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(name: &str, keys: &str) -> ShownCommand {
        ShownCommand {
            name: name.to_owned(),
            keys: keys.to_owned(),
        }
    }

    #[test]
    fn commands_with_keys_are_grouped_by_kind_in_order_of_name() {
        let groups = group_by_kind(vec![
            command("Tab: New Tab", "⌘T"),
            command("Pane: Split Right", "⌘D"),
            command("Pane: Equalize Panes", "⌃⌘="),
            command("Pane: Open Browser", ""),
            command("Quit", "⌘Q"),
        ]);
        assert_eq!(
            groups,
            vec![
                ShownKeyGroup {
                    kind: "General".to_owned(),
                    commands: vec![command("Quit", "⌘Q")],
                },
                ShownKeyGroup {
                    kind: "Pane".to_owned(),
                    commands: vec![
                        command("Equalize Panes", "⌃⌘="),
                        command("Split Right", "⌘D"),
                    ],
                },
                ShownKeyGroup {
                    kind: "Tab".to_owned(),
                    commands: vec![command("New Tab", "⌘T")],
                },
            ]
        );
    }
}
