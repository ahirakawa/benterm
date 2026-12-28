//! The `[attention.permission]` section: whether the notification of an
//! agent asking a permission says what it asks for, and has Allow and
//! Deny on it.

use benterm_config::{Config, Loaded, PermissionAlerts, parse};

fn ok(text: &str) -> Loaded {
    parse(text).expect("text should be TOML")
}

fn permission(text: &str) -> PermissionAlerts {
    let loaded = ok(text);
    assert_eq!(loaded.warnings, vec![], "{text}");
    loaded.config.attention.permission
}

fn keys_warned(loaded: &Loaded) -> Vec<&str> {
    loaded.warnings.iter().map(|w| w.key.as_str()).collect()
}

#[test]
fn by_default_the_notification_says_what_is_asked_and_has_the_buttons() {
    let settings = Config::default().attention.permission;
    assert_eq!(
        settings,
        PermissionAlerts {
            details: true,
            buttons: true,
        }
    );
    assert_eq!(permission(""), settings);
    assert!(settings.shows_buttons());
}

#[test]
fn each_key_turns_its_part_off() {
    let settings = permission("[attention.permission]\nbuttons = false\n");
    assert!(settings.details);
    assert!(!settings.shows_buttons());
    let settings = permission("[attention.permission]\ndetails = false\n");
    assert!(!settings.details);
}

#[test]
fn without_the_details_there_are_no_buttons_either() {
    let settings = permission("[attention.permission]\ndetails = false\nbuttons = true\n");
    assert!(settings.buttons);
    assert!(!settings.shows_buttons());
}

#[test]
fn a_wrong_value_keeps_the_default_with_a_warning() {
    let loaded = ok("[attention.permission]\ndetails = \"no\"\nbuttons = 0\n");
    assert_eq!(
        loaded.config.attention.permission,
        PermissionAlerts::default()
    );
    assert_eq!(
        keys_warned(&loaded),
        [
            "attention.permission.details",
            "attention.permission.buttons"
        ]
    );
}

#[test]
fn an_unknown_key_of_the_section_is_warned_about() {
    let loaded = ok("[attention.permission]\nreply = true\n");
    assert_eq!(keys_warned(&loaded), ["attention.permission.reply"]);
}
