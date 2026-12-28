//! The built-in themes in the command palette: choosing one draws the
//! window with it until the config file is saved, and the bar says the
//! line of the file that keeps it. The file is not changed.

use gpui::{Action, Context};

use crate::BentermWindow;

/// Draws the window with the built-in theme of this name for a while.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = theme, no_json)]
pub struct TryTheme(pub String);

impl BentermWindow {
    /// What the bar says about the theme tried, while it says it.
    pub fn theme_notice(&self) -> Option<&str> {
        self.theme_notice.as_deref()
    }

    pub(crate) fn try_theme(&mut self, name: &str, cx: &mut Context<Self>) {
        if benterm_config::builtin_theme(name).is_none() {
            return;
        }
        if self.settings.try_theme(name) {
            self.spread_theme(cx);
        }
        self.theme_notice = Some(format!(
            "{name} を試しに当てています。設定ファイルは書き換えていません。\
             続けて使うなら、[ui] に theme = \"{name}\" と書いてください。"
        ));
        self.dismissed = false;
        cx.notify();
    }
}
