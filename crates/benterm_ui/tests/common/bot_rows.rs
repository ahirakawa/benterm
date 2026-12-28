//! The buttons of the row of a bot in the sidebar of before, pressed as
//! the commands of the bot that the menu of its card on the shelf and the
//! command palette run.

use benterm_ui::BentermWindow;
use benterm_ui::bot_commands::{EditBot, OpenBot, ResumeBot, ShowBotMemory, StopBot};
use gpui::{Action, VisualTestContext, WindowHandle};

/// Runs what `selector`, a button of the row of a bot, does, and says
/// whether it was one: `bot-N`, `bot-edit-N`, `bot-stop-N`,
/// `bot-resume-N` or `bot-history-N`, with N the place of the bot in
/// the list.
pub fn press_bot_row(
    selector: &str,
    window: WindowHandle<BentermWindow>,
    cx: &mut VisualTestContext,
) -> bool {
    let Some((kind, at)) = selector.rsplit_once('-') else {
        return false;
    };
    let Ok(at) = at.parse::<usize>() else {
        return false;
    };
    let Some(name) = window
        .read_with(cx, |root, _| {
            root.bots().get(at).map(|bot| bot.name.clone())
        })
        .unwrap()
    else {
        return false;
    };
    let action: Box<dyn Action> = match kind {
        "bot" => Box::new(OpenBot(name)),
        "bot-edit" => Box::new(EditBot(name)),
        "bot-stop" => Box::new(StopBot(name)),
        "bot-resume" => Box::new(ResumeBot(name)),
        "bot-history" => Box::new(ShowBotMemory(name)),
        _ => return false,
    };
    cx.update(|window, cx| window.dispatch_action(action, cx));
    true
}
