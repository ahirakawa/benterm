//! Quitting the app. The comments on a diff are kept only as long as the
//! app runs, so the user is told first when some were not sent.

use gpui::{App, Context, PromptButton, PromptLevel, Window};

use crate::{APP_NAME, BentermWindow, MainView};

/// Quits, unless a window asks first whether its comments may go.
pub(crate) fn quit(cx: &mut App) {
    for window in cx.windows() {
        let Some(window) = window.downcast::<BentermWindow>() else {
            continue;
        };
        let asks = window.update(cx, |root, window, cx| root.asks_to_quit(window, cx));
        if asks.unwrap_or(false) {
            return;
        }
    }
    cx.quit();
}

impl BentermWindow {
    /// Asks whether to quit when comments were not sent, and quits when
    /// that is confirmed. Returns whether it asks: nothing else is to quit
    /// then.
    pub(crate) fn asks_to_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.asking_to_quit {
            return true;
        }
        let unsent: Vec<_> = self
            .tasks()
            .into_iter()
            .filter(|row| row.task.closed.is_none())
            .filter_map(|row| {
                let count = self.unsent_comments(row.task.id, cx);
                (count > 0).then_some((row.workspace?, row.task.name, count))
            })
            .collect();
        let Some(&(first, ..)) = unsent.first() else {
            return false;
        };
        let names: Vec<&str> = unsent.iter().map(|(_, name, _)| name.as_str()).collect();
        let count: usize = unsent.iter().map(|(_, _, count)| count).sum();
        let detail = format!(
            "送っていない Diff のコメントが{count}件あります（{}）。終了すると消えます。",
            names.join("、")
        );
        // The first button is the one Return presses, which loses nothing.
        window.activate_window();
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("{APP_NAME} を終了しますか？"),
            Some(&detail),
            &[
                PromptButton::new("Show Comments"),
                PromptButton::new("Quit"),
                PromptButton::cancel("Cancel"),
            ],
            cx,
        );
        self.asking_to_quit = true;
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.asking_to_quit = false;
                match answer {
                    Ok(0) => {
                        this.select_workspace(first, window, cx);
                        this.show_view(MainView::Diff, window, cx);
                    }
                    Ok(1) => cx.quit(),
                    _ => {}
                }
            });
        })
        .detach();
        true
    }
}
