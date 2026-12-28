//! What a worker of Codex is started with, after the implementer tried
//! in #490: `-a never -s workspace-write`, so that nothing is asked and
//! its commands run in the sandbox without network, and a rules file in
//! its worktree, `.codex/rules/`, whose commands run outside it, as they
//! reach the app or GitHub.
//!
//! Codex matches the start of a command against its rules and nothing
//! more. So a push of its branch with `HEAD:main` after it, and a
//! `gh pr create` with a second `-R`, get through: the app starts a
//! worker of Codex only where the user's settings file allows it, and
//! main is to be kept by GitHub's branch protection. The report reaches
//! the app through its rule, outside the sandbox, so the socket needs no
//! place in the arguments.

/// Where the rules of a worker of Codex are, in its worktree.
pub const CODEX_RULES_FILE: &str = ".codex/rules/benterm-worker.rules";

/// The rules the first message of a worker of Codex has besides the
/// common ones.
pub const CODEX_WORKER_RULES: &str = "\
- git add、git commit、git push origin HEAD、gh issue view、gh pr create、benterm agent report は、\
cd、&&、;、パイプでほかのコマンドとつながずに、1つずつ流してください。\
サンドボックスの外で動くのは、この形で流したときだけです。\n\
- .codex の中のファイルには触れないでください。";

/// The options of `codex` that would loosen what the worker is kept to,
/// or start it elsewhere than its worktree.
const REFUSED_OPTIONS: [&str; 13] = [
    "-s",
    "--sandbox",
    "-a",
    "--ask-for-approval",
    "--dangerously-bypass-approvals-and-sandbox",
    "--yolo",
    "--full-auto",
    "-p",
    "--profile",
    "-C",
    "--cd",
    "--add-dir",
    "--search",
];

/// The keys of the settings that `-c` may not set for a worker.
const REFUSED_KEYS: [&str; 8] = [
    "sandbox",
    "approval",
    "permissions",
    "default_permissions",
    "shell_environment_policy",
    "profile",
    "features",
    "allow_login_shell",
];

/// The first option of the role's `args` that a worker of Codex may not
/// be started with, if any.
pub fn codex_worker_refused_option(args: &[String]) -> Option<String> {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let option = arg.split('=').next().unwrap_or(arg);
        if REFUSED_OPTIONS.contains(&option) {
            return Some(arg.clone());
        }
        // A short option with its value in the same word.
        if !arg.starts_with("--")
            && arg.len() > 2
            && ["-s", "-a", "-p", "-C"]
                .iter()
                .any(|short| arg.starts_with(short))
        {
            return Some(arg.clone());
        }
        let setting = match option {
            "-c" | "--config" => match arg.split_once('=') {
                Some((_, setting)) if option == "--config" => Some(setting.to_owned()),
                _ => args.next().cloned(),
            },
            _ if arg.starts_with("-c") && !arg.starts_with("--") => Some(arg[2..].to_owned()),
            _ => None,
        };
        if let Some(setting) = setting {
            let key = setting.split('=').next().unwrap_or_default().trim();
            if REFUSED_KEYS.iter().any(|refused| key.starts_with(refused)) {
                return Some(format!("{arg} {setting}"));
            }
        }
    }
    None
}

/// The rules file of a worker of the GitHub repository `repository`
/// (`owner/name`). Without one it opens no pull request.
pub fn codex_worker_rules(repository: Option<&str>) -> String {
    let mut patterns: Vec<Vec<&str>> = vec![
        vec!["benterm", "agent", "report"],
        vec!["gh", "issue", "view"],
        vec!["git", "add"],
        vec!["git", "commit"],
        vec!["git", "push", "origin", "HEAD"],
    ];
    if let Some(repository) = repository {
        patterns.push(vec!["gh", "pr", "create", "-R", repository]);
    }
    let mut rules = String::from(
        "# Written by Benterm for the worker of this worktree. Commands that start\n\
         # with these words run outside the sandbox.\n",
    );
    for pattern in patterns {
        let words: Vec<String> = pattern
            .iter()
            .map(|word| serde_json::to_string(word).expect("a string serializes"))
            .collect();
        rules.push_str(&format!(
            "prefix_rule(pattern=[{}], decision=\"allow\")\n",
            words.join(", ")
        ));
    }
    rules
}

/// The program and its arguments that start a worker of Codex: `codex`
/// without its shared server, with `options`, the ones of its role, then
/// the ones that keep it to its worktree, then `prompt` after `--`.
pub fn codex_worker_command(options: Vec<String>, prompt: &str) -> Vec<String> {
    let mut command = vec!["codex".to_owned(), "--no-daemon".to_owned()];
    command.extend(options);
    command.extend(
        [
            "-a",
            "never",
            "-s",
            "workspace-write",
            "-c",
            "sandbox_workspace_write.exclude_slash_tmp=true",
            "-c",
            "sandbox_workspace_write.exclude_tmpdir_env_var=true",
            "--",
        ]
        .map(str::to_owned),
    );
    command.push(prompt.to_owned());
    command
}
