//! How far a program is, as it tells with OSC 9;4, after the name of its
//! tab.

use std::time::{Duration, Instant};

use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{bind_keys, open_terminal_window};
use gpui::{TestAppContext, VisualTestContext};

/// Opens a window whose one pane runs `script`.
fn open(cx: &mut TestAppContext, script: &str) -> VisualTestContext {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let pty = PtyConfig::command("/bin/sh", ["-c", script]);
    let window = cx
        .update(|cx| open_terminal_window(pty, ConfigFeed::defaults(), cx))
        .unwrap();
    VisualTestContext::from_window(window.into(), cx)
}

fn drawn(cx: &mut VisualTestContext, selector: &str) -> bool {
    cx.debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .is_some()
}

/// Lets the app run until `done`. The program runs in real time, and the
/// timers of the panes on the app's clock, which the test moves.
fn wait_until(
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.executor().advance_clock(Duration::from_millis(25));
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_for(cx: &mut VisualTestContext, selector: &str) {
    wait_until(cx, selector, |cx| drawn(cx, selector));
}

/// Lets the app run for `time` of real time, for a program that is to
/// print nothing the test can wait for.
fn run_for(cx: &mut VisualTestContext, time: Duration) {
    let end = Instant::now() + time;
    while Instant::now() < end {
        cx.executor().advance_clock(Duration::from_millis(25));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui::test]
fn a_percent_is_shown_after_the_name_of_the_tab(cx: &mut TestAppContext) {
    let mut cx = open(cx, r"printf '\033]9;4;1;42\007'; sleep 100");
    wait_for(&mut cx, "tab-progress-0-42");
    assert!(drawn(&mut cx, "tab-progress-0"));
    assert!(!drawn(&mut cx, "tab-progress-error-0"));
}

#[gpui::test]
fn state_0_takes_the_percent_away(cx: &mut TestAppContext) {
    let mut cx = open(
        cx,
        r"printf '\033]9;4;1;42\007'; sleep 1; printf '\033]9;4;0\007'; sleep 100",
    );
    wait_for(&mut cx, "tab-progress-0-42");
    wait_until(&mut cx, "the percent to go", |cx| {
        !drawn(cx, "tab-progress-0")
    });
}

#[gpui::test]
fn a_prompt_takes_the_percent_away(cx: &mut TestAppContext) {
    let mut cx = open(
        cx,
        r"printf '\033]9;4;1;42\007'; sleep 1; printf '\033]133;A\007'; sleep 100",
    );
    wait_for(&mut cx, "tab-progress-0-42");
    wait_until(&mut cx, "the percent to go", |cx| {
        !drawn(cx, "tab-progress-0")
    });
}

#[gpui::test]
fn osc_7501_comes_before_osc_9_4_in_the_same_pane(cx: &mut TestAppContext) {
    let mut cx = open(
        cx,
        r"printf '\033]7501;state=working:app=deploy:progress=40\033\\'; \
          printf '\033]9;4;1;70\007'; sleep 100",
    );
    wait_for(&mut cx, "tab-progress-0-40");
    run_for(&mut cx, Duration::from_millis(500));
    assert!(drawn(&mut cx, "tab-progress-0-40"));
    assert!(!drawn(&mut cx, "tab-progress-0-70"));
}

#[gpui::test]
fn a_percent_above_100_shows_100(cx: &mut TestAppContext) {
    let mut cx = open(cx, r"printf '\033]9;4;1;250\007'; sleep 100");
    wait_for(&mut cx, "tab-progress-0-100");
}

#[gpui::test]
fn a_percent_that_is_no_number_shows_nothing(cx: &mut TestAppContext) {
    let mut cx = open(cx, r"printf '\033]9;4;1;abc\007'; printf ok; sleep 100");
    wait_for(&mut cx, "tab-0-label");
    run_for(&mut cx, Duration::from_millis(500));
    assert!(!drawn(&mut cx, "tab-progress-0"));
}

#[gpui::test]
fn work_without_a_percent_shows_a_mark(cx: &mut TestAppContext) {
    let mut cx = open(cx, r"printf '\033]9;4;3\007'; sleep 100");
    wait_for(&mut cx, "tab-progress-0-indeterminate");
}

#[gpui::test]
fn an_error_shows_its_percent_in_the_color_of_errors(cx: &mut TestAppContext) {
    let mut cx = open(cx, r"printf '\033]9;4;2;60\007'; sleep 100");
    wait_for(&mut cx, "tab-progress-error-0");
    assert!(drawn(&mut cx, "tab-progress-0-60"));
}
