//! The `[keys]` section: keys bound to the commands of the palette, or
//! taken away from what they run.

use benterm_config::{Config, KeySetting, Loaded, Problem, parse};

fn ok(text: &str) -> Loaded {
    parse(text).expect("text should be TOML")
}

fn setting(key: &str, command: &str) -> KeySetting {
    KeySetting {
        key: key.into(),
        command: command.into(),
    }
}

#[test]
fn no_key_is_set_by_default() {
    assert_eq!(Config::default().keys, []);
}

#[test]
fn each_entry_pairs_a_key_with_a_command_or_takes_the_key_away() {
    let loaded = ok("[keys]\n\"cmd-alt-d\" = \"Pane: Split Down\"\n\"cmd-d\" = \"\"\n");
    assert_eq!(loaded.warnings, []);
    let mut keys = loaded.config.keys;
    keys.sort_by(|a, b| a.key.cmp(&b.key));
    assert_eq!(
        keys,
        [
            setting("cmd-alt-d", "Pane: Split Down"),
            setting("cmd-d", "")
        ]
    );
    assert!(keys[1].removes());
    assert!(!keys[0].removes());
}

#[test]
fn an_entry_that_is_not_a_string_is_skipped_and_told() {
    let loaded = ok("[keys]\n\"cmd-alt-d\" = 3\n\"cmd-alt-e\" = \"Tab: New Tab\"\n");
    assert_eq!(loaded.config.keys, [setting("cmd-alt-e", "Tab: New Tab")]);
    let problems: Vec<(&str, &Problem)> = loaded
        .warnings
        .iter()
        .map(|warning| (warning.key.as_str(), &warning.problem))
        .collect();
    assert_eq!(
        problems,
        [(
            "keys.cmd-alt-d",
            &Problem::WrongType {
                expected: "the name of a command, or \"\" to take the key away"
            }
        )]
    );
}
