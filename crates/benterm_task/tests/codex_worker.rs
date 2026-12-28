//! What a worker of Codex is started with: the implementer tried in
//! #490, `-a never -s workspace-write`, and a rules file in its worktree
//! whose commands run outside the sandbox. The rules match the start of a
//! command alone, so what they let through is written down here too.

use benterm_task::{
    CODEX_RULES_FILE, CODEX_WORKER_RULES, codex_worker_command, codex_worker_refused_option,
    codex_worker_rules,
};

#[test]
fn the_command_asks_for_nothing_and_writes_in_the_worktree_alone() {
    let command = codex_worker_command(vec!["--model".into(), "m".into()], "-直す");
    assert_eq!(&command[..4], ["codex", "--no-daemon", "--model", "m"]);
    let tail = [
        "-a",
        "never",
        "-s",
        "workspace-write",
        "-c",
        "sandbox_workspace_write.exclude_slash_tmp=true",
        "-c",
        "sandbox_workspace_write.exclude_tmpdir_env_var=true",
        "--",
        "-直す",
    ];
    assert_eq!(&command[4..], tail);
}

#[test]
fn the_rules_let_out_of_the_sandbox_only_what_reaches_the_app_or_github() {
    let rules = codex_worker_rules(Some("o/app"));
    let lines: Vec<&str> = rules
        .lines()
        .filter(|line| line.starts_with("prefix_rule"))
        .collect();
    assert_eq!(
        lines,
        [
            r#"prefix_rule(pattern=["benterm", "agent", "report"], decision="allow")"#,
            r#"prefix_rule(pattern=["gh", "issue", "view"], decision="allow")"#,
            r#"prefix_rule(pattern=["git", "add"], decision="allow")"#,
            r#"prefix_rule(pattern=["git", "commit"], decision="allow")"#,
            r#"prefix_rule(pattern=["git", "push", "origin", "HEAD"], decision="allow")"#,
            r#"prefix_rule(pattern=["gh", "pr", "create", "-R", "o/app"], decision="allow")"#,
        ]
    );
    assert!(!rules.contains("merge"), "{rules}");
    assert_eq!(CODEX_RULES_FILE, ".codex/rules/benterm-worker.rules");
}

#[test]
fn without_a_github_repository_the_rules_open_no_pull_request() {
    assert!(!codex_worker_rules(None).contains("\"pr\""));
}

#[test]
fn a_repository_name_cannot_break_out_of_its_string() {
    let rules = codex_worker_rules(Some("o/a\"pp"));
    assert!(rules.contains(r#""o/a\"pp""#), "{rules}");
}

#[test]
fn options_of_the_role_that_would_loosen_the_sandbox_are_refused() {
    for args in [
        &["--sandbox", "danger-full-access"][..],
        &["-s", "read-only"],
        &["--sandbox=danger-full-access"],
        &["-a", "on-request"],
        &["--ask-for-approval", "never"],
        &["--dangerously-bypass-approvals-and-sandbox"],
        &["--yolo"],
        &["--full-auto"],
        &["-c", "sandbox_mode=\"danger-full-access\""],
        &["-c", "approval_policy=\"on-request\""],
        &["--config", "sandbox_workspace_write.network_access=true"],
        &["-c", "default_permissions=\"x\""],
        &["-c", "permissions.x.network.enabled=true"],
        &["-c", "shell_environment_policy.inherit=\"none\""],
        &["--profile", "loose"],
        &["-p", "loose"],
    ] {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        assert!(codex_worker_refused_option(&args).is_some(), "{args:?}");
    }
    let fine: Vec<String> = ["--model", "m", "-c", "model_reasoning_effort=\"high\""]
        .map(str::to_owned)
        .to_vec();
    assert_eq!(codex_worker_refused_option(&fine), None);
}

#[test]
fn the_first_message_says_which_commands_go_alone() {
    assert!(CODEX_WORKER_RULES.contains("git push origin HEAD"));
    assert!(CODEX_WORKER_RULES.contains("1つずつ"));
}
