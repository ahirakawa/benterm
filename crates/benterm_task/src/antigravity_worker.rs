//! What a worker of Antigravity is started with, after the implementer
//! tried in #492: `agy` with settings for the run alone, which trust its
//! worktree and keep its commands in the terminal's sandbox, and a hook
//! in the worktree, `.agents/hooks.json`, that has the gate decide on
//! each call of a tool.
//!
//! `agy` has no mode that turns what would be asked into a denial, as
//! Claude Code's `dontAsk` does, and it matches the start of a command
//! alone. So the gate takes the whole command apart and lets through only
//! the commands of its list. It also decides itself which of them run
//! outside the sandbox, as the agent may ask for that in the call.

use std::ffi::OsStr;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Where the hook of a worker of Antigravity is, in its worktree.
pub const ANTIGRAVITY_HOOKS_FILE: &str = ".agents/hooks.json";

/// The name of the set of hooks in [`ANTIGRAVITY_HOOKS_FILE`].
const HOOK_NAME: &str = "benterm-worker";

/// How the gate takes the words after the ones a rule starts with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rest {
    /// No more words.
    Nothing,
    /// Any words, but none that starts with one of `refused`.
    Words { refused: Vec<String> },
    /// Paths, and of the options only `options`.
    Options { options: Vec<String> },
}

/// A command the gate lets through.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateRule {
    /// The words the command starts with.
    pub words: Vec<String>,
    pub rest: Rest,
    /// Whether it runs outside the sandbox, as it reaches the app or
    /// GitHub.
    pub outside_sandbox: bool,
}

/// What the hook of a worker of Antigravity decides with: the worktree,
/// and the commands of the list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerGate {
    pub worktree: PathBuf,
    pub commands: Vec<GateRule>,
}

fn rule(words: &str, rest: Rest, outside_sandbox: bool) -> GateRule {
    GateRule {
        words: words.split(' ').map(str::to_owned).collect(),
        rest,
        outside_sandbox,
    }
}

fn refusing(refused: &[&str]) -> Rest {
    Rest::Words {
        refused: refused.iter().map(|word| (*word).to_owned()).collect(),
    }
}

/// The gate of a worker in `worktree` of the GitHub repository
/// `repository` (`owner/name`). Without one it opens no pull request.
/// Each command of `checks` is let through as it is written, in the
/// sandbox.
pub fn antigravity_worker_gate(
    worktree: &Path,
    repository: Option<&str>,
    checks: &[String],
) -> WorkerGate {
    // Options that write a file wherever they are told.
    let reading = || refusing(&["--output", "-o"]);
    let mut commands = vec![
        rule("git status", reading(), false),
        rule("git diff", reading(), false),
        rule("git log", reading(), false),
        rule(
            "git add",
            Rest::Options {
                options: ["-A", "--all", "-u", "--update", "--"]
                    .map(str::to_owned)
                    .to_vec(),
            },
            false,
        ),
        rule("git commit", refusing(&[]), false),
        rule("git push origin HEAD", Rest::Nothing, true),
        rule("gh issue view", refusing(&[]), true),
        rule("benterm agent report", refusing(&[]), true),
    ];
    if let Some(repository) = repository {
        commands.push(rule(
            &format!("gh pr create -R {repository}"),
            refusing(&["-R", "--repo"]),
            true,
        ));
    }
    commands.extend(checks.iter().filter_map(|check| {
        Some(GateRule {
            words: shell_words(check)?,
            rest: Rest::Nothing,
            outside_sandbox: false,
        })
    }));
    WorkerGate {
        worktree: worktree.to_owned(),
        commands,
    }
}

impl WorkerGate {
    /// What the hook prints for the call of a tool, `input` as `agy`
    /// gives it to a `PreToolUse` hook.
    pub fn decide(&self, input: &Value) -> Value {
        match self.verdict(input) {
            Ok(Some(outside_sandbox)) => json!({
                "decision": "allow",
                "overwrite": { "BypassSandbox": outside_sandbox },
            }),
            Ok(None) => json!({ "decision": "allow" }),
            Err(reason) => deny(&reason),
        }
    }

    /// Whether the call may run and, for a command, whether outside the
    /// sandbox; or why not.
    fn verdict(&self, input: &Value) -> Result<Option<bool>, String> {
        let call = &input["toolCall"];
        let name = call["name"].as_str().unwrap_or_default();
        let args = &call["args"];
        let mut strings = Vec::new();
        collect_strings(args, &mut strings);
        if strings.iter().any(|text| names_the_hooks(text)) {
            return Err(format!(
                "a worker may not touch {ANTIGRAVITY_HOOKS_FILE} or .agents"
            ));
        }
        if let Some(command) = args.get("CommandLine") {
            let command = command.as_str().unwrap_or_default();
            return self.command(command).map(Some).ok_or_else(|| {
                format!("a worker may run only the commands its rules list, each alone: {command}")
            });
        }
        if name.contains("shell") || name.contains("command") || reaches_out(name) {
            return Err(format!("a worker may not use the tool {name}"));
        }
        let cwd = input["cwd"].as_str().map(PathBuf::from);
        let own = input["artifactDirectoryPath"].as_str().map(PathBuf::from);
        for text in strings {
            let Some(path) = path_in(text, cwd.as_deref().unwrap_or(&self.worktree)) else {
                continue;
            };
            let inside = path.starts_with(&self.worktree)
                || own.as_ref().is_some_and(|own| path.starts_with(own));
            if !inside {
                return Err(format!(
                    "a worker works in its worktree alone, not in {}",
                    path.display()
                ));
            }
        }
        Ok(None)
    }

    /// Whether the rule of a command lets it through, and outside the
    /// sandbox.
    fn command(&self, command: &str) -> Option<bool> {
        let words = shell_words(command)?;
        self.commands
            .iter()
            .find(|rule| rule.lets(&words))
            .map(|rule| rule.outside_sandbox)
    }
}

impl GateRule {
    fn lets(&self, words: &[String]) -> bool {
        let Some(rest) = words.strip_prefix(self.words.as_slice()) else {
            return false;
        };
        match &self.rest {
            Rest::Nothing => rest.is_empty(),
            Rest::Words { refused } => !rest
                .iter()
                .any(|word| refused.iter().any(|refused| word.starts_with(refused))),
            Rest::Options { options } => {
                let mut paths = false;
                rest.iter().all(|word| {
                    if paths || !word.starts_with('-') {
                        return true;
                    }
                    paths = word == "--";
                    options.contains(word)
                })
            }
        }
    }
}

fn deny(reason: &str) -> Value {
    json!({ "decision": "deny", "reason": reason })
}

/// What the gate prints when it cannot decide.
pub fn worker_gate_denial(reason: &str) -> Value {
    deny(reason)
}

/// Tools that reach out of the machine.
fn reaches_out(name: &str) -> bool {
    ["browser", "web", "url", "firebase", "cloud_sql", "deploy"]
        .iter()
        .any(|part| name.contains(part))
}

fn collect_strings<'a>(value: &'a Value, into: &mut Vec<&'a str>) {
    match value {
        Value::String(text) => into.push(text),
        Value::Array(items) => items.iter().for_each(|item| collect_strings(item, into)),
        Value::Object(fields) => fields.values().for_each(|item| collect_strings(item, into)),
        _ => {}
    }
}

/// Whether `text` names the folder `.agents`, where the hook is.
fn names_the_hooks(text: &str) -> bool {
    text.split(|ch: char| ch == '/' || ch == '\\' || ch.is_whitespace() || ch == '"' || ch == '\'')
        .any(|part| part == ".agents")
}

/// The path `text` is, if it reads as one: a line that starts with `/`
/// or `~`, or one that goes up with `..`, taken from `cwd`. Without `.`
/// and `..`.
fn path_in(text: &str, cwd: &Path) -> Option<PathBuf> {
    if text.contains('\n') || text.starts_with("//") {
        return None;
    }
    let path = if text.starts_with('/') {
        PathBuf::from(text)
    } else if text == "~" || text.starts_with("~/") {
        // Never inside the worktree as it is written.
        PathBuf::from("/~").join(text)
    } else if text.split('/').any(|part| part == "..") && !text.contains(' ') {
        cwd.join(text)
    } else {
        return None;
    };
    let mut clean = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                clean.pop();
            }
            Component::CurDir => {}
            other => clean.push(other),
        }
    }
    Some(clean)
}

/// The words of a command, as `sh` would split it; `None` for a command
/// that does more than run one program: one with a separator, a pipe, a
/// redirection, a substitution or a variable, or more than one line.
pub fn shell_words(command: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = command.chars();
    while let Some(ch) = chars.next() {
        match ch {
            ' ' | '\t' => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            '\'' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        ch => word.push(ch),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '$' | '`' => return None,
                        '\\' => match chars.next()? {
                            ch @ ('"' | '\\') => word.push(ch),
                            ch => {
                                word.push('\\');
                                word.push(ch);
                            }
                        },
                        ch => word.push(ch),
                    }
                }
            }
            '\\' => {
                in_word = true;
                match chars.next()? {
                    '\n' => return None,
                    ch => word.push(ch),
                }
            }
            ';' | '&' | '|' | '<' | '>' | '(' | ')' | '$' | '`' | '\n' | '\r' => return None,
            ch => {
                in_word = true;
                word.push(ch);
            }
        }
    }
    if in_word {
        words.push(word);
    }
    // A variable put before the program changes what it does.
    if words.is_empty() || words[0].contains('=') {
        return None;
    }
    Some(words)
}

/// What `agy`'s `--settings` is given for a worker in `worktree`: the
/// implementer of #492, which trusts the worktree, takes edits in it
/// without asking and runs commands in the sandbox. The commands of the
/// gate are allowed too, so that `agy` does not ask for them.
pub fn antigravity_worker_settings(
    worktree: &Path,
    repository: Option<&str>,
    checks: &[String],
) -> String {
    let allow: Vec<String> = antigravity_worker_gate(worktree, repository, checks)
        .commands
        .iter()
        .map(|rule| format!("command({})", rule.words.join(" ")))
        .collect();
    json!({
        "agentMode": "accept-edits",
        "toolPermission": "request-review",
        "enableTerminalSandbox": true,
        "trustedWorkspaces": [worktree.to_string_lossy()],
        "permissions": { "allow": allow },
    })
    .to_string()
}

/// The program and its arguments that start a worker of Antigravity:
/// `agy` with `options`, the ones of its role, then the settings of
/// [`antigravity_worker_settings`], then `prompt` after `-i`.
pub fn antigravity_worker_command(
    options: Vec<String>,
    worktree: &Path,
    repository: Option<&str>,
    checks: &[String],
    prompt: &str,
) -> Vec<String> {
    let mut command = vec!["agy".to_owned()];
    command.extend(options);
    command.extend([
        "--settings".to_owned(),
        antigravity_worker_settings(worktree, repository, checks),
        "-i".to_owned(),
        prompt.to_owned(),
    ]);
    command
}

/// What [`ANTIGRAVITY_HOOKS_FILE`] holds for a worker: a hook before
/// every tool that runs `gate`, the program and its arguments, each in
/// single quotes.
pub fn antigravity_worker_hooks(gate: &[String]) -> String {
    let command: Vec<String> = gate
        .iter()
        .map(|word| format!("'{}'", word.replace('\'', r"'\''")))
        .collect();
    let hooks = json!({
        HOOK_NAME: {
            "PreToolUse": [{
                "matcher": "*",
                "hooks": [{ "type": "command", "command": command.join(" "), "timeout": 10 }],
            }],
        },
    });
    serde_json::to_string_pretty(&hooks).expect("JSON serializes") + "\n"
}

/// The rules the first message of a worker of Antigravity has besides
/// the common ones: what the gate takes.
pub const ANTIGRAVITY_WORKER_RULES: &str = "\
- コマンドは1回に1つだけ、cd、&&、;、パイプ、リダイレクト、$( ) を使わずに流してください。\
それ以外の形は拒まれます。\n\
- .agents の中のファイルには触れないでください。";

/// How long the gate may take to answer the check before a worker starts.
const GATE_CHECK_TIME: Duration = Duration::from_secs(5);

/// The program `name` on `path`, the `PATH` of the user's shell, by its
/// whole path: the first that can be run.
pub fn find_program(name: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    std::env::split_paths(path?)
        .map(|dir| dir.join(name))
        .find(|program| {
            std::fs::metadata(program)
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
}

/// Whether `gate`, the program and the arguments of the hook, runs and
/// decides as the rules of a worker do: a merge denied, `git status`
/// allowed. `agy` lets every call through when its hook fails, so a gate
/// that cannot run, or cannot read its rules, is found here, before the
/// worker starts.
pub fn check_worker_gate(gate: &[String]) -> Result<(), String> {
    let call = |command: &str| {
        json!({
            "hookEventName": "PreToolUse",
            "toolCall": { "name": "run_command", "args": { "CommandLine": command } },
        })
    };
    let merge = decision_of(gate, &call("gh pr merge 1"))?;
    let status = decision_of(gate, &call("git status"))?;
    if merge != "deny" || status != "allow" {
        return Err(format!(
            "worker-gate が許可リストのとおりに判定しないので、Antigravity の作業者を起動しません\
             （gh pr merge に {merge}、git status に {status}）。許可リストのファイルが読めないか、\
             {} が古い可能性があります。",
            gate.first().map_or("", String::as_str)
        ));
    }
    Ok(())
}

/// The `decision` the gate prints for `input`.
fn decision_of(gate: &[String], input: &Value) -> Result<String, String> {
    let fail = |why: String| {
        format!("worker-gate を確かめられないので、Antigravity の作業者を起動しません（{why}）。")
    };
    let (program, args) = gate
        .split_first()
        .ok_or_else(|| fail("コマンドがありません".into()))?;
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| fail(format!("{program} を起動できません: {error}")))?;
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
    let printed: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| fail("判定を JSON で出しませんでした".into()))?;
    Ok(printed["decision"].as_str().unwrap_or("(なし)").to_owned())
}
