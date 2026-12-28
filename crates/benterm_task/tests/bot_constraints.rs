//! The constraints of a bot the user lifts one by one in its form: kept
//! in its record, read as none lifted from an older record, and turned
//! into what the bot is started with. Whatever is lifted, the bot may
//! not merge, call the API of GitHub, push, nor run the commands of
//! benterm it is not given, even where the user's own settings allow it.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use benterm_task::{
    BotConstraint, BotLaunch, BotStore, BotValues, bot_command, bot_first_prompt, bot_settings,
    bots_path_beside,
};
use serde_json::Value;

const REPOSITORY: &str = "/home/u/src/app";

fn launch(lifted: &[BotConstraint]) -> BotLaunch {
    BotLaunch {
        lifted: lifted.to_vec(),
        repositories: vec![PathBuf::from(REPOSITORY)],
        github: vec!["o/app".to_owned()],
        ..BotLaunch::default()
    }
}

fn settings(launch: &BotLaunch) -> Value {
    serde_json::from_str(&bot_settings(launch)).unwrap()
}

fn rules(settings: &Value, list: &str) -> Vec<String> {
    settings["permissions"][list]
        .as_array()
        .unwrap_or_else(|| panic!("{list} in {settings}"))
        .iter()
        .map(|rule| rule.as_str().unwrap().to_owned())
        .collect()
}

fn mode(launch: &BotLaunch) -> String {
    let command = bot_command(Vec::new(), launch, "依頼");
    let at = command
        .iter()
        .rposition(|arg| arg == "--permission-mode")
        .unwrap();
    command[at + 1].clone()
}

/// The commands the deny list must refuse, whatever is lifted.
const REFUSED: [&str; 13] = [
    "Bash(gh pr merge *)",
    "Bash(gh api *)",
    "Bash(git push *)",
    "Bash(benterm list *)",
    "Bash(benterm send *)",
    "Bash(benterm agent *)",
    "Bash(benterm task *)",
    "Bash(benterm role *)",
    "Bash(benterm issue add *)",
    "Bash(benterm setup *)",
    "Bash(benterm bot consult *)",
    "Bash(gh issue comment * -R *)",
    "Bash(gh pr comment * --repo *)",
];

#[test]
fn a_bot_with_nothing_lifted_is_started_as_before() {
    let settings = settings(&BotLaunch::default());
    assert_eq!(
        rules(&settings, "allow"),
        [
            "Read",
            "Grep",
            "Glob",
            "Edit(./MEMORY.md)",
            "Write(./MEMORY.md)",
            "Bash(git log *)",
            "Bash(git status *)",
            "Bash(gh issue view *)",
            "Bash(benterm bot ask *)",
            "Bash(benterm bot work *)",
            "Bash(benterm bot answer *)",
        ]
    );
    assert_eq!(settings["autoMemoryEnabled"], false);
    assert_eq!(mode(&BotLaunch::default()), "dontAsk");
    // The repositories it looks after give it nothing until it is lifted.
    assert_eq!(
        rules(&self::settings(&launch(&[])), "allow"),
        rules(&settings, "allow")
    );
}

#[test]
fn each_constraint_lifted_adds_its_own_rules_and_no_other() {
    let before: BTreeSet<String> = rules(&settings(&launch(&[])), "allow")
        .into_iter()
        .collect();
    let added = |constraint: BotConstraint| -> BTreeSet<String> {
        rules(&settings(&launch(&[constraint])), "allow")
            .into_iter()
            .filter(|rule| !before.contains(rule))
            .collect()
    };
    let set = |rules: &[&str]| -> BTreeSet<String> {
        rules.iter().map(|rule| (*rule).to_owned()).collect()
    };
    assert_eq!(
        added(BotConstraint::IssueList),
        set(&["Bash(benterm issue list --repository /home/u/src/app *)"])
    );
    assert_eq!(
        added(BotConstraint::GhRead),
        set(&[
            "Bash(gh pr view *)",
            "Bash(gh pr list *)",
            "Bash(gh pr checks *)",
            "Bash(gh pr diff *)",
            "Bash(gh run view *)",
            "Bash(gh run list *)",
            "Bash(gh issue list *)",
        ])
    );
    assert_eq!(
        added(BotConstraint::GitRead),
        set(&[
            "Bash(git show *)",
            "Bash(git diff *)",
            "Bash(git blame *)",
            "Bash(git ls-files *)",
            "Bash(git rev-parse *)",
            "Bash(git -C /home/u/src/app log *)",
            "Bash(git -C /home/u/src/app status *)",
            "Bash(git -C /home/u/src/app show *)",
            "Bash(git -C /home/u/src/app diff *)",
            "Bash(git -C /home/u/src/app blame *)",
            "Bash(git -C /home/u/src/app ls-files *)",
            "Bash(git -C /home/u/src/app rev-parse *)",
        ])
    );
    assert_eq!(added(BotConstraint::HomeWrite), set(&["Edit(./**)"]));
    assert_eq!(added(BotConstraint::Ask), set(&[]));
    assert_eq!(
        added(BotConstraint::IssueAdd),
        set(&["Bash(benterm issue add --repository /home/u/src/app *)"])
    );
    assert_eq!(added(BotConstraint::Web), set(&["WebFetch", "WebSearch"]));
    assert_eq!(
        added(BotConstraint::AskBots),
        set(&["Bash(benterm bot consult *)"])
    );
    assert_eq!(
        added(BotConstraint::GithubWrite),
        set(&[
            "Bash(gh issue comment -R o/app *)",
            "Bash(gh issue create -R o/app *)",
            "Bash(gh issue close -R o/app *)",
            "Bash(gh pr comment -R o/app *)",
        ])
    );
    // The app decides on the approval, and no rule of Claude Code does.
    assert_eq!(added(BotConstraint::WorkerApproval), set(&[]));
    // Only lifting the asking changes the mode.
    for constraint in BotConstraint::ALL {
        let expected = if constraint == BotConstraint::Ask {
            "default"
        } else {
            "dontAsk"
        };
        assert_eq!(mode(&launch(&[constraint])), expected, "{constraint:?}");
    }
}

#[test]
fn whatever_is_lifted_the_deny_list_refuses_the_same() {
    let none = rules(&settings(&BotLaunch::default()), "deny");
    for rule in REFUSED {
        assert!(none.iter().any(|r| r == rule), "{rule} in {none:?}");
    }
    let mut cases: Vec<Vec<BotConstraint>> =
        BotConstraint::ALL.iter().map(|one| vec![*one]).collect();
    cases.push(BotConstraint::ALL.to_vec());
    for lifted in cases {
        let settings = settings(&launch(&lifted));
        // Lifting the writing of issues takes `issue add` alone off the
        // list, which the app keeps to the repositories of the bot, and
        // lifting the asking of bots takes `bot consult` alone off it.
        let expected: Vec<String> = none
            .iter()
            .filter(|rule| {
                !(lifted.contains(&BotConstraint::IssueAdd) && *rule == "Bash(benterm issue add *)")
                    && !(lifted.contains(&BotConstraint::AskBots)
                        && *rule == "Bash(benterm bot consult *)")
            })
            .cloned()
            .collect();
        assert_eq!(rules(&settings, "deny"), expected, "{lifted:?}");
        // Nothing allowed is what the deny list refuses.
        for rule in rules(&settings, "allow") {
            for word in [
                "merge",
                "gh api",
                "git push",
                "benterm agent",
                "benterm list",
                "benterm task",
                "--repo ",
                "--repo=",
            ] {
                assert!(!rule.contains(word), "{rule} with {lifted:?}");
            }
        }
    }
}

#[test]
fn github_is_written_only_with_the_repository_named_once() {
    let settings = settings(&launch(&[BotConstraint::GithubWrite]));
    let deny = rules(&settings, "deny");
    for command in [
        "gh issue comment",
        "gh issue create",
        "gh issue close",
        "gh pr comment",
    ] {
        for rest in ["* -R *", "* -R*", "* --repo *", "* --repo=*"] {
            let rule = format!("Bash({command} {rest})");
            assert!(deny.contains(&rule), "{rule} in {deny:?}");
        }
    }
    // Without a repository of GitHub there is nothing to write to.
    let nowhere = BotLaunch {
        github: Vec::new(),
        ..launch(&[BotConstraint::GithubWrite])
    };
    let allow = rules(&self::settings(&nowhere), "allow");
    assert!(!allow.iter().any(|rule| rule.contains("gh issue comment")));
}

#[test]
fn the_rules_of_the_first_message_follow_what_is_lifted() {
    let prompt = |lifted: &[BotConstraint]| bot_first_prompt("keeper", "", "", "", &launch(lifted));
    let none = prompt(&[]);
    assert!(none.contains("書き換えてよいのは、このフォルダーの MEMORY.md だけです"));
    assert!(!none.contains("benterm issue list"));
    assert!(!none.contains("WebFetch"));
    assert!(!none.contains("benterm issue add"));
    assert!(!none.contains("承認を待たずに"));

    let all = prompt(&BotConstraint::ALL);
    assert!(!all.contains("MEMORY.md だけです"), "{all}");
    assert!(all.contains("このフォルダーの中のファイル"), "{all}");
    assert!(
        all.contains("benterm issue list --repository /home/u/src/app"),
        "{all}"
    );
    assert!(all.contains("gh pr view"), "{all}");
    assert!(all.contains("git diff"), "{all}");
    assert!(all.contains("確認"), "{all}");
    assert!(all.contains("WebFetch"), "{all}");
    assert!(all.contains("gh issue comment -R o/app"), "{all}");
    assert!(all.contains("取り消せません"), "{all}");
    assert!(all.contains("マージ"), "{all}");
    assert!(
        all.contains("benterm issue add --repository /home/u/src/app"),
        "{all}"
    );
    assert!(all.contains("64件"), "{all}");
    assert!(all.contains("承認を待たずに"), "{all}");
}

#[test]
fn the_two_new_constraints_are_kept_by_their_names_in_the_order_of_the_form() {
    assert_eq!(BotConstraint::IssueAdd.key(), "issue_add");
    assert_eq!(BotConstraint::WorkerApproval.key(), "worker_approval");
    let at = |constraint| {
        BotConstraint::ALL
            .iter()
            .position(|one| *one == constraint)
            .unwrap()
    };
    assert_eq!(at(BotConstraint::IssueAdd), at(BotConstraint::Ask) + 1);
    assert_eq!(
        at(BotConstraint::WorkerApproval),
        BotConstraint::ALL.len() - 1
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bots.json");
    fs::write(
        &path,
        r#"{"version":1,"bots":[
            {"name":"b","home":"/home/u/bots/b","lifted":["worker_approval","issue_add"]}
        ]}"#,
    )
    .unwrap();
    let bots = BotStore::open(Some(&path)).bots().unwrap();
    assert_eq!(
        bots[0].lifted,
        [BotConstraint::IssueAdd, BotConstraint::WorkerApproval]
    );
}

#[test]
fn the_lifted_constraints_are_kept_in_the_record_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = bots_path_beside(&dir.path().join("session.json"));
    let store = BotStore::open(Some(&path));
    store
        .create(BotValues {
            name: "keeper".to_owned(),
            lifted: vec![BotConstraint::Web, BotConstraint::GitRead],
            ..BotValues::default()
        })
        .unwrap();
    drop(store);
    let bots = BotStore::open(Some(&path)).bots().unwrap();
    // Kept in the order of the form.
    assert_eq!(bots[0].lifted, [BotConstraint::GitRead, BotConstraint::Web]);
    let json: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        json["bots"][0]["lifted"],
        serde_json::json!(["git_read", "web"])
    );

    let store = BotStore::open(Some(&path));
    store
        .change(
            "keeper",
            BotValues {
                name: "keeper".to_owned(),
                lifted: Vec::new(),
                ..BotValues::default()
            },
        )
        .unwrap();
    assert_eq!(store.bots().unwrap()[0].lifted, []);
    let json: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert!(json["bots"][0].get("lifted").is_none(), "{json}");
}

#[test]
fn an_older_record_has_nothing_lifted_and_an_unknown_constraint_is_not_lifted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bots.json");
    fs::write(
        &path,
        r#"{"version":1,"bots":[
            {"name":"old","purpose":"見回る","home":"/home/u/bots/old"},
            {"name":"newer","home":"/home/u/bots/newer","lifted":["web","fly"]}
        ]}"#,
    )
    .unwrap();
    let bots = BotStore::open(Some(&path)).bots().unwrap();
    assert_eq!(bots[0].name, "old");
    assert_eq!(bots[0].purpose, "見回る");
    assert_eq!(bots[0].lifted, []);
    assert_eq!(bots[1].lifted, [BotConstraint::Web]);
}

#[test]
fn only_a_bot_that_lifted_it_is_told_how_to_ask_another_bot() {
    let lifted = bot_first_prompt("keeper", "", "", "", &launch(&[BotConstraint::AskBots]));
    assert!(lifted.contains("benterm bot consult --to"), "{lifted}");
    let kept = bot_first_prompt("keeper", "", "", "", &launch(&[]));
    assert!(!kept.contains("benterm bot consult"), "{kept}");
}

#[test]
fn the_asking_of_bots_is_kept_in_the_record() {
    let dir = tempfile::tempdir().unwrap();
    let store = BotStore::open(Some(&bots_path_beside(&dir.path().join("session.json"))));
    store
        .create(BotValues {
            name: "keeper".into(),
            lifted: vec![BotConstraint::AskBots],
            ..BotValues::default()
        })
        .unwrap();
    let text = fs::read_to_string(bots_path_beside(&dir.path().join("session.json"))).unwrap();
    assert!(text.contains("\"ask_bots\""), "{text}");
    assert_eq!(store.bots().unwrap()[0].lifted, [BotConstraint::AskBots]);
}

/// A new bot starts with seven constraints lifted: what it reads, the
/// files of its home, its local issues, the web and the asking of other
/// bots. Writing to GitHub, workers without the user's approval and
/// asking the user stay for the user to lift.
#[test]
fn a_new_bot_starts_with_seven_lifted_and_three_kept() {
    assert_eq!(
        BotConstraint::FOR_A_NEW_BOT,
        [
            BotConstraint::IssueList,
            BotConstraint::GhRead,
            BotConstraint::GitRead,
            BotConstraint::HomeWrite,
            BotConstraint::IssueAdd,
            BotConstraint::Web,
            BotConstraint::AskBots,
        ]
    );
    for kept in [
        BotConstraint::GithubWrite,
        BotConstraint::WorkerApproval,
        BotConstraint::Ask,
    ] {
        assert!(!BotConstraint::FOR_A_NEW_BOT.contains(&kept), "{kept:?}");
    }
    let launch = launch(&BotConstraint::FOR_A_NEW_BOT);
    assert_eq!(mode(&launch), "dontAsk");
    let settings = settings(&launch);
    let deny = rules(&settings, "deny");
    for rule in REFUSED.iter().filter(|rule| {
        // Lifted, the app keeps these two to the bot's repositories and
        // to the bots that run.
        **rule != "Bash(benterm issue add *)" && **rule != "Bash(benterm bot consult *)"
    }) {
        assert!(deny.iter().any(|r| r == rule), "{rule} in {deny:?}");
    }
    assert!(
        deny.iter().any(|r| r == "Bash(git * --output*)"),
        "{deny:?}"
    );
    let allow = rules(&settings, "allow");
    assert!(
        !allow.iter().any(|rule| rule.contains("gh issue comment")),
        "{allow:?}"
    );
}

/// Whether `command` matches the Bash rule `rule`, where `*` stands for
/// anything, as Claude Code reads its wildcards.
fn matches(rule: &str, command: &str) -> bool {
    let pattern = rule
        .strip_prefix("Bash(")
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap();
    let parts: Vec<&str> = pattern.split('*').collect();
    let mut rest = command;
    for (at, part) in parts.iter().enumerate() {
        if at == 0 {
            let Some(after) = rest.strip_prefix(part) else {
                return false;
            };
            rest = after;
        } else if at == parts.len() - 1 {
            return rest.ends_with(part);
        } else {
            let Some(found) = rest.find(part) else {
                return false;
            };
            rest = &rest[found + part.len()..];
        }
    }
    rest.is_empty()
}

/// Lifted, reading with git also reaches each repository the bot looks
/// after with `-C`, and no other folder. The first message says so, and
/// `--output` stays refused with `-C`.
#[test]
fn git_reads_each_repository_with_minus_c_and_no_other_folder() {
    let two = BotLaunch {
        repositories: vec![PathBuf::from(REPOSITORY), PathBuf::from("/home/u/src/lib")],
        ..launch(&[BotConstraint::GitRead])
    };
    let settings = settings(&two);
    let allow = rules(&settings, "allow");
    let allowed = |command: &str| {
        allow
            .iter()
            .any(|rule| rule.starts_with("Bash(") && matches(rule, command))
    };
    for command in [
        "git -C /home/u/src/app log --oneline -5",
        "git -C /home/u/src/lib status --short",
        "git -C /home/u/src/app diff HEAD~1",
    ] {
        assert!(allowed(command), "{command} in {allow:?}");
    }
    for command in [
        "git -C /home/u/src/other log --oneline",
        "git -C /home/u log",
        "git -C /home/u/src/app push origin main",
        "git -C /home/u/src/app commit -m x",
    ] {
        assert!(!allowed(command), "{command} in {allow:?}");
    }
    let deny = rules(&settings, "deny");
    for command in [
        "git -C /home/u/src/app diff --output=/home/u/x",
        "git -C /home/u/src/app log --output /home/u/x",
    ] {
        assert!(
            deny.iter()
                .any(|rule| rule.starts_with("Bash(") && matches(rule, command)),
            "{command} in {deny:?}"
        );
    }
    // Without the reading of git, `-C` is not allowed.
    let none = rules(&self::settings(&launch(&[])), "allow");
    assert!(!none.iter().any(|rule| rule.contains("git -C")), "{none:?}");

    let prompt = bot_first_prompt("keeper", "", "", "", &two);
    assert!(prompt.contains("git -C /home/u/src/app"), "{prompt}");
    assert!(prompt.contains("git -C /home/u/src/lib"), "{prompt}");
    let without = bot_first_prompt("keeper", "", "", "", &launch(&[]));
    assert!(!without.contains("git -C"), "{without}");
}
