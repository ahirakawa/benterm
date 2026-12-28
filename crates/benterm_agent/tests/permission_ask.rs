//! The short line that says what an agent asks permission for: the name
//! of the tool and the part of its input that says what it does, on one
//! line without control characters, cut at `ASK_LIMIT` characters. The
//! line says whether it was cut.

use benterm_agent::{ASK_LIMIT, Ask, ask_line, permission_ask};
use serde_json::{Value, json};

/// The line, whole or not.
fn line(tool: Option<&str>, input: Option<&Value>) -> Option<String> {
    permission_ask(tool, input).map(|ask| ask.line)
}

fn whole(line: &str) -> Option<Ask> {
    Some(Ask {
        line: line.into(),
        whole: true,
    })
}

#[test]
fn a_command_is_said_with_its_tool() {
    let input = json!({"command": "cargo test", "description": "Run the tests"});
    assert_eq!(
        line(Some("Bash"), Some(&input)),
        Some("Bash: cargo test".into())
    );
}

#[test]
fn an_edit_or_a_write_is_said_by_its_file() {
    for tool in ["Edit", "Write"] {
        let input = json!({"file_path": "/home/u/src/main.rs", "content": "secret"});
        assert_eq!(
            line(Some(tool), Some(&input)),
            Some(format!("{tool}: /home/u/src/main.rs"))
        );
    }
}

#[test]
fn a_command_given_as_its_words_is_joined_with_spaces() {
    let input = json!({"command": ["git", "push", "origin"]});
    assert_eq!(
        line(Some("Bash"), Some(&input)),
        Some("Bash: git push origin".into())
    );
}

#[test]
fn a_tool_whose_input_says_nothing_known_is_not_said() {
    let input = json!({"todos": []});
    assert_eq!(line(Some("TodoWrite"), Some(&input)), None);
    assert_eq!(line(Some("Bash"), None), None);
    assert_eq!(line(None, Some(&json!({"command": "ls"}))), None);
    assert_eq!(line(Some("Bash"), Some(&json!({"command": "  \n "}))), None);
}

#[test]
fn control_characters_are_left_out_and_lines_joined() {
    let input = json!({"command": "echo a\u{1b}[31m\nrm -rf\tbuild\u{7}"});
    assert_eq!(
        line(Some("Bash"), Some(&input)),
        Some("Bash: echo a[31m rm -rf build".into())
    );
    assert_eq!(ask_line("a\u{0}b\r\nc"), whole("ab c"));
    assert_eq!(ask_line("\u{1b}\n"), None);
}

#[test]
fn a_long_line_is_cut_at_the_limit_with_a_mark_and_says_so() {
    assert_eq!(ASK_LIMIT, 200);
    let command = "あ".repeat(500);
    let input = json!({ "command": command });
    let ask = permission_ask(Some("Bash"), Some(&input)).unwrap();
    assert!(!ask.whole);
    assert_eq!(ask.line.chars().count(), ASK_LIMIT);
    assert!(ask.line.starts_with("Bash: あ"));
    assert!(ask.line.ends_with('…'));
    // One character over the limit is cut too.
    let over = "x".repeat(ASK_LIMIT + 1);
    assert!(!ask_line(&over).unwrap().whole);
}

#[test]
fn a_line_at_the_limit_is_kept_whole() {
    let at_limit = "x".repeat(ASK_LIMIT);
    assert_eq!(ask_line(&at_limit), whole(&at_limit));
    let command = "y".repeat(ASK_LIMIT - "Bash: ".len());
    let ask = permission_ask(Some("Bash"), Some(&json!({ "command": command }))).unwrap();
    assert!(ask.whole);
    assert_eq!(ask.line.chars().count(), ASK_LIMIT);
}

#[test]
fn a_short_line_is_whole() {
    let input = json!({"command": "cargo test"});
    assert!(permission_ask(Some("Bash"), Some(&input)).unwrap().whole);
}
