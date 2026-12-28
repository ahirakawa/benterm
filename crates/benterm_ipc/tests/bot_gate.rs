//! `benterm bot-gate HOME`: the hook a bot's Claude Code runs before
//! each tool that writes a file. It reads the call on standard input and
//! denies a write outside HOME; for one in it, it prints nothing and
//! leaves the call to the permissions. Whatever goes wrong, it denies.
//! The help lists it, and the skill does not.

use std::path::Path;

use benterm_ipc::cli::{self, CliEnv};
use serde_json::{Value, json};

fn gate(args: &[&str], stdin: &str) -> (u8, String) {
    let mut words = vec!["bot-gate".to_owned()];
    words.extend(args.iter().map(|arg| (*arg).to_owned()));
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let code = cli::run(
        &words,
        &CliEnv::default(),
        std::io::Cursor::new(stdin.as_bytes().to_vec()),
        &mut stdout,
        &mut stderr,
    );
    (code, String::from_utf8(stdout).unwrap())
}

fn write(path: &Path) -> String {
    json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Write",
        "tool_input": { "file_path": path.to_str().unwrap(), "content": "x" },
    })
    .to_string()
}

fn decision(printed: &str) -> Value {
    let printed: Value = serde_json::from_str(printed).unwrap_or_else(|_| panic!("{printed:?}"));
    printed["hookSpecificOutput"]["permissionDecision"].clone()
}

#[test]
fn the_gate_denies_outside_the_home_and_leaves_the_home_to_the_permissions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let home = root.join("bots/keeper");
    std::fs::create_dir_all(&home).unwrap();
    let home_arg = home.to_str().unwrap();

    let (code, printed) = gate(&[home_arg], &write(&home.join("MEMORY.md")));
    assert_eq!(code, 0);
    assert_eq!(printed.trim(), "");

    let (code, printed) = gate(&[home_arg], &write(&home.join("../../bots.json")));
    assert_eq!(code, 0);
    assert_eq!(decision(&printed), "deny");
}

#[test]
fn without_its_home_or_with_input_it_cannot_read_the_gate_denies() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let inside = write(&home.join("MEMORY.md"));
    let (code, printed) = gate(&[], &inside);
    assert_eq!(code, 0);
    assert_eq!(decision(&printed), "deny");
    let (_, printed) = gate(&[home.to_str().unwrap()], "not json");
    assert_eq!(decision(&printed), "deny");
    let (_, printed) = gate(&[home.join("gone").to_str().unwrap()], &inside);
    assert_eq!(decision(&printed), "deny");
}

#[test]
fn the_gate_is_a_command_of_the_cli_and_in_the_help_but_not_in_the_skill() {
    assert!(cli::is_command("bot-gate"));
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    cli::run(
        &["--help".to_owned()],
        &CliEnv::default(),
        std::io::empty(),
        &mut stdout,
        &mut stderr,
    );
    assert!(String::from_utf8(stdout).unwrap().contains("bot-gate HOME"));
    let skill = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills/benterm/SKILL.md"),
    )
    .unwrap();
    assert!(!skill.contains("bot-gate"));
}
