//! The `[bot_work]` section: the limits on the workers the app starts
//! for bots. One at a time, three a day for each repository, two hours
//! for each, and two pull requests not merged for each repository,
//! unless the file says otherwise.

use benterm_config::{BotWorkSettings, Config, Loaded, Problem, parse, setting_keys};

fn ok(text: &str) -> Loaded {
    parse(text).expect("text should be TOML")
}

fn problems(loaded: &Loaded) -> Vec<(&str, &Problem)> {
    let warnings = loaded.warnings.iter();
    warnings.map(|w| (w.key.as_str(), &w.problem)).collect()
}

#[test]
fn the_limits_are_those_of_the_requirements_by_default() {
    let settings = Config::default().bot_work;
    assert_eq!(settings.max_running, 1);
    assert_eq!(settings.max_per_day, 3);
    assert_eq!(settings.max_minutes, 120);
    assert_eq!(settings.max_open_pull_requests, 2);
    assert_eq!(settings, BotWorkSettings::default());
    assert_eq!(ok("").config.bot_work, BotWorkSettings::default());
}

#[test]
fn the_section_sets_each_limit() {
    let loaded = ok(
        "[bot_work]\nmax_running = 2\nmax_per_day = 5\nmax_minutes = 30\n\
         max_open_pull_requests = 4\n",
    );
    assert_eq!(loaded.warnings, vec![]);
    let settings = loaded.config.bot_work;
    assert_eq!(settings.max_running, 2);
    assert_eq!(settings.max_per_day, 5);
    assert_eq!(settings.max_minutes, 30);
    assert_eq!(settings.max_open_pull_requests, 4);
}

#[test]
fn a_limit_out_of_range_is_replaced_by_the_default_with_a_warning() {
    let loaded = ok("[bot_work]\nmax_running = 0\nmax_minutes = 100000\n");
    assert_eq!(loaded.config.bot_work, BotWorkSettings::default());
    let keys: Vec<&str> = problems(&loaded).iter().map(|(key, _)| *key).collect();
    assert_eq!(keys, ["bot_work.max_running", "bot_work.max_minutes"]);
}

#[test]
fn an_unknown_key_is_warned_about() {
    let loaded = ok("[bot_work]\nmax_hours = 2\n");
    assert_eq!(
        problems(&loaded),
        [("bot_work.max_hours", &Problem::UnknownKey)]
    );
}

#[test]
fn the_keys_are_known_to_the_file() {
    let keys = setting_keys();
    for key in [
        "bot_work.max_running",
        "bot_work.max_per_day",
        "bot_work.max_minutes",
        "bot_work.max_open_pull_requests",
    ] {
        assert!(keys.iter().any(|known| known == key), "{key}");
    }
}
