//! The settings as the settings screen shows them: a few sections of
//! the file, each key with its value as the file writes it and what it
//! does. The screen only shows them; it does not write the file.

use crate::schema::{AppearanceSetting, ClipboardWrite, Config};

/// A key of the file and its value in use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownSetting {
    /// As the file writes it, such as `pane_header`.
    pub key: String,
    /// As the file would write it, such as `true` or `"ask"`, or `なし`
    /// for a key that has no value.
    pub value: String,
    /// What the key does. Empty for a line of `[keys]`.
    pub note: &'static str,
}

/// A section of the file, as `[ui]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownSection {
    /// As the file writes it, such as `ui`.
    pub name: &'static str,
    pub settings: Vec<ShownSetting>,
}

fn setting(key: &str, value: impl Into<String>, note: &'static str) -> ShownSetting {
    ShownSetting {
        key: key.to_owned(),
        value: value.into(),
        note,
    }
}

fn quoted(text: &str) -> String {
    format!("{text:?}")
}

/// The sections the screen shows, in its order: `[ui]`, `[terminal]`,
/// `[keys]`, `[tasks]` and `[stall]`.
pub fn shown_settings(config: &Config) -> Vec<ShownSection> {
    let ui = &config.ui;
    let terminal = &config.terminal;
    let appearance = match ui.appearance {
        AppearanceSetting::System => "system",
        AppearanceSetting::Light => "light",
        AppearanceSetting::Dark => "dark",
    };
    let clipboard = match terminal.clipboard_write {
        ClipboardWrite::Ask => "ask",
        ClipboardWrite::Allow => "allow",
        ClipboardWrite::Deny => "deny",
    };
    let families: Vec<String> = terminal.font.family.iter().map(|f| quoted(f)).collect();
    let default_agent = match &config.tasks.default_agent {
        None => "なし".to_owned(),
        Some(task) => match &task.model {
            Some(model) => format!(
                "{{ agent = {}, model = {} }}",
                quoted(task.agent.name()),
                quoted(model)
            ),
            None => format!("{{ agent = {} }}", quoted(task.agent.name())),
        },
    };
    vec![
        ShownSection {
            name: "ui",
            settings: vec![
                setting(
                    "appearance",
                    quoted(appearance),
                    "色を macOS の外観に合わせるか、明るい色と暗い色のどちらかに決めます。",
                ),
                setting(
                    "pane_header",
                    ui.pane_header.to_string(),
                    "ペインの上に、動いているプログラムとフォルダーの行を出します。",
                ),
                setting(
                    "unfocused_pane_dim",
                    ui.unfocused_pane_dim.to_string(),
                    "キーボードのないペインを暗くする度合いです。0 で暗くしません。",
                ),
                setting(
                    "compact_session_rows",
                    ui.compact_session_rows.to_string(),
                    "セッションの一覧の行を1行にします。",
                ),
                setting(
                    "session_icons",
                    ui.session_icons.to_string(),
                    "セッションと Bot の行に印を付けます。",
                ),
                setting(
                    "crew_shelf",
                    ui.crew_shelf.to_string(),
                    "タブの下に、セッションと Bot の札を並べます。⌘⌥S でしまえます。",
                ),
                setting(
                    "workspace_rack",
                    ui.workspace_rack.to_string(),
                    "左の列に、ワークスペースの盤を並べます。crew_shelf と一緒に false にすると、前のサイドバーに戻ります。",
                ),
                setting(
                    "window_edge",
                    ui.window_edge.to_string(),
                    "返事待ちかエラーのセッションや Bot があるあいだ、窓の縁に色の線を引きます。",
                ),
            ],
        },
        ShownSection {
            name: "terminal",
            settings: vec![
                setting(
                    "font_family",
                    format!("[{}]", families.join(", ")),
                    "端末の文字のフォントです。前のものがないときは後ろのものを使います。",
                ),
                setting(
                    "font_size",
                    terminal.font.size.to_string(),
                    "端末の文字の大きさです。⌘+ と ⌘- で一時的に変えられます。",
                ),
                setting(
                    "line_height",
                    terminal.line_height.to_string(),
                    "行の高さを、文字の大きさの何倍にするかです。",
                ),
                setting(
                    "padding",
                    terminal.padding.to_string(),
                    "ペインの縁と文字の間の余白です。",
                ),
                setting(
                    "option_as_meta",
                    terminal.option_as_meta.to_string(),
                    "Option キーを、文字を打つ代わりにプログラムへの Meta として送ります。",
                ),
                setting(
                    "clipboard_write",
                    quoted(clipboard),
                    "プログラムがクリップボードに書くのを、聞くか、許すか、断るかです。",
                ),
                setting(
                    "images",
                    terminal.images.to_string(),
                    "プログラムが送る画像を端末に出します。",
                ),
            ],
        },
        ShownSection {
            name: "keys",
            settings: config
                .keys
                .iter()
                .map(|key| setting(&key.key, quoted(&key.command), ""))
                .collect(),
        },
        ShownSection {
            name: "tasks",
            settings: vec![
                setting(
                    "default_agent",
                    default_agent,
                    "New Task で、レイアウトを使わずに起動するエージェントです。",
                ),
                setting(
                    "layout",
                    config
                        .tasks
                        .layout
                        .as_deref()
                        .map_or_else(|| "なし".to_owned(), quoted),
                    "New Task が最初に選ぶレイアウトです。",
                ),
            ],
        },
        ShownSection {
            name: "stall",
            settings: vec![setting(
                "after_seconds",
                config.stall.after_seconds.to_string(),
                "作業中のエージェントの画面とファイルがこの秒数変わらないと、止まっている印を付けます。",
            )],
        },
    ]
}
