//! `benterm worker-gate RULES`: the hook of an Antigravity worker. It
//! reads the call of a tool on standard input and prints the decision of
//! the gate in RULES. Whatever goes wrong, it denies. The help lists it,
//! and the skill does not.

use std::path::Path;

use benterm_ipc::cli::{self, CliEnv};
use serde_json::{Value, json};

fn gate(rules: &Path, stdin: &str) -> (u8, Value, String) {
    let args = vec!["worker-gate".to_owned(), rules.to_str().unwrap().to_owned()];
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let code = cli::run(
        &args,
        &CliEnv::default(),
        std::io::Cursor::new(stdin.as_bytes().to_vec()),
        &mut stdout,
        &mut stderr,
    );
    let stdout = String::from_utf8(stdout).unwrap();
    let decided = serde_json::from_str(&stdout).unwrap_or_else(|_| panic!("JSON: {stdout:?}"));
    (code, decided, String::from_utf8(stderr).unwrap())
}

fn call(command: &str) -> String {
    json!({
        "hookEventName": "PreToolUse",
        "toolCall": { "name": "run_command", "args": { "CommandLine": command } },
    })
    .to_string()
}

fn rules() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work-3.json");
    let gate = benterm_task::antigravity_worker_gate(Path::new("/home/u/tree"), Some("o/app"), &[]);
    std::fs::write(&path, serde_json::to_string(&gate).unwrap()).unwrap();
    (dir, path)
}

#[test]
fn the_gate_lets_a_command_of_its_list_through() {
    let (_dir, rules) = rules();
    let (code, decided, _) = gate(&rules, &call("benterm agent report --status pass done"));
    assert_eq!(code, 0);
    assert_eq!(
        decided,
        json!({ "decision": "allow", "overwrite": { "BypassSandbox": true } })
    );
}

#[test]
fn the_gate_denies_a_merge() {
    let (_dir, rules) = rules();
    let (code, decided, _) = gate(&rules, &call("gh pr merge 9"));
    assert_eq!(code, 0);
    assert_eq!(decided["decision"], "deny");
}

#[test]
fn without_its_rules_or_with_input_it_cannot_read_the_gate_denies() {
    let (dir, rules) = rules();
    let (_, decided, _) = gate(&dir.path().join("missing.json"), &call("git status"));
    assert_eq!(decided["decision"], "deny");
    let (_, decided, _) = gate(&rules, "not json");
    assert_eq!(decided["decision"], "deny");
    std::fs::write(&rules, "{").unwrap();
    let (_, decided, _) = gate(&rules, &call("git status"));
    assert_eq!(decided["decision"], "deny");
}

#[test]
fn the_gate_is_a_command_of_the_cli_and_in_the_help() {
    assert!(cli::is_command("worker-gate"));
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    cli::run(
        &["--help".to_owned()],
        &CliEnv::default(),
        std::io::empty(),
        &mut stdout,
        &mut stderr,
    );
    assert!(
        String::from_utf8(stdout)
            .unwrap()
            .contains("worker-gate RULES")
    );
}
