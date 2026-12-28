//! The `[auto_issues]` section: the repositories whose issues Benterm may
//! take up by itself.

use std::path::{Path, PathBuf};

use benterm_config::{AutoRepository, Config, parse};

/// The repositories and the warnings of a file with `items` as its list.
fn read(items: &str) -> (Vec<AutoRepository>, Vec<String>) {
    let loaded = parse(&format!("[auto_issues]\nrepositories = [{items}]\n")).unwrap();
    let warnings = loaded.warnings.iter().map(ToString::to_string).collect();
    (loaded.config.auto_issues.repositories, warnings)
}

#[test]
fn no_repository_is_listed_by_default() {
    assert_eq!(Config::default().auto_issues.repositories, []);
    assert_eq!(parse("").unwrap().config.auto_issues.repositories, []);
}

#[test]
fn each_repository_has_its_own_approval_and_roles() {
    let (repositories, warnings) = read(
        r#"{ path = "~/app", role = "worker" },
           { path = "/w/notes", role = "writer", heavy_role = "architect", without_approval = true }"#,
    );
    assert_eq!(warnings, [""; 0]);
    assert_eq!(
        repositories,
        [
            // Approval is asked for, and the usual role does the heavy
            // work too, unless the file says otherwise.
            AutoRepository {
                path: "~/app".into(),
                without_approval: false,
                role: "worker".into(),
                heavy_role: "worker".into(),
                checks: Vec::new(),
                allow_codex_worker: false,
                allow_antigravity_worker: false,
            },
            AutoRepository {
                path: "/w/notes".into(),
                without_approval: true,
                role: "writer".into(),
                heavy_role: "architect".into(),
                checks: Vec::new(),
                allow_codex_worker: false,
                allow_antigravity_worker: false,
            },
        ]
    );
    let home = Some(Path::new("/home/u"));
    assert_eq!(
        repositories[0].folder(home),
        Some(PathBuf::from("/home/u/app"))
    );
    assert_eq!(repositories[0].folder(None), None);
    assert_eq!(
        repositories[1].folder(None),
        Some(PathBuf::from("/w/notes"))
    );
}

#[test]
fn a_repository_with_a_mistake_is_left_out_alone() {
    for (item, reason) in [
        (r#"{ role = "r" }"#, "number 1 is left out: path is missing"),
        (r#"{ path = "/a" }"#, "/a is left out: role is missing"),
        (
            r#"{ path = "/a", role = " " }"#,
            "/a is left out: role is empty",
        ),
        (
            r#"{ path = "/a", role = "r", heavy_role = 1 }"#,
            "/a is left out: heavy_role must be a string",
        ),
        (
            r#"{ path = "/a", role = "r", without_approval = "true" }"#,
            "/a is left out: without_approval must be true or false",
        ),
        (
            r#"{ path = "/a", role = "r", heavy = "h" }"#,
            "/a is left out: unknown key \"heavy\"",
        ),
        (
            r#"{ path = "/a", role = "r", checks = "cargo test" }"#,
            "/a is left out: checks must be a list of commands",
        ),
        (
            r#"{ path = "/a", role = "r", checks = [" "] }"#,
            "/a is left out: a command of checks is empty",
        ),
        (
            r#""/a""#,
            "number 1 is left out: it must be a table with a path and a role",
        ),
    ] {
        let (repositories, warnings) = read(&format!(r#"{item}, {{ path = "/b", role = "r" }}"#));
        assert_eq!(warnings, [format!("auto_issues.repositories: {reason}")]);
        assert_eq!(repositories.len(), 1, "{item}");
        assert_eq!(repositories[0].path, Path::new("/b"));
    }
}

#[test]
fn a_list_of_another_type_lists_nothing() {
    let loaded = parse("[auto_issues]\nrepositories = \"~/app\"\nall = true\n").unwrap();
    assert_eq!(loaded.config.auto_issues.repositories, []);
    let mut warnings: Vec<_> = loaded.warnings.iter().map(ToString::to_string).collect();
    warnings.sort();
    assert_eq!(
        warnings,
        [
            "auto_issues.all: unknown setting",
            "auto_issues.repositories: expected a list of repositories",
        ]
    );
}

#[test]
fn each_repository_has_its_own_checks() {
    let (repositories, warnings) = read(
        r#"{ path = "/a", role = "r", checks = ["cargo test --workspace", "cargo fmt --all --check"] },
           { path = "/b", role = "r" }"#,
    );
    assert_eq!(warnings, [""; 0]);
    assert_eq!(
        repositories[0].checks,
        ["cargo test --workspace", "cargo fmt --all --check"]
    );
    assert!(repositories[1].checks.is_empty(), "none unless listed");
}

/// A command that would run another one after or beside it is refused,
/// with the reason, and its repository is left out.
#[test]
fn a_check_that_chains_commands_is_refused_with_the_reason() {
    for command in [
        "cargo test; gh pr merge 1",
        "cargo test && gh pr merge 1",
        "cargo test || true",
        "cargo test | tee log",
        "cargo test & gh pr merge 1",
        "cargo test\\ngh pr merge 1",
        "cargo test `gh pr merge 1`",
        "cargo test $(gh pr merge 1)",
    ] {
        let (repositories, warnings) = read(&format!(
            r#"{{ path = "/a", role = "r", checks = ["{command}"] }}, {{ path = "/b", role = "r" }}"#
        ));
        assert_eq!(repositories.len(), 1, "{command}");
        assert_eq!(repositories[0].path, Path::new("/b"));
        assert_eq!(warnings.len(), 1, "{command}");
        assert!(
            warnings[0].starts_with("auto_issues.repositories: /a is left out: checks:"),
            "{}",
            warnings[0]
        );
        assert!(warnings[0].contains("one command"), "{}", warnings[0]);
    }
}

#[test]
fn a_worker_of_codex_is_not_allowed_unless_the_file_says_so() {
    let (repositories, warnings) = read(
        r#"{ path = "/a", role = "r" },
           { path = "/b", role = "r", allow_codex_worker = true }"#,
    );
    assert_eq!(warnings, [""; 0]);
    assert!(!repositories[0].allow_codex_worker);
    assert!(repositories[1].allow_codex_worker);
    let (repositories, warnings) =
        read(r#"{ path = "/a", role = "r", allow_codex_worker = "yes" }"#);
    assert_eq!(repositories, []);
    assert_eq!(
        warnings,
        ["auto_issues.repositories: /a is left out: allow_codex_worker must be true or false"]
    );
}

#[test]
fn a_worker_of_antigravity_is_not_allowed_unless_the_file_says_so() {
    let (repositories, warnings) = read(
        r#"{ path = "/a", role = "r" },
           { path = "/b", role = "r", allow_antigravity_worker = true }"#,
    );
    assert_eq!(warnings, [""; 0]);
    assert!(!repositories[0].allow_antigravity_worker);
    assert!(repositories[1].allow_antigravity_worker);
    let (repositories, warnings) =
        read(r#"{ path = "/a", role = "r", allow_antigravity_worker = 1 }"#);
    assert_eq!(repositories, []);
    assert_eq!(
        warnings,
        [
            "auto_issues.repositories: /a is left out: allow_antigravity_worker must be true or false"
        ]
    );
}
