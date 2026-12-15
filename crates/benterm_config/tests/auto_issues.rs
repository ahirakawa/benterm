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
            },
            AutoRepository {
                path: "/w/notes".into(),
                without_approval: true,
                role: "writer".into(),
                heavy_role: "architect".into(),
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
