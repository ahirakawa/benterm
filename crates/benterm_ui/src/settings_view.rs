//! The settings screen: Cmd-, shows the settings in use by section, with
//! the file they come from, and the hints of the empty screens that were
//! hidden, each with a button that shows it again. It does not write the
//! settings file; Open opens the file in the app the system opens it
//! with. Escape or Cmd-, gives the keyboard back.

use std::path::{Path, PathBuf};

use benterm_config::ShownSection;
use benterm_layout::Hint;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, KeyBinding, MouseButton, ParentElement, Render, ScrollHandle,
    StatefulInteractiveElement, Styled, Subscription, Window, actions, div, px,
};

use crate::BentermWindow;
use crate::hints::{hidden_hints, hint_name, set_hidden};
use crate::sidebar;
use crate::terminal_view::hsla;
use crate::theme::CommandPaletteTheme;

actions!(
    settings,
    [
        /// Shows the settings in use, or closes them if they are shown.
        ShowSettings,
        CloseSettings,
    ]
);

/// The key context of the view, which its bindings are limited to.
const KEY_CONTEXT: &str = "SettingsView";

const WIDTH: f32 = 640.;
/// How far below the top of the window the view floats.
const TOP: f32 = 48.;
const MAX_HEIGHT: f32 = 520.;

/// Binds Cmd-,, which works anywhere in the window, and Escape while the
/// view has the keyboard.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-,", ShowSettings, Some(sidebar::KEY_CONTEXT)),
        KeyBinding::new("escape", CloseSettings, Some(KEY_CONTEXT)),
    ]);
}

/// The view of the settings.
pub struct SettingsView {
    sections: Vec<ShownSection>,
    file: Option<PathBuf>,
    focus: FocusHandle,
    theme: CommandPaletteTheme,
    scroll: ScrollHandle,
}

/// What the view tells the window.
pub enum SettingsViewEvent {
    Dismissed,
}

impl gpui::EventEmitter<SettingsViewEvent> for SettingsView {}

impl SettingsView {
    /// The settings shown, by section.
    pub fn sections(&self) -> &[ShownSection] {
        &self.sections
    }

    /// The settings file the settings come from, if they come from one.
    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// The hints that are hidden now, which the view can show again.
    pub fn hidden_hints(&self, cx: &App) -> Vec<Hint> {
        hidden_hints(cx)
    }

    fn close(&mut self, _: &CloseSettings, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(SettingsViewEvent::Dismissed);
    }

    fn heading(&self, text: String) -> AnyElement {
        div()
            .px_3()
            .pt(px(10.))
            .pb(px(2.))
            .text_size(px(crate::theme::small_text(self.theme.font_size)))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hsla(self.theme.secondary_text))
            .child(text)
            .into_any_element()
    }

    fn note(&self, text: impl Into<gpui::SharedString>) -> AnyElement {
        div()
            .px_3()
            .py(px(3.))
            .text_size(px(crate::theme::small_text(self.theme.font_size)))
            .text_color(hsla(self.theme.secondary_text))
            .child(text.into())
            .into_any_element()
    }

    fn button(
        &self,
        id: &'static str,
        label: &'static str,
        on_click: impl Fn(&mut App) + 'static,
    ) -> AnyElement {
        let theme = &self.theme;
        div()
            .id(id)
            .debug_selector(move || id.into())
            .flex_none()
            .px_2()
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(theme.border))
            .cursor_pointer()
            .hover(|button| button.bg(hsla(theme.selected_background)))
            .child(label)
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                on_click(cx);
            })
            .into_any_element()
    }

    fn file_rows(&self) -> Vec<AnyElement> {
        let theme = &self.theme;
        let Some(path) = self.file.clone() else {
            return vec![self.note(
                "設定ファイルがないので、どれも最初の値です。ファイルの書き方は README の Settings にあります。",
            )];
        };
        let open = self.button("settings-open-file", "Open", move |cx| {
            // The system opens a file URL in the app it opens the file
            // with.
            if let Ok(url) = url::Url::from_file_path(&path) {
                cx.open_url(url.as_str());
            }
        });
        vec![
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .px_3()
                .py(px(3.))
                .child(
                    div()
                        .truncate()
                        .text_color(hsla(theme.text))
                        .child(self.file_label()),
                )
                .child(open)
                .into_any_element(),
            self.note("この画面では値を変えられません。ファイルを書き換えて保存すると、すぐに反映されます。"),
        ]
    }

    /// The file as it is shown: under the home folder as `~/…`.
    fn file_label(&self) -> String {
        let Some(path) = &self.file else {
            return String::new();
        };
        let home = std::env::var_os("HOME").map(PathBuf::from);
        match home
            .as_deref()
            .and_then(|home| path.strip_prefix(home).ok())
        {
            Some(rest) => format!("~/{}", rest.display()),
            None => path.display().to_string(),
        }
    }

    fn setting_rows(&self) -> Vec<AnyElement> {
        let theme = &self.theme;
        let small = px(crate::theme::small_text(theme.font_size));
        let mut rows = Vec::new();
        for section in &self.sections {
            rows.push(self.heading(format!("[{}]", section.name)));
            if section.settings.is_empty() {
                rows.push(self.note("ファイルに書いたものはありません。"));
            }
            for setting in &section.settings {
                rows.push(
                    div()
                        .flex()
                        .flex_col()
                        .px_3()
                        .py(px(3.))
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .gap(px(12.))
                                .child(div().truncate().child(setting.key.clone()))
                                .child(div().flex_none().child(setting.value.clone())),
                        )
                        .when(!setting.note.is_empty(), |row| {
                            row.child(
                                div()
                                    .text_size(small)
                                    .text_color(hsla(theme.secondary_text))
                                    .child(setting.note),
                            )
                        })
                        .into_any_element(),
                );
            }
        }
        rows
    }

    fn hint_rows(&self, cx: &App) -> Vec<AnyElement> {
        let hidden = hidden_hints(cx);
        let mut rows = vec![self.heading("隠した案内".to_owned())];
        if hidden.is_empty() {
            rows.push(self.note("隠した案内はありません。"));
        }
        for hint in hidden {
            let id = match hint {
                Hint::Bots => "settings-restore-bots",
                Hint::Agents => "settings-restore-agents",
                Hint::Issues => "settings-restore-issues",
            };
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px_3()
                    .py(px(3.))
                    .child(hint_name(hint))
                    .child(self.button(id, "Show", move |cx| set_hidden(hint, false, cx)))
                    .into_any_element(),
            );
        }
        rows
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme.clone();
        let small = px(crate::theme::small_text(theme.font_size));
        let mut rows = vec![self.heading("設定ファイル".to_owned())];
        rows.extend(self.file_rows());
        // Before the long list of settings, so that a hint shows again
        // without scrolling.
        rows.extend(self.hint_rows(cx));
        rows.extend(self.setting_rows());
        div()
            .id("settings-view")
            .debug_selector(|| "settings-view".into())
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
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Settings"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_size(small)
                            .text_color(hsla(theme.secondary_text))
                            .children(crate::design::kbd_group(
                                "Esc",
                                theme.input_background,
                                theme.border,
                                theme.secondary_text,
                                theme.font_size,
                            ))
                            .child("Close"),
                    ),
            )
            .child(
                div()
                    .id("settings-list")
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
pub(crate) struct OpenSettingsView {
    view: Entity<SettingsView>,
    _subscriptions: [Subscription; 2],
}

impl BentermWindow {
    /// The settings screen, while it is open.
    pub fn settings_view(&self) -> Option<Entity<SettingsView>> {
        self.settings_view.as_ref().map(|open| open.view.clone())
    }

    /// Opens the settings screen and gives it the keyboard, or closes it
    /// if it is open.
    pub(crate) fn toggle_settings_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_view.is_some() {
            self.close_settings_view(window, cx);
            return;
        }
        self.close_command_palette(None, window, cx);
        let theme = self.settings.theme().command_palette.clone();
        let sections = self.settings.shown().to_vec();
        let file = self.settings.file().map(Path::to_owned);
        let view = cx.new(|cx| SettingsView {
            sections,
            file,
            focus: cx.focus_handle(),
            theme,
            scroll: ScrollHandle::new(),
        });
        let events = cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
            SettingsViewEvent::Dismissed => this.close_settings_view(window, cx),
        });
        let focus = view.read(cx).focus.clone();
        let shown = view.entity_id();
        // The keyboard went somewhere else, such as a pane that was
        // clicked; the view goes away.
        let blur = cx.on_blur(&focus, window, move |this, _, cx| {
            if this
                .settings_view
                .take_if(|open| open.view.entity_id() == shown)
                .is_some()
            {
                cx.notify();
            }
        });
        self.settings_view = Some(OpenSettingsView {
            view,
            _subscriptions: [events, blur],
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Closes the view and gives the keyboard back to the focused pane,
    /// or to the peek it was opened over.
    fn close_settings_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_view.take().is_none() {
            return;
        }
        if !self.focus_peek(window, cx) {
            self.focus_selected(window, cx);
        }
        cx.notify();
    }

    /// The view floating over the top of the window, while it is open.
    pub(crate) fn settings_view_overlay(&self) -> Option<impl IntoElement + use<>> {
        let terminal_bg = self.settings.theme().terminal.background;
        self.settings_view.as_ref().map(|open| {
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
