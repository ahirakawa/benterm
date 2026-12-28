//! Looking around: a bot whose form turned it on is started now and then
//! by the app, in the hours its form gives, to read its repositories and
//! leave what it found in the Needs You list with `bot ask`. While it
//! looks around it only reads, whatever its form lifted, and it is never
//! given more than a bot with nothing lifted. Failing again and again,
//! it turns itself off.
//!
//! The clock is the one the tests give: nothing here waits.

use std::path::PathBuf;

use benterm_task::{
    BotAsks, BotConstraint, BotLaunch, BotQuestion, BotStore, BotValues, LOOK_AROUND_EVERY_HOURS,
    LOOK_AROUND_FAILURE_LIMIT, LOOK_AROUND_HOURS, LOOK_AROUND_MINUTES, LookAround, bot_settings,
    bots_path_beside, look_around_command, look_around_due, look_around_overdue,
    look_around_prompt, look_around_settings,
};
use serde_json::Value;

const HOUR_MS: u64 = 3_600_000;
/// 2026-12-25 00:00 UTC.
const MIDNIGHT_MS: u64 = 1_798_156_800_000;

struct Place {
    _dir: tempfile::TempDir,
    session: PathBuf,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let session = dir.path().join("state/session.json");
        Self { _dir: dir, session }
    }

    fn store(&self) -> BotStore {
        BotStore::open(Some(&bots_path_beside(&self.session)))
    }
}

fn values(name: &str, look_around: LookAround) -> BotValues {
    BotValues {
        name: name.into(),
        purpose: "見回る".into(),
        look_around,
        ..BotValues::default()
    }
}

fn on() -> LookAround {
    LookAround {
        on: true,
        ..LookAround::default()
    }
}

fn launch(lifted: &[BotConstraint]) -> BotLaunch {
    BotLaunch {
        lifted: lifted.to_vec(),
        repositories: vec![PathBuf::from("/home/u/src/app")],
        github: vec!["o/app".to_owned()],
        home: PathBuf::from("/home/u/bots/keeper"),
        benterm: PathBuf::from("/home/u/bin/benterm"),
    }
}

fn rules(settings: &str, list: &str) -> Vec<String> {
    let settings: Value = serde_json::from_str(settings).unwrap();
    settings["permissions"][list]
        .as_array()
        .unwrap()
        .iter()
        .map(|rule| rule.as_str().unwrap().to_owned())
        .collect()
}

/// Every set of constraints a form can lift.
fn every_lifting() -> Vec<Vec<BotConstraint>> {
    (0..1u32 << BotConstraint::ALL.len())
        .map(|bits| {
            BotConstraint::ALL
                .into_iter()
                .enumerate()
                .filter(|(at, _)| bits & (1 << at) != 0)
                .map(|(_, constraint)| constraint)
                .collect()
        })
        .collect()
}

#[test]
fn a_new_bot_does_not_look_around_until_its_form_turns_it_on() {
    let place = Place::new();
    let bot = place
        .store()
        .create(values("keeper", LookAround::default()))
        .unwrap();
    assert!(!bot.look_around.on);
    assert_eq!(bot.look_around.every_hours, 4);
    assert_eq!(
        (bot.look_around.from_hour, bot.look_around.to_hour),
        (8, 20)
    );
    assert!(LOOK_AROUND_EVERY_HOURS.contains(&4));
    assert!(LOOK_AROUND_HOURS.contains(&(8, 20)));
    assert!(!look_around_due(&bot, MIDNIGHT_MS + 10 * HOUR_MS, 0));

    let bot = place
        .store()
        .change("keeper", values("keeper", on()))
        .unwrap();
    assert!(look_around_due(&bot, MIDNIGHT_MS + 10 * HOUR_MS, 0));
    // Read again, the record has it.
    assert!(place.store().bots().unwrap()[0].look_around.on);
}

#[test]
fn a_record_without_looking_around_reads_as_off() {
    let place = Place::new();
    let file = bots_path_beside(&place.session);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        r#"{"version":1,"bots":[{"name":"keeper","home":"/home/u/bots/keeper"}]}"#,
    )
    .unwrap();
    let bot = &place.store().bots().unwrap()[0];
    assert_eq!(bot.look_around, LookAround::default());
    assert!(!bot.look_around.on);
}

#[test]
fn it_looks_around_only_in_its_hours_of_the_users_clock() {
    let place = Place::new();
    let bot = place.store().create(values("keeper", on())).unwrap();
    // 8 to 20 by the user's clock.
    assert!(!look_around_due(&bot, MIDNIGHT_MS + 7 * HOUR_MS, 0));
    assert!(look_around_due(&bot, MIDNIGHT_MS + 8 * HOUR_MS, 0));
    assert!(look_around_due(&bot, MIDNIGHT_MS + 19 * HOUR_MS, 0));
    assert!(!look_around_due(&bot, MIDNIGHT_MS + 20 * HOUR_MS, 0));
    // 23:00 UTC is 8:00 a day on, nine hours ahead.
    assert!(look_around_due(&bot, MIDNIGHT_MS + 23 * HOUR_MS, 9 * 3600));
    assert!(!look_around_due(
        &bot,
        MIDNIGHT_MS + 10 * HOUR_MS,
        12 * 3600
    ));
}

#[test]
fn it_looks_around_again_once_its_interval_has_gone_by() {
    let place = Place::new();
    let store = place.store();
    store.create(values("keeper", on())).unwrap();
    let start = MIDNIGHT_MS + 9 * HOUR_MS;
    store.look_around_started("keeper", start).unwrap();
    store.look_around_ended("keeper", false).unwrap();
    let bot = &store.bots().unwrap()[0];
    assert!(!look_around_due(bot, start + HOUR_MS, 0));
    assert!(!look_around_due(bot, start + 4 * HOUR_MS - 1, 0));
    assert!(look_around_due(bot, start + 4 * HOUR_MS, 0));

    let every_hour = LookAround {
        every_hours: 1,
        ..on()
    };
    let bot = store
        .change("keeper", values("keeper", every_hour))
        .unwrap();
    assert!(
        look_around_due(&bot, start + HOUR_MS, 0),
        "a change of the form keeps when it last started"
    );
}

#[test]
fn a_look_around_over_its_minutes_is_overdue() {
    let start = MIDNIGHT_MS + 9 * HOUR_MS;
    let limit = LOOK_AROUND_MINUTES * 60_000;
    assert!(!look_around_overdue(start, start + limit - 1));
    assert!(look_around_overdue(start, start + limit));
}

#[test]
fn failing_again_and_again_turns_it_off_and_a_success_starts_the_count_again() {
    let place = Place::new();
    let store = place.store();
    store.create(values("keeper", on())).unwrap();
    for _ in 1..LOOK_AROUND_FAILURE_LIMIT {
        assert!(!store.look_around_ended("keeper", true).unwrap());
    }
    // A success between them starts the count again.
    assert!(!store.look_around_ended("keeper", false).unwrap());
    for _ in 1..LOOK_AROUND_FAILURE_LIMIT {
        assert!(!store.look_around_ended("keeper", true).unwrap());
    }
    assert!(store.bots().unwrap()[0].look_around.on);
    assert!(
        store.look_around_ended("keeper", true).unwrap(),
        "the last failure turns it off"
    );
    let bot = &store.bots().unwrap()[0];
    assert!(!bot.look_around.on);
    assert_eq!(bot.look_around_failures, LOOK_AROUND_FAILURE_LIMIT);
    assert!(!look_around_due(bot, MIDNIGHT_MS + 10 * HOUR_MS, 0));

    // Turned on again by the form, it counts from none.
    let bot = store.change("keeper", values("keeper", on())).unwrap();
    assert_eq!(bot.look_around_failures, 0);
    assert!(look_around_due(&bot, MIDNIGHT_MS + 10 * HOUR_MS, 0));
}

/// Whatever the form lifted, looking around is given no rule the same
/// bot is not given when it starts as itself, and every rule that
/// refuses for a bot with nothing lifted.
#[test]
fn looking_around_is_never_given_more_than_the_bot_itself() {
    let denied = rules(&bot_settings(&launch(&[])), "deny");
    for lifted in every_lifting() {
        let own = rules(&bot_settings(&launch(&lifted)), "allow");
        let settings = look_around_settings(&launch(&lifted));
        for rule in rules(&settings, "allow") {
            assert!(
                own.contains(&rule),
                "{rule} lifting {lifted:?} is more than the bot itself"
            );
        }
        let refused = rules(&settings, "deny");
        for rule in &denied {
            assert!(refused.contains(rule), "{rule} lifting {lifted:?}");
        }
    }
}

/// Of what the form lifted, looking around takes the three that read:
/// the listing of the issues, `gh` and `git`. Nothing that writes, the
/// web, asking, a worker without approval nor `bot work` comes in, in
/// any set of lifted constraints.
#[test]
fn looking_around_takes_only_the_reading_the_form_lifted() {
    let listing = "Bash(benterm issue list --repository /home/u/src/app *)".to_owned();
    for lifted in every_lifting() {
        let settings = look_around_settings(&launch(&lifted));
        let allowed = rules(&settings, "allow");
        let denied = rules(&settings, "deny");
        let lifts = |constraint| lifted.contains(&constraint);
        assert_eq!(
            allowed.contains(&listing),
            lifts(BotConstraint::IssueList),
            "lifting {lifted:?}"
        );
        assert_eq!(
            denied.contains(&"Bash(benterm issue list *)".to_owned()),
            !lifts(BotConstraint::IssueList),
            "lifting {lifted:?}"
        );
        assert_eq!(
            allowed.contains(&"Bash(gh pr view *)".to_owned()),
            lifts(BotConstraint::GhRead),
            "lifting {lifted:?}"
        );
        assert_eq!(
            allowed.contains(&"Bash(git show *)".to_owned()),
            lifts(BotConstraint::GitRead),
            "lifting {lifted:?}"
        );
        for rule in &allowed {
            let writes = rule.starts_with("Edit")
                || rule.starts_with("Write")
                || rule.starts_with("Web")
                || rule.contains("issue add")
                || rule.contains("bot work")
                || rule.contains("bot consult")
                || rule.contains("bot answer")
                || [
                    "gh issue comment",
                    "gh issue create",
                    "gh issue close",
                    "gh pr comment",
                ]
                .iter()
                .any(|command| rule.contains(command));
            assert!(!writes, "{rule} lifting {lifted:?}");
        }
        let command = look_around_command(None, &launch(&lifted), "見回って");
        let at = command
            .iter()
            .position(|arg| arg == "--permission-mode")
            .unwrap();
        assert_eq!(command[at + 1], "dontAsk", "lifting {lifted:?}");
    }
}

/// The first message tells the reading the form lifted, and only that.
#[test]
fn the_message_of_a_look_around_tells_the_reading_lifted() {
    let reads = [
        BotConstraint::IssueList,
        BotConstraint::GhRead,
        BotConstraint::GitRead,
    ];
    let prompt = look_around_prompt("keeper", "", "", &launch(&reads), &[]);
    for part in [
        "benterm issue list --repository /home/u/src/app",
        "gh pr view",
        "git show",
    ] {
        assert!(prompt.contains(part), "{part} in {prompt}");
    }
    let prompt = look_around_prompt("keeper", "", "", &launch(&[]), &[]);
    for part in ["benterm issue list", "gh pr view", "git show"] {
        assert!(!prompt.contains(part), "{part} in {prompt}");
    }
    let prompt = look_around_prompt("keeper", "", "", &launch(&BotConstraint::ALL), &[]);
    for part in [
        "WebFetch",
        "gh issue comment",
        "issue add",
        "bot work",
        "bot consult",
        "bot answer",
    ] {
        assert!(!prompt.contains(part), "{part} in {prompt}");
    }
}

/// While it looks around it may read, and leave what it found with
/// `bot ask`; it may not write, use the web, write to GitHub, ask for a
/// worker or write down an issue, even where the user's own settings
/// allow those.
#[test]
fn looking_around_only_reads_and_asks() {
    for lifted in [Vec::new(), BotConstraint::ALL.to_vec()] {
        let settings = look_around_settings(&launch(&lifted));
        let allowed = rules(&settings, "allow");
        for rule in ["Read", "Grep", "Glob", "Bash(benterm bot ask *)"] {
            assert!(allowed.contains(&rule.to_owned()), "{rule} in {allowed:?}");
        }
        for rule in &allowed {
            assert!(
                !rule.starts_with("Edit") && !rule.starts_with("Write"),
                "{rule} writes"
            );
            assert!(!rule.contains("bot work"), "{rule}");
            assert!(!rule.contains("bot consult"), "{rule}");
            assert!(!rule.contains("bot answer"), "{rule}");
        }
        let denied = rules(&settings, "deny");
        for rule in [
            "Edit",
            "Write",
            "NotebookEdit",
            "WebFetch",
            "WebSearch",
            "Bash(benterm bot work *)",
            "Bash(benterm bot consult *)",
            "Bash(benterm bot answer *)",
            "Bash(benterm issue add *)",
            "Bash(gh issue comment *)",
            "Bash(gh issue create *)",
            "Bash(gh issue close *)",
            "Bash(gh pr comment *)",
        ] {
            assert!(denied.contains(&rule.to_owned()), "{rule} in {denied:?}");
        }
        let settings: Value = serde_json::from_str(&settings).unwrap();
        assert_eq!(settings["sandbox"]["enabled"], true);
        assert_eq!(
            settings["sandbox"]["network"]["allowedDomains"],
            serde_json::json!([])
        );
        assert_eq!(settings["autoMemoryEnabled"], false);
        assert!(
            settings["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
                .as_str()
                .unwrap()
                .contains("bot-gate"),
            "the gate of its home still runs"
        );
    }
}

/// It runs once and ends, refusing without asking what is not allowed,
/// even when the form lifted the asking; of the role it takes only the
/// model.
#[test]
fn looking_around_runs_once_and_refuses_without_asking() {
    let launch = launch(&BotConstraint::ALL);
    let command = look_around_command(Some("sonnet"), &launch, "見回って");
    assert_eq!(command[0], "claude");
    assert!(command.contains(&"-p".to_owned()), "{command:?}");
    let at = command
        .iter()
        .position(|arg| arg == "--permission-mode")
        .unwrap();
    assert_eq!(command[at + 1], "dontAsk");
    assert_eq!(
        command
            .iter()
            .filter(|arg| *arg == "--permission-mode")
            .count(),
        1
    );
    let at = command.iter().position(|arg| arg == "--settings").unwrap();
    assert_eq!(command[at + 1], look_around_settings(&launch));
    let at = command.iter().position(|arg| arg == "--model").unwrap();
    assert_eq!(command[at + 1], "sonnet");
    assert_eq!(command[command.len() - 2..], ["--", "見回って"]);

    let command = look_around_command(None, &launch, "見回って");
    assert!(!command.contains(&"--model".to_owned()));
}

/// The first message says it only reads, what to leave with `bot ask`,
/// and gives what it asked before as a note, so that it does not ask
/// the same again.
#[test]
fn the_message_of_a_look_around_gives_what_it_asked_before() {
    let dir = tempfile::tempdir().unwrap();
    let asks = BotAsks::open(Some(&dir.path().join("asks.json")));
    let question = |text: &str| BotQuestion {
        text: text.into(),
        options: Vec::new(),
    };
    let answered = asks
        .ask("keeper", vec![question("README の手順が古い")])
        .unwrap();
    asks.answer(answered, vec!["見送る".into()]).unwrap();
    asks.ask("keeper", vec![question("テストが遅い")]).unwrap();
    asks.ask("other", vec![question("ほかの Bot の質問")])
        .unwrap();
    let past = asks.asks().unwrap();

    let prompt = look_around_prompt("keeper", "品質を見る", "メモ", &launch(&[]), &past);
    for part in [
        "keeper",
        "品質を見る",
        "メモ",
        "/home/u/src/app",
        "benterm bot ask",
        "理由",
        "直し方",
        "確かめ方",
        "README の手順が古い",
        "見送る",
        "テストが遅い",
    ] {
        assert!(prompt.contains(part), "{part} in {prompt}");
    }
    assert!(!prompt.contains("ほかの Bot の質問"), "{prompt}");
    assert!(!prompt.contains("benterm bot work"), "{prompt}");
    assert!(!prompt.contains("MEMORY.md に書いて"), "{prompt}");
}

#[test]
fn the_message_of_a_look_around_tells_to_run_benterm_and_gh_alone() {
    for lifted in [Vec::new(), BotConstraint::ALL.to_vec()] {
        let prompt = look_around_prompt("keeper", "", "", &launch(&lifted), &[]);
        for part in ["1回に1つだけ", ";", "&&", "|", "リダイレクト", "sandbox"] {
            assert!(prompt.contains(part), "{part} in {prompt}");
        }
    }
}
