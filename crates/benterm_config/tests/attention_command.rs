//! The `[attention.command]` section: what the app does when a command
//! of a shell that ran long finishes.

use std::time::Duration;

use benterm_config::{Alerts, CommandAlerts, CommandWhen, Config, Loaded, parse};

fn ok(text: &str) -> Loaded {
    parse(text).expect("text should be TOML")
}

fn command(text: &str) -> CommandAlerts {
    let loaded = ok(text);
    assert_eq!(loaded.warnings, vec![], "{text}");
    loaded.config.attention.command
}

fn keys_warned(loaded: &Loaded) -> Vec<&str> {
    loaded.warnings.iter().map(|w| w.key.as_str()).collect()
}

fn seconds(n: u64) -> Duration {
    Duration::from_secs(n)
}

#[test]
fn by_default_a_command_of_30_seconds_marks_and_notifies_out_of_view() {
    let settings = Config::default().attention.command;
    assert_eq!(settings.when, CommandWhen::Unfocused);
    assert_eq!(settings.min_seconds, 30);
    assert_eq!(
        settings.alerts,
        Alerts {
            mark: true,
            notification: true,
            dock_badge: false,
            sound: false,
        }
    );
    assert_eq!(command(""), settings);
}

#[test]
fn the_section_takes_when_min_seconds_and_the_four_alerts() {
    let settings = command(
        "[attention.command]\n\
         when = \"always\"\n\
         min_seconds = 5\n\
         mark = false\n\
         notification = false\n\
         dock_badge = true\n\
         sound = true\n",
    );
    assert_eq!(settings.when, CommandWhen::Always);
    assert_eq!(settings.min_seconds, 5);
    assert_eq!(
        settings.alerts,
        Alerts {
            mark: false,
            notification: false,
            dock_badge: true,
            sound: true,
        }
    );
    assert_eq!(
        command("[attention.command]\nwhen = \"never\"\n").when,
        CommandWhen::Never
    );
    assert_eq!(
        command("[attention.command]\nwhen = \"unfocused\"\n").when,
        CommandWhen::Unfocused
    );
}

#[test]
fn never_tells_of_no_command() {
    let settings = command("[attention.command]\nwhen = \"never\"\n");
    for looked_at in [false, true] {
        assert!(!settings.fires(seconds(30), looked_at));
        assert!(!settings.fires(seconds(3600), looked_at));
    }
}

#[test]
fn unfocused_tells_only_of_a_pane_the_user_does_not_look_at() {
    let settings = command("[attention.command]\nwhen = \"unfocused\"\n");
    assert!(settings.fires(seconds(30), false));
    assert!(!settings.fires(seconds(30), true));
    assert!(!settings.fires(seconds(3600), true));
}

#[test]
fn always_tells_also_of_the_pane_the_user_looks_at() {
    let settings = command("[attention.command]\nwhen = \"always\"\n");
    assert!(settings.fires(seconds(30), false));
    assert!(settings.fires(seconds(30), true));
}

#[test]
fn a_command_shorter_than_min_seconds_is_not_told() {
    for when in ["unfocused", "always"] {
        let settings = command(&format!("[attention.command]\nwhen = \"{when}\"\n"));
        let just_short = seconds(30) - Duration::from_millis(1);
        assert!(!settings.fires(just_short, false), "{when}");
        assert!(settings.fires(seconds(30), false), "{when}");
        assert!(settings.fires(seconds(31), false), "{when}");
    }
    let settings = command("[attention.command]\nmin_seconds = 0\n");
    assert!(settings.fires(Duration::ZERO, false));
    let settings = command("[attention.command]\nmin_seconds = 120\n");
    assert!(!settings.fires(seconds(119), false));
    assert!(settings.fires(seconds(120), false));
}

#[test]
fn a_wrong_when_or_min_seconds_keeps_the_default_with_a_warning() {
    let loaded = ok("[attention.command]\nwhen = \"sometimes\"\nmin_seconds = -1\n");
    assert_eq!(loaded.config.attention.command, CommandAlerts::default());
    assert_eq!(
        keys_warned(&loaded),
        ["attention.command.when", "attention.command.min_seconds"]
    );
    let loaded = ok("[attention.command]\nwhen = true\nmin_seconds = \"30\"\n");
    assert_eq!(loaded.config.attention.command, CommandAlerts::default());
    assert_eq!(loaded.warnings.len(), 2, "{:?}", loaded.warnings);
}

#[test]
fn an_unknown_key_of_the_section_is_warned_about() {
    let loaded = ok("[attention.command]\nbounce = true\n");
    assert_eq!(keys_warned(&loaded), ["attention.command.bounce"]);
}
