//! Themes of Ghostty and color presets of iTerm2 (`.itermcolors`) turned
//! into the `[palette]` and `[colors.terminal]` tables of the settings.
//!
//! The terminal colors are taken as the file gives them. The palette, the
//! colors of the rest of the window, is made from them: the background and
//! the text are the terminal's, the panels and the dim texts lie between
//! the two, and the accent and the colors of states are ANSI colors.

use std::collections::HashMap;

use crate::color::Rgba;
use crate::schema::{Appearance, Palette, TerminalColors};

/// The kind of file a theme came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeFormat {
    Ghostty,
    Iterm2,
}

/// A theme turned into the text of the settings.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportedTheme {
    pub format: ThemeFormat,
    /// TOML with a `[palette]` and a `[colors.terminal]` table, or the same
    /// tables under `[light]` or `[dark]`.
    pub toml: String,
    /// What the file has that was not read, and why, one line each.
    pub skipped: Vec<String>,
}

/// The keys of `[colors.terminal]` from `black` on, in the order of the
/// ANSI colors 0 to 15.
pub(crate) const ANSI: [&str; 16] = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
    "bright_black",
    "bright_red",
    "bright_green",
    "bright_yellow",
    "bright_blue",
    "bright_magenta",
    "bright_cyan",
    "bright_white",
];

const NO_SUCH_COLOR: &str = "the settings have no such color";

/// Reads `text`, a Ghostty theme or an iTerm2 color preset, and turns it
/// into settings. `name` is the theme's name, for a comment on top. Fails
/// when the text holds no color either of them could have.
pub fn import_theme(name: &str, text: &str) -> Result<ImportedTheme, String> {
    import_theme_for(name, text, None)
}

/// Like [`import_theme`], but with the tables under `[light]` or `[dark]`
/// when `appearance` is given, for the colors of that appearance only.
pub fn import_theme_for(
    name: &str,
    text: &str,
    appearance: Option<Appearance>,
) -> Result<ImportedTheme, String> {
    // An editor may have saved the file with a UTF-8 byte order mark.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let start = text.trim_start();
    let (format, colors, skipped) = if ["<?xml", "<!DOCTYPE", "<plist"]
        .iter()
        .any(|s| start.starts_with(s))
    {
        let (colors, skipped) = read_iterm(text)?;
        (ThemeFormat::Iterm2, colors, skipped)
    } else {
        let (colors, skipped) = read_ghostty(text);
        (ThemeFormat::Ghostty, colors, skipped)
    };
    if colors.is_empty() {
        return Err("no color of a Ghostty theme or an iTerm2 color preset was found".into());
    }
    Ok(ImportedTheme {
        format,
        toml: write_toml(name, format, &colors, appearance),
        skipped,
    })
}

/// The colors read, by their key in `[colors.terminal]`.
pub(crate) type Colors = HashMap<&'static str, Rgba>;

/// A Ghostty theme: lines of `key = value`, and comments that start with
/// `#`. A later line sets a key over an earlier one, as in Ghostty.
fn read_ghostty(text: &str) -> (Colors, Vec<String>) {
    let mut colors = Colors::new();
    let mut skipped = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut skip = |reason: String| skipped.push(format!("line {}: {reason}", index + 1));
        let Some((key, value)) = line.split_once('=') else {
            skip(format!("{line:?} is not a line like key = value"));
            continue;
        };
        let key = key.trim();
        let value = unquote(value.trim());
        let (setting, label, value) = if key == "palette" {
            let Some((number, color)) = value.split_once('=') else {
                skip(format!("palette: {value:?} is not like N=#rrggbb"));
                continue;
            };
            let number = number.trim();
            match number.parse::<usize>().ok().and_then(|n| ANSI.get(n)) {
                Some(setting) => (*setting, format!("palette {number}"), color.trim()),
                None => {
                    skip(format!(
                        "palette {number}: only the 16 ANSI colors, 0 to 15, are read"
                    ));
                    continue;
                }
            }
        } else {
            let setting = match key {
                "background" => "background",
                "foreground" => "foreground",
                "cursor-color" => "cursor",
                "cursor-text" => "cursor_text",
                "selection-background" => "selection_background",
                _ => {
                    skip(format!("{key}: {NO_SUCH_COLOR}"));
                    continue;
                }
            };
            (setting, key.to_owned(), value)
        };
        match ghostty_color(value) {
            Some(color) => {
                colors.insert(setting, color);
            }
            None => skip(format!("{label}: {value:?} is not a color like #rrggbb")),
        }
    }
    (colors, skipped)
}

fn unquote(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(value)
}

/// `#rrggbb` or `rrggbb`. Ghostty also takes names of X11 colors, which
/// are not read.
fn ghostty_color(value: &str) -> Option<Rgba> {
    let digits = value.strip_prefix('#').unwrap_or(value);
    if digits.len() != 6 {
        return None;
    }
    format!("#{digits}").parse().ok()
}

/// An iTerm2 preset: a property list whose dictionary maps names such as
/// `Ansi 0 Color` to dictionaries of components between 0 and 1.
fn read_iterm(text: &str) -> Result<(Colors, Vec<String>), String> {
    let not_a_preset = |reason: String| format!("the file is not an iTerm2 color preset: {reason}");
    let root = plist::parse(text).map_err(not_a_preset)?;
    let plist::Value::Dict(entries) = root else {
        return Err(not_a_preset("its top is not a dictionary".into()));
    };
    let mut colors = Colors::new();
    let mut skipped = Vec::new();
    for (name, value) in &entries {
        let Some(setting) = iterm_setting(name) else {
            skipped.push(format!("{name}: {NO_SUCH_COLOR}"));
            continue;
        };
        let plist::Value::Dict(components) = value else {
            skipped.push(format!("{name}: the color is not a dictionary"));
            continue;
        };
        match iterm_color(components) {
            Ok((color, space)) => {
                if let Some(space) = space {
                    skipped.push(format!("{name}: the color space {space} is read as sRGB"));
                }
                colors.insert(setting, color);
            }
            Err(reason) => skipped.push(format!("{name}: {reason}")),
        }
    }
    Ok((colors, skipped))
}

fn iterm_setting(name: &str) -> Option<&'static str> {
    match name {
        "Background Color" => Some("background"),
        "Foreground Color" => Some("foreground"),
        "Cursor Color" => Some("cursor"),
        "Cursor Text Color" => Some("cursor_text"),
        "Selection Color" => Some("selection_background"),
        _ => {
            let number = name.strip_prefix("Ansi ")?.strip_suffix(" Color")?;
            ANSI.get(number.parse::<usize>().ok()?).copied()
        }
    }
}

/// The color of a dictionary of components, and the name of its color
/// space when that is not one read as it is. iTerm2 writes sRGB and
/// Calibrated, the generic RGB of macOS, which is close enough to take
/// for sRGB; other spaces, such as P3, are taken for sRGB too, but told.
fn iterm_color(components: &[(String, plist::Value)]) -> Result<(Rgba, Option<String>), String> {
    let get = |key: &str| components.iter().find(|(k, _)| k == key).map(|(_, v)| v);
    let channel = |key: &str, required: bool| -> Result<u8, String> {
        match get(key) {
            Some(plist::Value::Number(n)) if n.is_finite() => {
                Ok((n.clamp(0., 1.) * 255.).round() as u8)
            }
            Some(_) => Err(format!("the {key} is not a number")),
            None if required => Err(format!("the color has no {key}")),
            None => Ok(255),
        }
    };
    let color = Rgba {
        r: channel("Red Component", true)?,
        g: channel("Green Component", true)?,
        b: channel("Blue Component", true)?,
        a: channel("Alpha Component", false)?,
    };
    let space = match get("Color Space") {
        Some(plist::Value::String(space)) if space != "sRGB" && space != "Calibrated" => {
            Some(space.clone())
        }
        _ => None,
    };
    Ok((color, space))
}

/// `from` moved `amount` of the way to `to`, opaque.
fn mix(from: Rgba, to: Rgba, amount: f32) -> Rgba {
    let channel = |from: u8, to: u8| {
        let (from, to) = (f32::from(from), f32::from(to));
        (from + (to - from) * amount).round() as u8
    };
    Rgba::rgb(
        channel(from.r, to.r),
        channel(from.g, to.g),
        channel(from.b, to.b),
    )
}

/// The keys of the palette whose colors are those of texts that must be
/// read: line numbers, second lines, notes of a warning.
const READ_AS_TEXT: [&str; 3] = ["text_muted", "text_dim", "warning"];

/// The contrast WCAG AA asks of body text.
const READABLE: f32 = 4.5;

/// The contrast ratio of WCAG 2 between two opaque colors.
fn contrast(a: Rgba, b: Rgba) -> f32 {
    let luminance = |c: Rgba| {
        let linear = |c: u8| {
            let c = f32::from(c) / 255.;
            if c <= 0.039_28 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The least amount from `start` on, in steps of a hundredth, at which
/// `color` stands out from `background` enough to be read. The amount
/// moves the color toward the foreground; when even the foreground falls
/// short, it is 1.
fn readable_amount(color: impl Fn(f32) -> Rgba, background: Rgba, start: f32) -> f32 {
    let mut step = (start * 100.).round() as u32;
    while step < 100 && contrast(color(step as f32 / 100.), background) < READABLE {
        step += 1;
    }
    step as f32 / 100.
}

fn percent(amount: f32) -> u32 {
    (amount * 100.).round() as u32
}

/// The palette made from the terminal colors, with a comment for each key
/// that says how. A key whose colors the theme does not have is left out,
/// so that the palette keeps its own.
pub(crate) fn palette(colors: &Colors) -> Vec<(&'static str, Rgba, String)> {
    let mut made = Vec::new();
    let background = colors.get("background").copied();
    let foreground = colors.get("foreground").copied();
    let opaque = |c: Rgba| Rgba { a: 255, ..c };
    // The amounts are those of the default palette, where each of these
    // lies between the background and the text. The texts in READ_AS_TEXT
    // are moved further toward the text when that is too little to read.
    let between = [
        ("panel", 0.04),
        ("elevated", 0.08),
        ("active", 0.12),
        ("border", 0.15),
        ("text_muted", 0.6),
        ("text_dim", 0.36),
    ];
    let from_ansi = [
        ("accent", 4, "blue"),
        ("success", 2, "green"),
        ("warning", 3, "yellow"),
        ("error", 1, "red"),
        ("review", 5, "magenta"),
    ];
    for key in Palette::KEYS {
        let entry = match *key {
            "background" | "terminal_background" => {
                background.map(|bg| (opaque(bg), "terminal background".to_owned()))
            }
            "text" => foreground.map(|fg| (opaque(fg), "terminal foreground".to_owned())),
            "diff_added" | "diff_removed" => {
                let ansi = if *key == "diff_added" { "green" } else { "red" };
                background
                    .zip(colors.get(ansi).copied())
                    .map(|(bg, c)| (mix(bg, c, 0.12), format!("background, 12% toward {ansi}")))
            }
            key => {
                if let Some((_, amount)) = between.iter().find(|(k, _)| *k == key) {
                    background.zip(foreground).map(|(bg, fg)| {
                        let bg = opaque(bg);
                        let amount = if READ_AS_TEXT.contains(&key) {
                            readable_amount(|t| mix(bg, fg, t), bg, *amount)
                        } else {
                            *amount
                        };
                        (
                            mix(bg, fg, amount),
                            format!("background, {}% toward foreground", percent(amount)),
                        )
                    })
                } else if let Some((_, _, ansi)) = from_ansi.iter().find(|(k, _, _)| *k == key) {
                    colors.get(ansi).map(|c| {
                        let c = opaque(*c);
                        match background.zip(foreground) {
                            Some((bg, fg)) if READ_AS_TEXT.contains(&key) => {
                                let bg = opaque(bg);
                                let amount = readable_amount(|t| mix(c, fg, t), bg, 0.);
                                if amount > 0. {
                                    (
                                        mix(c, fg, amount),
                                        format!(
                                            "{ansi}, {}% toward foreground to be read",
                                            percent(amount)
                                        ),
                                    )
                                } else {
                                    (c, ansi.to_string())
                                }
                            }
                            _ => (c, ansi.to_string()),
                        }
                    })
                } else {
                    None
                }
            }
        };
        if let Some((color, how)) = entry {
            made.push((*key, color, how));
        }
    }
    made
}

fn write_toml(
    name: &str,
    format: ThemeFormat,
    colors: &Colors,
    appearance: Option<Appearance>,
) -> String {
    let set = match appearance {
        None => "",
        Some(Appearance::Light) => "light.",
        Some(Appearance::Dark) => "dark.",
    };
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let kind = match format {
        ThemeFormat::Ghostty => "a Ghostty theme",
        ThemeFormat::Iterm2 => "an iTerm2 color preset",
    };
    let mut out = format!(
        "# The colors of {name}, converted from {kind} by benterm theme import.\n\
         # These tables take the place of [{set}palette] and [{set}colors.terminal] in\n\
         # the settings file, which cannot have either of them twice.\n"
    );
    let palette = palette(colors);
    if !palette.is_empty() {
        out.push_str(&format!(
            "\n# Made from the terminal colors.\n[{set}palette]\n"
        ));
        for (key, color, how) in palette {
            out.push_str(&format!("{key} = \"{color}\"  # {how}\n"));
        }
    }
    out.push_str(&format!("\n[{set}colors.terminal]\n"));
    for key in TerminalColors::KEYS {
        if let Some(color) = colors.get(key) {
            out.push_str(&format!("{key} = \"{color}\"\n"));
        }
    }
    out
}

/// Just enough of the XML property lists of macOS to read a preset.
mod plist {
    #[derive(Clone, Debug, PartialEq)]
    pub enum Value {
        Dict(Vec<(String, Value)>),
        Number(f64),
        String(String),
        /// An array, a date, data or a boolean, which a color never is.
        Other,
    }

    #[derive(Debug, PartialEq)]
    enum Token<'a> {
        Open(&'a str),
        Close(&'a str),
        /// `<true/>` and the like.
        Empty,
        Text(&'a str),
    }

    /// The value inside the `<plist>` element of `text`.
    pub fn parse(text: &str) -> Result<Value, String> {
        let tokens = tokenize(text)?;
        let mut at = 0;
        while let Some(token) = tokens.get(at) {
            at += 1;
            if *token == Token::Open("plist") {
                return value(&tokens, &mut at, 0);
            }
        }
        Err("it has no <plist> element".into())
    }

    fn tokenize(text: &str) -> Result<Vec<Token<'_>>, String> {
        let mut tokens = Vec::new();
        let mut rest = text;
        while !rest.is_empty() {
            let Some(open) = rest.find('<') else {
                push_text(&mut tokens, rest);
                break;
            };
            push_text(&mut tokens, &rest[..open]);
            rest = &rest[open..];
            let end = if rest.starts_with("<!--") {
                rest.find("-->").map(|i| i + 3)
            } else {
                rest.find('>').map(|i| i + 1)
            };
            let Some(end) = end else {
                return Err("a tag is not closed".into());
            };
            let tag = &rest[1..end - 1];
            rest = &rest[end..];
            if tag.starts_with('?') || tag.starts_with('!') {
                continue;
            }
            if let Some(name) = tag.strip_prefix('/') {
                tokens.push(Token::Close(name.trim()));
            } else if tag.ends_with('/') {
                tokens.push(Token::Empty);
            } else {
                let name = tag.split_whitespace().next().unwrap_or("");
                tokens.push(Token::Open(name));
            }
        }
        Ok(tokens)
    }

    fn push_text<'a>(tokens: &mut Vec<Token<'a>>, text: &'a str) {
        let text = text.trim();
        if !text.is_empty() {
            tokens.push(Token::Text(text));
        }
    }

    /// How deep dictionaries and arrays may be nested. A preset needs 2:
    /// the dictionary of colors and that of a color's components. The
    /// limit keeps a file nested deeper from overflowing the stack.
    const MAX_DEPTH: usize = 16;

    fn value(tokens: &[Token], at: &mut usize, depth: usize) -> Result<Value, String> {
        if depth >= MAX_DEPTH {
            return Err(format!(
                "dictionaries and arrays are nested deeper than {MAX_DEPTH}"
            ));
        }
        let token = tokens.get(*at).ok_or("the file ends inside a value")?;
        *at += 1;
        let name = match token {
            Token::Empty => return Ok(Value::Other),
            Token::Open(name) => *name,
            Token::Close(name) => return Err(format!("</{name}> closes nothing")),
            Token::Text(text) => return Err(format!("{text:?} is outside any element")),
        };
        match name {
            "dict" => {
                let mut entries = Vec::new();
                loop {
                    match tokens.get(*at) {
                        Some(Token::Close("dict")) => {
                            *at += 1;
                            return Ok(Value::Dict(entries));
                        }
                        Some(Token::Open("key")) => {
                            *at += 1;
                            let key = leaf(tokens, at, "key")?;
                            entries.push((key, value(tokens, at, depth + 1)?));
                        }
                        _ => return Err("a dictionary has something other than a key".into()),
                    }
                }
            }
            "array" => {
                while tokens.get(*at) != Some(&Token::Close("array")) {
                    value(tokens, at, depth + 1)?;
                }
                *at += 1;
                Ok(Value::Other)
            }
            "real" | "integer" => {
                let text = leaf(tokens, at, name)?;
                text.trim()
                    .parse()
                    .map(Value::Number)
                    .map_err(|_| format!("{text:?} is not a number"))
            }
            "string" => Ok(Value::String(leaf(tokens, at, name)?)),
            _ => {
                leaf(tokens, at, name)?;
                Ok(Value::Other)
            }
        }
    }

    /// The text of an element that holds only text, after its opening tag.
    fn leaf(tokens: &[Token], at: &mut usize, name: &str) -> Result<String, String> {
        let mut text = String::new();
        if let Some(Token::Text(t)) = tokens.get(*at) {
            text = unescape(t);
            *at += 1;
        }
        match tokens.get(*at) {
            Some(Token::Close(close)) if *close == name => {
                *at += 1;
                Ok(text)
            }
            _ => Err(format!("<{name}> is not closed")),
        }
    }

    fn unescape(text: &str) -> String {
        text.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&")
    }
}
