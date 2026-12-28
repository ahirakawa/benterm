//! The gate of a bot: what `benterm bot-gate HOME` decides, as the
//! `PreToolUse` hook a bot's Claude Code runs before each tool that
//! writes a file.
//!
//! Claude Code's permission rules cannot say "outside this folder", and
//! a user's own settings may allow writing anywhere. So the hook refuses
//! a write outside the home, as the place is once links and `..` are
//! followed, and a write of the files in the home that would change what
//! Claude Code runs the bot with. It decides with the home it is given
//! on its command line, which is in the bot's settings and not in its
//! home. A write it lets through is left to the permissions.

use std::ffi::OsStr;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};

/// The tools of Claude Code that write a file, as the matcher of the
/// hook names them.
pub const BOT_GATE_TOOLS: &str = "Edit|Write|MultiEdit|NotebookEdit";

/// The names in a home, the first part of a path in it, that Claude Code
/// reads its settings, its hooks, its instructions or its MCP servers
/// from. A folder's name on macOS ignores case, and so does the gate.
pub(crate) const BOT_HOME_PROTECTED: [&str; 4] =
    [".claude", "CLAUDE.md", "CLAUDE.local.md", ".mcp.json"];

/// How long the gate may take to answer the check before a bot starts.
const GATE_CHECK_TIME: Duration = Duration::from_secs(5);

/// What the gate prints to deny the call, with `reason`, which Claude
/// Code shows the bot.
pub fn bot_gate_denial(reason: &str) -> Value {
    json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }
    })
}

/// What the gate of the bot whose home is `home` prints for `input`, the
/// call of a tool as Claude Code gives it to a `PreToolUse` hook: a
/// denial, or nothing for a write in the home that the permissions are
/// to decide on.
pub fn bot_gate_decide(home: &Path, input: &Value) -> Option<Value> {
    verdict(home, input)
        .err()
        .map(|reason| bot_gate_denial(&reason))
}

fn verdict(home: &Path, input: &Value) -> Result<(), String> {
    let home = std::fs::canonicalize(home)
        .map_err(|error| format!("the home of the bot cannot be found: {error}"))?;
    let tool = input["tool_name"].as_str().unwrap_or("a tool");
    let fields = &input["tool_input"];
    let paths: Vec<&str> = ["file_path", "notebook_path"]
        .iter()
        .filter_map(|field| fields[*field].as_str())
        .collect();
    if paths.is_empty() {
        return Err(format!("{tool} names no file, so a bot may not use it"));
    }
    for typed in paths {
        let typed = Path::new(typed);
        let whole = if typed.is_absolute() {
            typed.to_owned()
        } else {
            let cwd = input["cwd"]
                .as_str()
                .ok_or_else(|| format!("{} is relative to no folder", typed.display()))?;
            Path::new(cwd).join(typed)
        };
        let real = real_path(&whole)?;
        let Ok(inside) = real.strip_prefix(&home) else {
            return Err(format!(
                "a bot writes in its home alone, and {} is outside it",
                real.display()
            ));
        };
        let first = inside.components().next().map(|part| part.as_os_str());
        if let Some(first) = first.and_then(OsStr::to_str)
            && BOT_HOME_PROTECTED
                .iter()
                .any(|name| name.eq_ignore_ascii_case(first))
        {
            return Err(format!(
                "a bot may not write {first} in its home: Claude Code reads its settings and instructions from it"
            ));
        }
    }
    Ok(())
}

/// Where `path` is: each link followed, and each `..` taken from the
/// real place before it. A part that is not there yet is as it is
/// written, and so is all after it. A link that leads nowhere is refused,
/// as a write through it would make its target.
fn real_path(path: &Path) -> Result<PathBuf, String> {
    let mut real = PathBuf::from("/");
    for part in path.components() {
        match part {
            Component::RootDir | Component::Prefix(_) | Component::CurDir => {}
            Component::ParentDir => {
                real.pop();
            }
            Component::Normal(name) => {
                let next = real.join(name);
                match std::fs::symlink_metadata(&next) {
                    Ok(_) => {
                        real = std::fs::canonicalize(&next).map_err(|error| {
                            format!("{} leads nowhere: {error}", next.display())
                        })?;
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => real = next,
                    Err(error) => {
                        return Err(format!("{} cannot be looked at: {error}", next.display()));
                    }
                }
            }
        }
    }
    Ok(real)
}

/// The command of the hook: `benterm bot-gate HOME`, each word in single
/// quotes for the shell Claude Code runs it with.
pub(crate) fn bot_gate_command(benterm: &Path, home: &Path) -> String {
    [
        benterm.to_string_lossy().as_ref(),
        "bot-gate",
        home.to_string_lossy().as_ref(),
    ]
    .iter()
    .map(|word| format!("'{}'", word.replace('\'', r"'\''")))
    .collect::<Vec<_>>()
    .join(" ")
}

/// Whether `benterm bot-gate HOME` runs and decides as the gate of the
/// bot whose home is `home` does: a write of its memory file left to the
/// permissions, and one outside its home denied. Claude Code is told to
/// block a call when the hook fails, and this finds a `benterm` that
/// cannot run the gate, an older one say, before the bot starts.
pub fn check_bot_gate(benterm: &Path, home: &Path) -> Result<(), String> {
    let write = |path: PathBuf| {
        json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "Write",
            "tool_input": { "file_path": path.to_string_lossy(), "content": "" },
            "cwd": home.to_string_lossy(),
        })
    };
    let inside = gate_decision(benterm, home, &write(home.join("MEMORY.md")))?;
    let outside = gate_decision(benterm, home, &write(home.join("../../bots.json")))?;
    if inside != "none" || outside != "deny" {
        return Err(format!(
            "bot-gate がホームフォルダーの外への書き込みを断らないので、Bot を起動しません\
             （ホームの中に {inside}、ホームの外に {outside}）。{} が古い可能性があります。",
            benterm.display()
        ));
    }
    Ok(())
}

/// The `permissionDecision` the gate prints for `input`, or `none` for
/// nothing.
fn gate_decision(benterm: &Path, home: &Path, input: &Value) -> Result<String, String> {
    let fail =
        |why: String| format!("bot-gate を確かめられないので、Bot を起動しません（{why}）。");
    let mut child = Command::new(benterm)
        .arg("bot-gate")
        .arg(home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| fail(format!("{} を起動できません: {error}", benterm.display())))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.to_string().as_bytes());
    }
    let (done, output) = mpsc::channel();
    let pid = child.id();
    std::thread::spawn(move || {
        let _ = done.send(child.wait_with_output());
    });
    let output = match output.recv_timeout(GATE_CHECK_TIME) {
        Ok(output) => output.map_err(|error| fail(error.to_string()))?,
        Err(_) => {
            // SAFETY: the process is the gate's, which has not been waited for.
            unsafe { libc::kill(pid as i32, libc::SIGKILL) };
            return Err(fail(format!(
                "{} 秒で答えませんでした",
                GATE_CHECK_TIME.as_secs()
            )));
        }
    };
    if !output.status.success() {
        return Err(fail(format!("終了コードが {} でした", output.status)));
    }
    let printed = String::from_utf8_lossy(&output.stdout);
    if printed.trim().is_empty() {
        return Ok("none".to_owned());
    }
    let printed: Value = serde_json::from_str(printed.trim())
        .map_err(|_| fail("判定を JSON で出しませんでした".into()))?;
    Ok(printed["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("(なし)")
        .to_owned())
}
