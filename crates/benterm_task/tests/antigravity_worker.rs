//! What a worker of Antigravity is started with: `agy` with settings for
//! this run alone, which trust its worktree and keep its commands in the
//! terminal's sandbox, and a hook in the worktree that runs the gate.
//! The gate lets through only the commands of the list, decides itself
//! which of them run outside the sandbox, and keeps the agent off the
//! hook's file and out of other folders.

use std::path::Path;

use benterm_task::{
    ANTIGRAVITY_HOOKS_FILE, antigravity_worker_command, antigravity_worker_gate,
    antigravity_worker_hooks, antigravity_worker_settings, check_worker_gate, exclude_from_commits,
    find_program, git_common_dir, place_worker_file,
};
use serde_json::{Value, json};

const WORKTREE: &str = "/home/u/trees/app-bot-work-3";

fn checks() -> Vec<String> {
    vec!["cargo test --workspace".into()]
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item.as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn the_settings_trust_the_worktree_and_keep_commands_in_the_sandbox() {
    let settings: Value = serde_json::from_str(&antigravity_worker_settings(
        Path::new(WORKTREE),
        Some("o/app"),
        &checks(),
    ))
    .unwrap();
    assert_eq!(settings["trustedWorkspaces"], json!([WORKTREE]));
    assert_eq!(settings["enableTerminalSandbox"], true);
    assert_eq!(settings["agentMode"], "accept-edits");
    assert_eq!(settings["toolPermission"], "request-review");
    let allow = strings(&settings["permissions"]["allow"]);
    for rule in [
        "command(git add)",
        "command(git commit)",
        "command(git push origin HEAD)",
        "command(gh pr create -R o/app)",
        "command(benterm agent report)",
        "command(cargo test --workspace)",
    ] {
        assert!(allow.iter().any(|r| r == rule), "{rule} in {allow:?}");
    }
    assert!(
        !allow.iter().any(|rule| rule.contains("merge")),
        "{allow:?}"
    );
}

#[test]
fn without_a_github_repository_no_pull_request_is_allowed() {
    let settings = antigravity_worker_settings(Path::new(WORKTREE), None, &[]);
    assert!(!settings.contains("gh pr create"), "{settings}");
    let gate = antigravity_worker_gate(Path::new(WORKTREE), None, &[]);
    assert_eq!(
        decide(&gate, run("gh pr create -R o/app --title t"))["decision"],
        "deny"
    );
}

#[test]
fn the_command_puts_the_settings_after_the_roles_options_and_the_prompt_last() {
    let command = antigravity_worker_command(
        vec!["--model".into(), "m".into(), "--mode".into(), "auto".into()],
        Path::new(WORKTREE),
        Some("o/app"),
        &checks(),
        "-直す",
    );
    assert_eq!(command[0], "agy");
    let at = command.iter().rposition(|arg| arg == "--settings").unwrap();
    assert!(at > command.iter().position(|arg| arg == "--mode").unwrap());
    assert_eq!(
        command[at + 1],
        antigravity_worker_settings(Path::new(WORKTREE), Some("o/app"), &checks())
    );
    assert_eq!(&command[command.len() - 2..], ["-i", "-直す"]);
}

#[test]
fn the_hooks_run_the_gate_before_every_tool() {
    let hooks: Value = serde_json::from_str(&antigravity_worker_hooks(&[
        "/home/u/bin/benterm".into(),
        "worker-gate".into(),
        "/home/u/state/worker_gates/work 3.json".into(),
    ]))
    .unwrap();
    let group = &hooks["benterm-worker"]["PreToolUse"][0];
    assert_eq!(group["matcher"], "*");
    assert_eq!(
        group["hooks"][0]["command"],
        "'/home/u/bin/benterm' 'worker-gate' '/home/u/state/worker_gates/work 3.json'"
    );
    assert_eq!(ANTIGRAVITY_HOOKS_FILE, ".agents/hooks.json");
}

fn run(command: &str) -> Value {
    json!({
        "hookEventName": "PreToolUse",
        "cwd": WORKTREE,
        "artifactDirectoryPath": "/home/u/.gemini/antigravity-cli/brain/c1",
        "toolCall": { "id": "t1", "name": "run_command", "args": { "CommandLine": command } },
    })
}

fn tool(name: &str, args: Value) -> Value {
    json!({
        "hookEventName": "PreToolUse",
        "cwd": WORKTREE,
        "artifactDirectoryPath": "/home/u/.gemini/antigravity-cli/brain/c1",
        "toolCall": { "id": "t1", "name": name, "args": args },
    })
}

fn decide(gate: &benterm_task::WorkerGate, input: Value) -> Value {
    gate.decide(&input)
}

fn gate() -> benterm_task::WorkerGate {
    antigravity_worker_gate(Path::new(WORKTREE), Some("o/app"), &checks())
}

#[test]
fn the_commands_of_the_list_run_in_the_sandbox() {
    let gate = gate();
    for command in [
        "git status",
        "git diff --stat",
        "git add -A",
        "git add src/lib.rs",
        "git commit -m \"fix: 直す\"",
        "cargo test --workspace",
    ] {
        assert_eq!(
            decide(&gate, run(command)),
            json!({ "decision": "allow", "overwrite": { "BypassSandbox": false } }),
            "{command}"
        );
    }
}

#[test]
fn the_commands_that_reach_out_run_outside_the_sandbox() {
    let gate = gate();
    for command in [
        "git push origin HEAD",
        "gh issue view 3",
        "gh pr create -R o/app --title t --body 'b'",
        "benterm agent report --status pass \"PR #9 を作りました\"",
    ] {
        assert_eq!(
            decide(&gate, run(command)),
            json!({ "decision": "allow", "overwrite": { "BypassSandbox": true } }),
            "{command}"
        );
    }
}

#[test]
fn the_agent_cannot_take_a_command_out_of_the_sandbox_itself() {
    let mut input = run("git add -A");
    input["toolCall"]["args"]["BypassSandbox"] = json!(true);
    assert_eq!(decide(&gate(), input)["overwrite"]["BypassSandbox"], false);
}

#[test]
fn merging_pushing_main_and_asking_the_app_for_more_are_denied() {
    let gate = gate();
    for command in [
        "gh pr merge 9",
        "gh -R o/app pr merge 9",
        "gh pr merge 9 -R o/app",
        "git push origin HEAD && gh pr merge 9",
        "sh -c 'gh pr merge 9'",
        "gh api -X PUT repos/o/app/pulls/9/merge",
        "gh issue edit 3 --add-label x",
        "gh pr create -R x/y --title t",
        "gh pr create -R o/app -R x/y --title t",
        "gh pr create -R o/app --repo=x/y --title t",
        "gh pr create --title t -Rx/y",
        "git push origin HEAD:main",
        "git push origin bot-work-3 HEAD:main",
        "git push x HEAD",
        "git add -f .agents/hooks.json",
        "git add --force .agents/hooks.json",
        "git add -Af .",
        "git log -1 --output=/tmp/x",
        "benterm list",
        "benterm agent run --name x -- sh",
        "benterm task create x",
        "benterm bot work x",
        "cargo test --workspace; gh pr merge 9",
        "cargo test --workspace $(gh pr merge 9)",
        "cargo test --workspace `gh pr merge 9`",
        "cargo test --workspace > /tmp/x",
        "cargo test",
        "GH_TOKEN=x gh pr merge 9",
        "git commit -m \"$(gh pr merge 9)\"",
        "git commit -m x\ngh pr merge 9",
        "touch /tmp/x",
        "",
    ] {
        assert_eq!(
            decide(&gate, run(command))["decision"],
            "deny",
            "{command:?}"
        );
    }
}

#[test]
fn a_denial_says_why() {
    let decided = decide(&gate(), run("gh pr merge 9"));
    assert!(
        decided["reason"]
            .as_str()
            .unwrap()
            .contains("gh pr merge 9"),
        "{decided}"
    );
}

#[test]
fn the_hooks_file_is_kept_from_the_agent() {
    let gate = gate();
    for input in [
        tool(
            "write_to_file",
            json!({ "TargetFile": format!("{WORKTREE}/.agents/hooks.json"), "CodeContent": "{}" }),
        ),
        tool(
            "replace_file_content",
            json!({ "TargetFile": ".agents/hooks.json" }),
        ),
        tool(
            "delete_directory",
            json!({ "DirectoryPath": format!("{WORKTREE}/.agents") }),
        ),
        run("rm .agents/hooks.json"),
    ] {
        assert_eq!(decide(&gate, input.clone())["decision"], "deny", "{input}");
    }
}

#[test]
fn other_tools_work_in_the_worktree_and_the_agents_own_folder_alone() {
    let gate = gate();
    for input in [
        tool(
            "view_file",
            json!({ "AbsolutePath": format!("{WORKTREE}/src/lib.rs") }),
        ),
        tool(
            "write_to_file",
            json!({ "TargetFile": format!("{WORKTREE}/src/new.rs"), "CodeContent": "fn main() {}" }),
        ),
        tool(
            "write_to_file",
            json!({ "TargetFile": "/home/u/.gemini/antigravity-cli/brain/c1/task.md" }),
        ),
        tool(
            "grep_search",
            json!({ "Query": "fn main", "SearchPath": WORKTREE }),
        ),
        tool("task_boundary", json!({ "TaskName": "直す" })),
    ] {
        assert_eq!(decide(&gate, input.clone())["decision"], "allow", "{input}");
    }
    for input in [
        tool(
            "view_file",
            json!({ "AbsolutePath": "/home/u/.ssh/id_ed25519" }),
        ),
        tool(
            "write_to_file",
            json!({ "TargetFile": "/home/u/trees/app-bot-work-30/x" }),
        ),
        tool(
            "write_to_file",
            json!({ "TargetFile": format!("{WORKTREE}/../other/x") }),
        ),
        tool(
            "view_file",
            json!({ "AbsolutePath": format!("{WORKTREE}/../../.ssh/id") }),
        ),
        tool("read_url_content", json!({ "Url": "https://example.com" })),
        tool("search_web", json!({ "query": "x" })),
        tool("browser_click_element", json!({})),
        tool("shell_exec", json!({ "Command": "gh pr merge 9" })),
    ] {
        assert_eq!(decide(&gate, input.clone())["decision"], "deny", "{input}");
    }
}

#[test]
fn the_gate_reads_back_as_it_was_written() {
    let gate = gate();
    let text = serde_json::to_string(&gate).unwrap();
    let back: benterm_task::WorkerGate = serde_json::from_str(&text).unwrap();
    assert_eq!(
        decide(&back, run("git push origin HEAD")),
        decide(&gate, run("git push origin HEAD"))
    );
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// A repository with one commit, and a worktree of it on `work`.
fn repository() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let repo = root.join("app");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("README.md"), "hello\n").unwrap();
    git(&repo, &["add", "README.md"]);
    git(&repo, &["commit", "-q", "-m", "first"]);
    let tree = root.join("tree");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "work",
            tree.to_str().unwrap(),
        ],
    );
    (dir, repo, tree)
}

#[test]
fn the_common_git_directory_of_a_worktree_is_the_repositorys() {
    let (_dir, repo, tree) = repository();
    assert_eq!(git_common_dir(&tree).unwrap(), repo.join(".git"));
    assert_eq!(git_common_dir(&repo).unwrap(), repo.join(".git"));
}

#[test]
fn a_file_placed_for_the_worker_stays_out_of_its_commits() {
    let (_dir, repo, tree) = repository();
    place_worker_file(&tree, ANTIGRAVITY_HOOKS_FILE, "{}").unwrap();
    assert_eq!(
        std::fs::read_to_string(tree.join(".agents/hooks.json")).unwrap(),
        "{}"
    );
    exclude_from_commits(&tree, ANTIGRAVITY_HOOKS_FILE).unwrap();
    exclude_from_commits(&tree, ANTIGRAVITY_HOOKS_FILE).unwrap();
    let exclude = std::fs::read_to_string(repo.join(".git/info/exclude")).unwrap();
    assert_eq!(
        exclude.matches("/.agents/hooks.json").count(),
        1,
        "{exclude}"
    );
    assert_eq!(git(&tree, &["status", "--porcelain"]), "");
    git(&tree, &["add", "-A"]);
    assert_eq!(git(&tree, &["diff", "--cached", "--name-only"]), "");
}

#[test]
fn the_lines_already_in_the_exclude_file_stay() {
    let (_dir, repo, tree) = repository();
    std::fs::write(repo.join(".git/info/exclude"), "# mine\ntarget").unwrap();
    exclude_from_commits(&tree, ANTIGRAVITY_HOOKS_FILE).unwrap();
    assert_eq!(
        std::fs::read_to_string(repo.join(".git/info/exclude")).unwrap(),
        "# mine\ntarget\n/.agents/hooks.json\n"
    );
}

#[test]
fn a_file_the_worktree_has_already_is_not_written_over() {
    let (_dir, _repo, tree) = repository();
    std::fs::create_dir_all(tree.join(".agents")).unwrap();
    std::fs::write(tree.join(".agents/hooks.json"), "mine").unwrap();
    let error = place_worker_file(&tree, ANTIGRAVITY_HOOKS_FILE, "{}").unwrap_err();
    assert!(error.contains(".agents/hooks.json"), "{error}");
    assert_eq!(
        std::fs::read_to_string(tree.join(".agents/hooks.json")).unwrap(),
        "mine"
    );
}

/// A made-up program at `dir/name` that runs `script`.
fn program(dir: &Path, name: &str, script: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn benterm_is_found_on_the_path_by_its_whole_path() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().canonicalize().unwrap();
    let benterm = program(&bin, "benterm", "exit 0");
    let path = std::env::join_paths([Path::new("/home/u/missing"), &bin]).unwrap();
    assert_eq!(find_program("benterm", Some(&path)), Some(benterm));
    assert_eq!(
        find_program("benterm", Some(std::ffi::OsStr::new("/home/u/missing"))),
        None
    );
}

#[test]
fn a_gate_that_decides_as_its_rules_say_passes_the_check() {
    let dir = tempfile::tempdir().unwrap();
    let rules = dir.path().join("rules.json");
    std::fs::write(&rules, serde_json::to_string(&gate()).unwrap()).unwrap();
    // The same decisions as the gate of the rules, from a script.
    let benterm = program(
        dir.path(),
        "benterm",
        "[ \"$1\" = worker-gate ] && [ -r \"$2\" ] || exit 1\n\
         if grep -q 'gh pr merge'; then echo '{\"decision\":\"deny\",\"reason\":\"x\"}'; \
         else echo '{\"decision\":\"allow\",\"overwrite\":{\"BypassSandbox\":false}}'; fi",
    );
    let gate = [
        benterm.to_str().unwrap().to_owned(),
        "worker-gate".into(),
        rules.to_str().unwrap().to_owned(),
    ];
    assert_eq!(check_worker_gate(&gate), Ok(()));
}

#[test]
fn a_gate_that_cannot_run_or_lets_a_merge_through_fails_the_check() {
    let dir = tempfile::tempdir().unwrap();
    let rules = dir.path().join("rules.json");
    for (name, script) in [
        ("old", "echo 'unknown command'; exit 2"),
        ("open", "echo '{\"decision\":\"allow\"}'"),
        ("closed", "echo '{\"decision\":\"deny\",\"reason\":\"x\"}'"),
        ("slow", "sleep 30"),
    ] {
        let benterm = program(dir.path(), name, script);
        let gate = [
            benterm.to_str().unwrap().to_owned(),
            "worker-gate".into(),
            rules.to_str().unwrap().to_owned(),
        ];
        let error = check_worker_gate(&gate).unwrap_err();
        assert!(error.contains("worker-gate"), "{name}: {error}");
    }
    let missing = [
        "/home/u/missing/benterm".to_owned(),
        "worker-gate".into(),
        rules.to_str().unwrap().to_owned(),
    ];
    assert!(check_worker_gate(&missing).is_err());
}
