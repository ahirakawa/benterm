//! What the buttons of a bot's row in the sidebar of before do, as
//! commands of a bot by its name: open it, edit it, stop or resume it,
//! and show the history of its memory. The menu of a bot's card on the
//! shelf offers them, and the command palette offers them for every bot,
//! on the shelf or not.
//!
//! They are the user's: they run from the window, and the API of the
//! socket has none of them.

use gpui::{Action, Context, InteractiveElement, Window};

use crate::BentermWindow;
use crate::command_palette::{Command, ShownCommand};

/// Opens the terminal of the bot with this name, starting it if needed.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = bot, no_json)]
pub struct OpenBot(pub String);

/// Opens the form of the bot with this name.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = bot, no_json)]
pub struct EditBot(pub String);

/// Stops the bot with this name until it is resumed.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = bot, no_json)]
pub struct StopBot(pub String);

/// Lets the stopped bot with this name work again.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = bot, no_json)]
pub struct ResumeBot(pub String);

/// Shows the versions of the memory of the bot with this name.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = bot, no_json)]
pub struct ShowBotMemory(pub String);

/// Whether `action` is one of these, which the palette lists by the
/// names of the bots and not as they are.
pub(crate) fn is_bot_command(action: &dyn Action) -> bool {
    let any = action.as_any();
    any.is::<OpenBot>()
        || any.is::<EditBot>()
        || any.is::<StopBot>()
        || any.is::<ResumeBot>()
        || any.is::<ShowBotMemory>()
}

/// The commands of a bot, in the order of its menu, with their names
/// there: Stop for a bot at work, Resume for a stopped one.
pub(crate) fn bot_menu(name: &str, stopped: bool) -> Vec<(&'static str, Box<dyn Action>)> {
    let name = name.to_owned();
    let stop: (&'static str, Box<dyn Action>) = if stopped {
        ("Resume", Box::new(ResumeBot(name.clone())))
    } else {
        ("Stop", Box::new(StopBot(name.clone())))
    };
    vec![
        ("Open", Box::new(OpenBot(name.clone()))),
        ("Edit", Box::new(EditBot(name.clone()))),
        stop,
        ("Memory History", Box::new(ShowBotMemory(name))),
    ]
}

impl BentermWindow {
    /// The commands of every bot for the palette.
    pub(crate) fn bot_palette_commands(&self) -> Vec<Command> {
        let mut commands = Vec::new();
        for bot in self.bots() {
            let name = &bot.name;
            let shown = |label: String| ShownCommand {
                name: label,
                keys: String::new(),
            };
            commands.push(Command {
                shown: shown(format!("Bot: {name}")),
                action: Box::new(OpenBot(name.clone())),
            });
            commands.push(Command {
                shown: shown(format!("Edit Bot: {name}")),
                action: Box::new(EditBot(name.clone())),
            });
            commands.push(if bot.stopped {
                Command {
                    shown: shown(format!("Resume Bot: {name}")),
                    action: Box::new(ResumeBot(name.clone())),
                }
            } else {
                Command {
                    shown: shown(format!("Stop Bot: {name}")),
                    action: Box::new(StopBot(name.clone())),
                }
            });
            commands.push(Command {
                shown: shown(format!("Bot Memory History: {name}")),
                action: Box::new(ShowBotMemory(name.clone())),
            });
        }
        commands
    }

    /// Runs `action` if it is a command of a bot.
    pub(crate) fn run_bot_command(
        &mut self,
        action: &dyn Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let any = action.as_any();
        if let Some(OpenBot(name)) = any.downcast_ref() {
            self.open_bot(name, window, cx);
        } else if let Some(EditBot(name)) = any.downcast_ref() {
            self.open_bot_form(Some(name), window, cx);
        } else if let Some(StopBot(name)) = any.downcast_ref() {
            self.stop_bot(name, window, cx);
        } else if let Some(ResumeBot(name)) = any.downcast_ref() {
            self.resume_bot(name, window, cx);
        } else if let Some(ShowBotMemory(name)) = any.downcast_ref() {
            self.open_memory_history(name, window, cx);
        }
    }

    /// The actions of the commands of the bots, for the root of the
    /// window.
    pub(crate) fn bot_command_actions<E: InteractiveElement>(
        &self,
        element: E,
        cx: &mut Context<Self>,
    ) -> E {
        element
            .on_action(cx.listener(|this, action: &OpenBot, window, cx| {
                this.run_bot_command(action, window, cx)
            }))
            .on_action(cx.listener(|this, action: &EditBot, window, cx| {
                this.run_bot_command(action, window, cx)
            }))
            .on_action(cx.listener(|this, action: &StopBot, window, cx| {
                this.run_bot_command(action, window, cx)
            }))
            .on_action(cx.listener(|this, action: &ResumeBot, window, cx| {
                this.run_bot_command(action, window, cx)
            }))
            .on_action(cx.listener(|this, action: &ShowBotMemory, window, cx| {
                this.run_bot_command(action, window, cx)
            }))
    }
}
