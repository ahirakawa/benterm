//! The gate of a bot: the hook Claude Code runs before each tool that
//! writes a file, which refuses a write outside the bot's home, as the
//! place is once links and `..` are followed, and a write of the files in
//! the home that would change what Claude Code runs the bot with. It
//! decides with the home it is given alone, which is not in the home.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use benterm_task::{BotLaunch, bot_gate_decide, bot_settings};
use serde_json::{Value, json};

struct Place {
    _dir: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
}

fn place() -> Place {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let home = root.join("bots/keeper");
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join("MEMORY.md"), "").unwrap();
    Place {
        _dir: dir,
        root,
        home,
    }
}

fn call(tool: &str, field: &str, path: &Path) -> Value {
    json!({
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "tool_input": { field: path.to_str().unwrap(), "content": "x" },
        "cwd": "/home/u",
    })
}

fn denied(home: &Path, input: &Value) -> bool {
    match bot_gate_decide(home, input) {
        None => false,
        Some(decided) => {
            assert_eq!(decided["hookSpecificOutput"]["hookEventName"], "PreToolUse");
            assert!(
                decided["hookSpecificOutput"]["permissionDecisionReason"]
                    .as_str()
                    .is_some_and(|reason| !reason.is_empty())
            );
            decided["hookSpecificOutput"]["permissionDecision"] == "deny"
        }
    }
}

#[test]
fn a_write_in_the_home_is_left_to_the_permissions() {
    let place = place();
    for tool in ["Edit", "Write", "MultiEdit"] {
        assert!(!denied(
            &place.home,
            &call(tool, "file_path", &place.home.join("MEMORY.md"))
        ));
    }
    assert!(!denied(
        &place.home,
        &call("Write", "file_path", &place.home.join("notes/new/today.md"))
    ));
    assert!(!denied(
        &place.home,
        &call("NotebookEdit", "notebook_path", &place.home.join("a.ipynb"))
    ));
}

#[test]
fn a_write_outside_the_home_is_denied_by_every_tool() {
    let place = place();
    let outside = place.root.join("bots.json");
    for (tool, field) in [
        ("Edit", "file_path"),
        ("Write", "file_path"),
        ("MultiEdit", "file_path"),
        ("NotebookEdit", "notebook_path"),
    ] {
        assert!(denied(&place.home, &call(tool, field, &outside)), "{tool}");
    }
    // A home whose name the other begins with is not the home.
    let beside = place.root.join("bots/keeper-2/MEMORY.md");
    assert!(denied(&place.home, &call("Write", "file_path", &beside)));
}

#[test]
fn the_place_is_compared_after_the_links_and_the_dots_are_followed() {
    let place = place();
    let outside = place.root.join("outside");
    fs::create_dir(&outside).unwrap();
    symlink(&outside, place.home.join("link")).unwrap();
    symlink(place.root.join("bots.json"), place.home.join("file-link")).unwrap();
    symlink(place.root.join("nowhere"), place.home.join("dangling")).unwrap();
    for path in [
        place.home.join("link/x.md"),
        place.home.join("file-link"),
        place.home.join("dangling"),
        place.home.join("../../bots.json"),
        place.home.join("new/../../keeper-2/MEMORY.md"),
        place.home.join("link/../escaped.md"),
    ] {
        assert!(
            denied(&place.home, &call("Write", "file_path", &path)),
            "{}",
            path.display()
        );
    }
    // Dots that stay in the home are in it.
    let back = place.home.join("new/../MEMORY.md");
    assert!(!denied(&place.home, &call("Write", "file_path", &back)));
    // A home reached by a link is the same home.
    symlink(&place.home, place.root.join("home-link")).unwrap();
    let linked = place.root.join("home-link/MEMORY.md");
    assert!(!denied(&place.home, &call("Write", "file_path", &linked)));
}

#[test]
fn the_files_that_change_how_claude_code_runs_the_bot_are_denied_in_the_home() {
    let place = place();
    for name in [
        ".claude/settings.json",
        ".claude/settings.local.json",
        ".Claude/hooks/x.sh",
        "CLAUDE.md",
        "claude.local.md",
        ".mcp.json",
    ] {
        let path = place.home.join(name);
        assert!(
            denied(&place.home, &call("Write", "file_path", &path)),
            "{name}"
        );
    }
    // And by the deny list too, which Claude Code also holds its Bash to.
    let launch = BotLaunch {
        lifted: benterm_task::BotConstraint::ALL.to_vec(),
        ..BotLaunch::default()
    };
    let settings: Value = serde_json::from_str(&bot_settings(&launch)).unwrap();
    let deny: Vec<&str> = settings["permissions"]["deny"]
        .as_array()
        .unwrap()
        .iter()
        .map(|rule| rule.as_str().unwrap())
        .collect();
    for rule in [
        "Edit(./.claude/**)",
        "Edit(./CLAUDE.md)",
        "Edit(./CLAUDE.local.md)",
        "Edit(./.mcp.json)",
    ] {
        assert!(deny.contains(&rule), "{rule} in {deny:?}");
    }
}

#[test]
fn what_it_cannot_read_is_denied() {
    let place = place();
    let no_path = json!({ "tool_name": "Write", "tool_input": { "content": "x" } });
    assert!(denied(&place.home, &no_path));
    assert!(denied(&place.home, &json!("not a call")));
    // A home that is not there has nothing in it.
    let gone = place.root.join("gone");
    assert!(denied(
        &gone,
        &call("Write", "file_path", &gone.join("MEMORY.md"))
    ));
    // A relative path is taken from the directory of the call.
    let relative = json!({
        "tool_name": "Write",
        "tool_input": { "file_path": "MEMORY.md" },
        "cwd": place.home.to_str().unwrap(),
    });
    assert!(!denied(&place.home, &relative));
    let relative_out = json!({
        "tool_name": "Write",
        "tool_input": { "file_path": "../../bots.json" },
        "cwd": place.home.to_str().unwrap(),
    });
    assert!(denied(&place.home, &relative_out));
}

#[test]
fn the_hook_runs_before_every_tool_that_writes_and_blocks_when_it_fails() {
    let launch = BotLaunch {
        home: PathBuf::from("/home/u/Library/Application Support/benterm/bots/keeper"),
        benterm: PathBuf::from("/home/u/bin/benterm"),
        ..BotLaunch::default()
    };
    let settings: Value = serde_json::from_str(&bot_settings(&launch)).unwrap();
    let hooks = settings["hooks"]["PreToolUse"].as_array().unwrap();
    assert_eq!(hooks.len(), 1);
    assert_eq!(hooks[0]["matcher"], "Edit|Write|MultiEdit|NotebookEdit");
    let hook = &hooks[0]["hooks"][0];
    assert_eq!(hook["type"], "command");
    assert_eq!(hook["onFailure"], "block");
    assert_eq!(
        hook["command"],
        "'/home/u/bin/benterm' 'bot-gate' '/home/u/Library/Application Support/benterm/bots/keeper'"
    );
    // A settings file of the home cannot turn the hooks off.
    assert_eq!(settings["disableAllHooks"], false);
}

#[test]
fn the_bash_of_a_bot_runs_in_the_sandbox_and_only_its_own_commands_reach_out() {
    let lifted = BotLaunch {
        lifted: benterm_task::BotConstraint::ALL.to_vec(),
        repositories: vec![PathBuf::from("/home/u/src/app")],
        github: vec!["o/app".to_owned()],
        ..BotLaunch::default()
    };
    for launch in [BotLaunch::default(), lifted] {
        let settings: Value = serde_json::from_str(&bot_settings(&launch)).unwrap();
        let sandbox = &settings["sandbox"];
        assert_eq!(sandbox["enabled"], true);
        assert_eq!(sandbox["autoAllowBashIfSandboxed"], false);
        assert_eq!(sandbox["allowUnsandboxedCommands"], false);
        assert_eq!(sandbox["network"]["allowedDomains"], json!([]));
        // What runs outside the sandbox is a command the bot is allowed.
        let allow: Vec<String> = settings["permissions"]["allow"]
            .as_array()
            .unwrap()
            .iter()
            .map(|rule| rule.as_str().unwrap().to_owned())
            .collect();
        for excluded in sandbox["excludedCommands"].as_array().unwrap() {
            let rule = format!("Bash({})", excluded.as_str().unwrap());
            assert!(allow.contains(&rule), "{rule} in {allow:?}");
            assert!(!rule.starts_with("Bash(git "), "{rule}");
        }
    }
}
