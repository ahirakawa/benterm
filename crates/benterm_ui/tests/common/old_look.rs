//! The settings of the window before the rack, the shelf and the edge:
//! the sidebar with its Workspaces, Bots and Sessions parts, the icons of
//! the kinds in its rows, and no line around the window.

/// The keys of `[ui]` that bring the window of before back.
const OLD: [&str; 4] = [
    "session_icons",
    "crew_shelf",
    "workspace_rack",
    "window_edge",
];

/// `text`, a settings file, with each key of [`OLD`] it does not set
/// itself set to false in its `[ui]`.
pub fn old_look(text: &str) -> String {
    let set = |key: &str| {
        text.lines()
            .any(|line| line.trim_start().starts_with(&format!("{key} =")))
    };
    let lines: String = OLD
        .iter()
        .filter(|key| !set(key))
        .map(|key| format!("{key} = false\n"))
        .collect();
    match text.find("[ui]\n") {
        Some(at) => {
            let after = at + "[ui]\n".len();
            format!("{}{lines}{}", &text[..after], &text[after..])
        }
        None => format!("[ui]\n{lines}\n{text}"),
    }
}

/// Puts the settings file at `file` on the window of before.
#[allow(dead_code)]
pub fn old_look_file(file: &std::path::Path) {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    std::fs::write(file, old_look(&text)).unwrap();
}
