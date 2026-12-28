//! Writes to the clipboard with OSC 52, and the gate a write passes
//! before it reaches the clipboard.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use benterm_core::clipboard::{
    Answer, CLIPBOARD_WRITE_BYTES, ClipboardGate, ClipboardPolicy, Offered, PREVIEW_CHARS, preview,
};
use benterm_core::{AlacrittyCore, GridSize, TerminalCore, TerminalEvent};

fn core_after(bytes: &[u8]) -> AlacrittyCore {
    let mut core = AlacrittyCore::new(GridSize::new(4, 20), 100);
    core.feed(bytes);
    core
}

fn events_after(bytes: &[u8]) -> Vec<TerminalEvent> {
    core_after(bytes).take_events()
}

fn store(selection: &str, text: &str) -> Vec<u8> {
    format!("\x1b]52;{selection};{}\x07", STANDARD.encode(text)).into_bytes()
}

fn write(text: &str) -> TerminalEvent {
    TerminalEvent::ClipboardWrite(text.to_owned())
}

#[test]
fn osc_52_for_the_clipboard_is_a_write() {
    assert_eq!(events_after(&store("c", "hello")), [write("hello")]);
}

#[test]
fn osc_52_without_a_selection_writes_the_clipboard() {
    assert_eq!(events_after(&store("", "hello")), [write("hello")]);
}

#[test]
fn osc_52_ended_by_st_is_a_write() {
    let bytes = format!("\x1b]52;c;{}\x1b\\", STANDARD.encode("hello"));
    assert_eq!(events_after(bytes.as_bytes()), [write("hello")]);
}

#[test]
fn osc_52_for_the_primary_selection_is_not_a_write() {
    assert_eq!(events_after(&store("p", "hello")), []);
    assert_eq!(events_after(&store("s", "hello")), []);
}

#[test]
fn a_write_of_the_limit_is_kept() {
    let text = "a".repeat(CLIPBOARD_WRITE_BYTES);
    assert_eq!(events_after(&store("c", &text)), [write(&text)]);
}

#[test]
fn a_write_beyond_the_limit_is_dropped() {
    let text = "a".repeat(CLIPBOARD_WRITE_BYTES + 1);
    assert_eq!(events_after(&store("c", &text)), []);
}

#[test]
fn a_write_longer_than_an_osc_may_be_is_dropped_and_not_cut() {
    // The parsers are given only the start of an OSC this long.
    let text = "a".repeat(200 * 1024);
    assert_eq!(events_after(&store("c", &text)), []);
}

#[test]
fn a_write_that_is_no_base64_is_dropped() {
    assert_eq!(events_after(b"\x1b]52;c;not base64!\x07"), []);
}

#[test]
fn a_query_of_the_clipboard_is_not_answered() {
    let mut core = core_after(b"\x1b]52;c;?\x07\x1b]52;;?\x1b\\");
    assert_eq!(core.take_events(), []);
    assert_eq!(core.take_pty_replies(), b"");
}

#[test]
fn text_after_a_write_is_still_drawn() {
    let mut bytes = store("c", "hello");
    bytes.extend_from_slice(b"after");
    let core = core_after(&bytes);
    assert_eq!(core.snapshot().rows[0].text().trim_end(), "after");
}

#[test]
fn the_preview_leaves_out_control_characters() {
    assert_eq!(preview("a\x1b[31mb\x07c"), "a[31mbc");
    assert_eq!(preview("one\ntwo\tthree\r\n"), "one two three ");
    assert_eq!(preview("a\u{202e}b"), "ab");
}

#[test]
fn the_preview_is_cut_to_its_length() {
    let long = "あ".repeat(PREVIEW_CHARS + 10);
    let shown = preview(&long);
    assert_eq!(shown, format!("{}…", "あ".repeat(PREVIEW_CHARS)));
    assert_eq!(
        preview(&"a".repeat(PREVIEW_CHARS)),
        "a".repeat(PREVIEW_CHARS)
    );
}

#[test]
fn ask_holds_the_write_until_it_is_allowed() {
    let mut gate = ClipboardGate::default();
    assert_eq!(
        gate.offer(ClipboardPolicy::Ask, true, "secret\ntext".into()),
        Offered::Asked
    );
    let pending = gate.pending().expect("a write waits");
    assert_eq!(pending.preview, "secret text");
    assert_eq!(pending.chars, 11);
    assert_eq!(gate.answer(Answer::Allow), Some("secret\ntext".to_owned()));
    assert_eq!(gate.pending(), None);
    // Allowing once does not allow the next write.
    assert_eq!(
        gate.offer(ClipboardPolicy::Ask, true, "next".into()),
        Offered::Asked
    );
}

#[test]
fn ask_writes_nothing_when_denied() {
    let mut gate = ClipboardGate::default();
    gate.offer(ClipboardPolicy::Ask, true, "secret".into());
    assert_eq!(gate.answer(Answer::Deny), None);
    assert_eq!(gate.pending(), None);
    assert_eq!(gate.answer(Answer::Allow), None);
}

#[test]
fn a_new_write_replaces_the_one_that_waits() {
    let mut gate = ClipboardGate::default();
    gate.offer(ClipboardPolicy::Ask, true, "first".into());
    gate.offer(ClipboardPolicy::Ask, true, "second".into());
    assert_eq!(gate.pending().unwrap().preview, "second");
    assert_eq!(gate.answer(Answer::Allow), Some("second".to_owned()));
}

#[test]
fn always_allow_stops_asking_in_this_gate() {
    let mut gate = ClipboardGate::default();
    gate.offer(ClipboardPolicy::Ask, true, "first".into());
    assert_eq!(gate.answer(Answer::AlwaysAllow), Some("first".to_owned()));
    assert_eq!(
        gate.offer(ClipboardPolicy::Ask, true, "second".into()),
        Offered::Write("second".into())
    );
    // Another pane has a gate of its own and still asks.
    assert_eq!(
        ClipboardGate::default().offer(ClipboardPolicy::Ask, true, "third".into()),
        Offered::Asked
    );
}

#[test]
fn always_allow_does_not_outdo_deny() {
    let mut gate = ClipboardGate::default();
    gate.offer(ClipboardPolicy::Ask, true, "first".into());
    gate.answer(Answer::AlwaysAllow);
    assert_eq!(
        gate.offer(ClipboardPolicy::Deny, true, "second".into()),
        Offered::Refused
    );
}

#[test]
fn allow_writes_at_once() {
    let mut gate = ClipboardGate::default();
    assert_eq!(
        gate.offer(ClipboardPolicy::Allow, true, "text".into()),
        Offered::Write("text".into())
    );
    assert_eq!(gate.pending(), None);
}

#[test]
fn deny_refuses_every_write() {
    let mut gate = ClipboardGate::default();
    assert_eq!(
        gate.offer(ClipboardPolicy::Deny, true, "text".into()),
        Offered::Refused
    );
    assert_eq!(gate.pending(), None);
}

#[test]
fn a_pane_without_the_focus_is_refused_whatever_the_policy() {
    for policy in [
        ClipboardPolicy::Ask,
        ClipboardPolicy::Allow,
        ClipboardPolicy::Deny,
    ] {
        let mut gate = ClipboardGate::default();
        assert_eq!(gate.offer(policy, false, "text".into()), Offered::Refused);
        assert_eq!(gate.pending(), None);
    }
    let mut gate = ClipboardGate::default();
    gate.offer(ClipboardPolicy::Ask, true, "first".into());
    gate.answer(Answer::AlwaysAllow);
    assert_eq!(
        gate.offer(ClipboardPolicy::Ask, false, "second".into()),
        Offered::Refused
    );
}

#[test]
fn the_gate_refuses_a_write_beyond_the_limit() {
    let mut gate = ClipboardGate::default();
    let text = "a".repeat(CLIPBOARD_WRITE_BYTES + 1);
    assert_eq!(
        gate.offer(ClipboardPolicy::Allow, true, text),
        Offered::Refused
    );
}

#[test]
fn deny_set_later_drops_the_write_that_waits() {
    let mut gate = ClipboardGate::default();
    gate.offer(ClipboardPolicy::Ask, true, "text".into());
    gate.set_policy(ClipboardPolicy::Deny);
    assert_eq!(gate.pending(), None);
    assert_eq!(gate.answer(Answer::Allow), None);
}
