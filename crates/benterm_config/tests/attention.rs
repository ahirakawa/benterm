//! The `[attention.*]` sections: what the app does when an agent waits,
//! fails or finishes.

use benterm_config::{Alerts, AttentionSettings, AttentionState, Config, Loaded, Problem, parse};

fn ok(text: &str) -> Loaded {
    parse(text).expect("text should be TOML")
}

fn problems(loaded: &Loaded) -> Vec<(&str, &Problem)> {
    let warnings = loaded.warnings.iter();
    warnings.map(|w| (w.key.as_str(), &w.problem)).collect()
}

const MARK_AND_NOTIFY: Alerts = Alerts {
    mark: true,
    notification: true,
    dock_badge: false,
    sound: false,
};

#[test]
fn every_state_marks_and_notifies_without_a_badge_or_a_sound_by_default() {
    let settings = Config::default().attention;
    for state in [
        AttentionState::Waiting,
        AttentionState::Error,
        AttentionState::Done,
    ] {
        assert_eq!(settings.of(state), MARK_AND_NOTIFY, "{state:?}");
    }
    assert_eq!(ok("").config.attention, AttentionSettings::default());
}

#[test]
fn each_state_has_a_section_of_its_own() {
    let loaded = ok("[attention.waiting]\n\
         dock_badge = true\n\
         sound = true\n\
         [attention.error]\n\
         notification = false\n\
         [attention.done]\n\
         mark = false\n");
    assert_eq!(loaded.warnings, vec![]);
    let settings = loaded.config.attention;
    assert_eq!(
        settings.of(AttentionState::Waiting),
        Alerts {
            dock_badge: true,
            sound: true,
            ..MARK_AND_NOTIFY
        }
    );
    assert_eq!(
        settings.of(AttentionState::Error),
        Alerts {
            notification: false,
            ..MARK_AND_NOTIFY
        }
    );
    assert_eq!(
        settings.of(AttentionState::Done),
        Alerts {
            mark: false,
            ..MARK_AND_NOTIFY
        }
    );
}

#[test]
fn the_badge_counts_the_agents_in_the_states_that_ask_for_it() {
    let states = [
        AttentionState::Waiting,
        AttentionState::Waiting,
        AttentionState::Done,
        AttentionState::Error,
    ];
    assert_eq!(AttentionSettings::default().badge_count(states), 0);
    let waiting = ok("[attention.waiting]\ndock_badge = true\n")
        .config
        .attention;
    assert_eq!(waiting.badge_count(states), 2);
    let both = ok("[attention.waiting]\ndock_badge = true\n[attention.error]\ndock_badge = true\n")
        .config
        .attention;
    assert_eq!(both.badge_count(states), 3);
}

#[test]
fn a_value_that_is_no_boolean_keeps_the_default_with_a_warning() {
    let loaded = ok("[attention.done]\nsound = \"yes\"\n");
    assert_eq!(loaded.config.attention, AttentionSettings::default());
    assert_eq!(problems(&loaded).len(), 1);
    assert_eq!(problems(&loaded)[0].0, "attention.done.sound");
}

#[test]
fn an_unknown_key_or_state_is_warned_about() {
    let loaded = ok("[attention.done]\nbounce = true\n[attention.idle]\nmark = true\n");
    assert_eq!(loaded.config.attention, AttentionSettings::default());
    let keys: Vec<&str> = problems(&loaded).iter().map(|(key, _)| *key).collect();
    assert_eq!(keys.len(), 2, "{keys:?}");
    assert!(keys.iter().any(|key| key.contains("bounce")), "{keys:?}");
    assert!(keys.iter().any(|key| key.contains("idle")), "{keys:?}");
}
