//! The keys in effect: the keys the app binds, with the `[keys]` of the
//! settings over them.
//!
//! The keys the views bind at start are kept as they are. Every time the
//! settings are read, the keymap is made again from them and from the
//! settings, so that a saved change applies at once and a key taken out
//! of the settings runs what it ran before.
//!
//! A key of the settings works where the command's own key works, or in
//! the whole window for a command without a key. It takes the key from
//! what the app binds it to among the views that have the keyboard
//! together while a pane has it: the window, the tabs, the panes and the
//! terminal, and from what the app binds it to everywhere, as Cmd-Q. The keys of a view on its own, such as the palette's arrows
//! or the keys inside copy mode, stay as they are.

use std::collections::HashMap;
use std::rc::Rc;

use benterm_config::KeySetting;
use benterm_ipc::KeyInfo;
use gpui::{Action, App, Global, KeyBinding, KeyBindingContextPredicate, KeybindingKeystroke};

use crate::command_match::{command_name, key_label};

/// The contexts that have the keyboard together while a pane has it,
/// from the window down: a key bound in one of them is shadowed by one
/// bound deeper, so a key of the settings takes it from all of them.
const PANE_CONTEXTS: &[&str] = &[
    crate::sidebar::KEY_CONTEXT,
    "TabGroup",
    "PaneGrid",
    crate::terminal_view::KEY_CONTEXT,
];

/// The keys the views bound at start.
struct DefaultKeys(Vec<KeyBinding>);

impl Global for DefaultKeys {}

/// Keeps the keys bound now as the app's own, which the settings are put
/// over. Call it once every view has bound its keys.
pub fn remember_defaults(cx: &mut App) {
    let bindings = cx.key_bindings().borrow().bindings().cloned().collect();
    cx.set_global(DefaultKeys(bindings));
}

/// Makes the keymap again from the app's own keys and `keys`. Returns
/// what to tell the user: each line of `keys` that was skipped, and each
/// key of the app's that runs another command now.
pub fn apply(keys: &[KeySetting], cx: &mut App) -> Vec<String> {
    if !cx.has_global::<DefaultKeys>() {
        remember_defaults(cx);
    }
    let mut kept = AppKeys::new(&cx.global::<DefaultKeys>().0);
    let mut added = Vec::new();
    let mut messages = Vec::new();
    let commands = Commands::new(cx);
    for setting in keys {
        let tell = |what: &str| format!("keys.{}: {what}", setting.key);
        let key = setting.key.trim();
        if key.split_whitespace().count() != 1 {
            messages.push(tell(
                "only one key can be bound, not a key after another; the line is skipped",
            ));
            continue;
        }
        let Some(keystroke) = keystroke_of(key, cx) else {
            messages.push(tell(
                "is not a key, as cmd-shift-d is one; the line is skipped",
            ));
            continue;
        };
        if setting.removes() {
            for index in kept.bound_to(&written(&keystroke)) {
                if kept.in_pane_contexts[index] {
                    kept.bindings[index] = None;
                }
            }
            continue;
        }
        if types_into_terminal(&keystroke) {
            messages.push(tell(
                "would no longer reach the terminal; hold cmd, ctrl or alt with it; the line is skipped",
            ));
            continue;
        }
        let Some(name) = commands.named(&setting.command) else {
            messages.push(tell(&format!(
                "no command is named {:?}; the line is skipped",
                setting.command
            )));
            continue;
        };
        let Ok(action) = cx.build_action(name, None) else {
            messages.push(tell(&format!(
                "{} cannot be bound to a key; the line is skipped",
                command_name(name)
            )));
            continue;
        };
        // Where the command's own key works, or the whole window.
        let context = kept
            .of_command(name)
            .and_then(KeyBinding::predicate)
            .or_else(|| {
                KeyBindingContextPredicate::parse(crate::sidebar::KEY_CONTEXT)
                    .ok()
                    .map(Rc::new)
            });
        let Ok(binding) = KeyBinding::load(key, action, context, false, None, cx) else {
            messages.push(tell(
                "is not a key, as cmd-shift-d is one; the line is skipped",
            ));
            continue;
        };
        let mut replaced = Vec::new();
        for index in kept.bound_to(&written(&keystroke)) {
            let Some(other) = &kept.bindings[index] else {
                continue;
            };
            let clashes = other.action().name() != name
                && (other.predicate() == binding.predicate()
                    // Bound everywhere, it works wherever the setting does.
                    || other.predicate().is_none()
                    || (kept.in_pane_contexts[index] && in_pane_contexts(&binding)));
            if clashes {
                replaced.push(command_name(other.action().name()));
                kept.bindings[index] = None;
            }
        }
        replaced.dedup();
        if !replaced.is_empty() {
            messages.push(tell(&format!(
                "runs {} in place of {}, which the app binds it to",
                command_name(name),
                replaced.join(" and ")
            )));
        }
        added.push(binding);
    }
    cx.clear_key_bindings();
    cx.bind_keys(kept.bindings.into_iter().flatten());
    // Bound last, they come before the app's own where both work.
    cx.bind_keys(added);
    messages
}

/// The key that runs `action` now, as the menus write it (`⇧⌘D`), or
/// `None` when no key runs it.
pub fn shortcut(action: &dyn Action, cx: &App) -> Option<String> {
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    // The binding added last comes first.
    let binding = keymap.bindings_for_action(action).last()?;
    Some(
        binding
            .keystrokes()
            .iter()
            .map(|keystroke| key_label(keystroke.modifiers(), keystroke.key()))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// The keys in effect, in the order they are bound, as `keys.list` tells
/// them.
pub fn keys_in_effect(cx: &App) -> Vec<KeyInfo> {
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    keymap
        .bindings()
        .map(|binding| KeyInfo {
            key: binding
                .keystrokes()
                .iter()
                .map(written)
                .collect::<Vec<_>>()
                .join(" "),
            command: command_name(binding.action().name()),
            context: binding.predicate().map(|predicate| predicate.to_string()),
        })
        .collect()
}

/// The app's own keys, each kept until a line of the settings takes it
/// away, looked up by key and by command so that the work of a line does
/// not grow with the keys of the app.
struct AppKeys {
    /// In the order they were bound; `None` for a key taken away.
    bindings: Vec<Option<KeyBinding>>,
    /// Whether each works in one of [`PANE_CONTEXTS`].
    in_pane_contexts: Vec<bool>,
    /// The indices of the bindings of each key, as [`written`] writes it.
    by_key: HashMap<String, Vec<usize>>,
    /// The indices of the bindings of each command.
    by_command: HashMap<&'static str, Vec<usize>>,
}

impl AppKeys {
    fn new(bindings: &[KeyBinding]) -> Self {
        let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();
        let mut by_command: HashMap<&'static str, Vec<usize>> = HashMap::new();
        for (index, binding) in bindings.iter().enumerate() {
            if let [keystroke] = binding.keystrokes() {
                by_key.entry(written(keystroke)).or_default().push(index);
            }
            by_command
                .entry(binding.action().name())
                .or_default()
                .push(index);
        }
        Self {
            bindings: bindings.iter().cloned().map(Some).collect(),
            in_pane_contexts: bindings.iter().map(in_pane_contexts).collect(),
            by_key,
            by_command,
        }
    }

    /// The indices of the bindings of `key`, taken away or not.
    fn bound_to(&self, key: &str) -> Vec<usize> {
        self.by_key.get(key).cloned().unwrap_or_default()
    }

    /// The first binding of `command` that is not taken away.
    fn of_command(&self, command: &str) -> Option<&KeyBinding> {
        self.by_command
            .get(command)?
            .iter()
            .find_map(|&index| self.bindings[index].as_ref())
    }
}

/// The commands of the app by name, looked up once for all the lines of
/// the settings.
struct Commands {
    /// By the name GPUI gives, as `pane::SplitRight`.
    exact: HashMap<&'static str, &'static str>,
    /// By the name the palette shows, in lower case.
    shown: HashMap<String, &'static str>,
}

impl Commands {
    fn new(cx: &App) -> Self {
        let mut exact = HashMap::new();
        let mut shown = HashMap::new();
        for &name in cx.all_action_names() {
            exact.entry(name).or_insert(name);
            shown
                .entry(command_name(name).to_ascii_lowercase())
                .or_insert(name);
        }
        Self { exact, shown }
    }

    /// The command whose name is `command`, as the palette shows it or
    /// as GPUI names it.
    fn named(&self, command: &str) -> Option<&'static str> {
        let wanted = command.trim();
        self.exact
            .get(wanted)
            .or_else(|| self.shown.get(&wanted.to_ascii_lowercase()))
            .copied()
    }
}

/// The keys named by a word rather than by the character they type.
const NAMED_KEYS: &[&str] = &[
    "enter",
    "tab",
    "space",
    "backspace",
    "escape",
    "delete",
    "insert",
    "up",
    "down",
    "left",
    "right",
    "home",
    "end",
    "pageup",
    "pagedown",
];

/// The keystroke `key` is read as, or `None` if it is no key: GPUI takes
/// any word as the name of a key, and a modifier alone as a key too.
fn keystroke_of(key: &str, cx: &App) -> Option<KeybindingKeystroke> {
    let action = gpui::NoAction.boxed_clone();
    let binding = KeyBinding::load(key, action, None, false, None, cx).ok()?;
    let [keystroke] = binding.keystrokes() else {
        return None;
    };
    let name = keystroke.key();
    let mut chars = name.chars();
    let one_character =
        matches!((chars.next(), chars.next()), (Some(c), None) if !c.is_whitespace());
    let function_key = name
        .strip_prefix('f')
        .and_then(|number| number.parse::<u8>().ok())
        .is_some_and(|number| (1..=35).contains(&number) && name == format!("f{number}"));
    (one_character || function_key || NAMED_KEYS.contains(&name)).then(|| keystroke.clone())
}

/// Whether `keystroke` types into the terminal: a character, Enter, Tab,
/// Space or Backspace with no modifier but shift.
fn types_into_terminal(keystroke: &KeybindingKeystroke) -> bool {
    let modifiers = keystroke.modifiers();
    let held = modifiers.platform || modifiers.control || modifiers.alt || modifiers.function;
    let key = keystroke.key();
    !held && (key.chars().count() == 1 || ["enter", "tab", "space", "backspace"].contains(&key))
}

/// Whether `binding` works in one of [`PANE_CONTEXTS`]: also one bound
/// without a context, which works everywhere.
fn in_pane_contexts(binding: &KeyBinding) -> bool {
    binding
        .predicate()
        .is_none_or(|predicate| PANE_CONTEXTS.contains(&predicate.to_string().as_str()))
}

/// `keystroke` as the settings write it, as `cmd-shift-d`.
fn written(keystroke: &KeybindingKeystroke) -> String {
    let modifiers = keystroke.modifiers();
    let mut text = String::new();
    for (held, name) in [
        (modifiers.platform, "cmd-"),
        (modifiers.control, "ctrl-"),
        (modifiers.alt, "alt-"),
        (modifiers.shift, "shift-"),
        (modifiers.function, "fn-"),
    ] {
        if held {
            text.push_str(name);
        }
    }
    text.push_str(keystroke.key());
    text
}
