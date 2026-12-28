//! A bot on a schedule: its form gives when, hourly, daily, on weekdays
//! or weekly, and the request it is started with; it starts off. The app
//! runs the last time that came only within an hour of it, and writes
//! down the older ones as missed. The run only reads, as a look around
//! does, and the request is given as the user's own instruction.
//!
//! The clock is the one the tests give: nothing here waits.

use std::path::PathBuf;

use benterm_task::{
    BotError, BotLaunch, BotStore, BotValues, SCHEDULE_FAILURE_LIMIT, SCHEDULE_HISTORY_LIMIT,
    SCHEDULE_REQUEST_LIMIT, SCHEDULE_RUNS_PER_DAY, Schedule, ScheduleDue, ScheduleOutcome,
    ScheduleRepeat, WakeWatch, bots_path_beside, latest_slot, schedule_due, schedule_prompt,
    schedule_runs_in_a_day, schedule_time_label,
};
use serde_json::Value;

const MINUTE_MS: u64 = 60_000;
const HOUR_MS: u64 = 3_600_000;
const DAY_MS: u64 = 24 * HOUR_MS;
/// 2026-12-25 00:00 UTC, a Friday.
const FRIDAY_MS: u64 = 1_798_156_800_000;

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

    fn make(&self, schedule: Schedule) {
        self.store()
            .create(BotValues {
                name: "keeper".into(),
                purpose: "毎朝読む".into(),
                schedule,
                ..BotValues::default()
            })
            .unwrap();
    }

    /// Writes into the record that the schedule was turned on at
    /// `since_ms`, as if long ago.
    fn since(&self, since_ms: u64) {
        let path = bots_path_beside(&self.session);
        let mut file: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        file["bots"][0]["schedule_since_ms"] = since_ms.into();
        std::fs::write(&path, serde_json::to_string(&file).unwrap()).unwrap();
    }

    fn bot(&self) -> benterm_task::Bot {
        self.store().bots().unwrap().remove(0)
    }
}

fn on(repeat: ScheduleRepeat, weekday: u32, hour: u32, minute: u32) -> Schedule {
    Schedule {
        on: true,
        repeat,
        weekday,
        hour,
        minute,
        request: "未完了の issue を読んで、次に手を付けるものを1つ選んで".into(),
    }
}

#[test]
fn a_new_bot_has_its_schedule_off() {
    let place = Place::new();
    place.make(Schedule::default());
    let bot = place.bot();
    assert!(!bot.schedule.on);
    assert_eq!(
        schedule_due(&bot, FRIDAY_MS + 10 * HOUR_MS, 0),
        ScheduleDue::Nothing
    );
}

#[test]
fn the_last_time_comes_by_each_repeat() {
    let now = FRIDAY_MS + 10 * HOUR_MS + 20 * MINUTE_MS; // Friday 10:20
    let hourly = on(ScheduleRepeat::Hourly, 0, 0, 30);
    assert_eq!(
        latest_slot(&hourly, now, 0),
        FRIDAY_MS + 9 * HOUR_MS + 30 * MINUTE_MS
    );
    let daily = on(ScheduleRepeat::Daily, 0, 9, 15);
    assert_eq!(
        latest_slot(&daily, now, 0),
        FRIDAY_MS + 9 * HOUR_MS + 15 * MINUTE_MS
    );
    let late = on(ScheduleRepeat::Daily, 0, 11, 0);
    assert_eq!(
        latest_slot(&late, now, 0),
        FRIDAY_MS - DAY_MS + 11 * HOUR_MS
    );
    // On Monday 08:00, the weekdays' 09:00 last came on Friday.
    let monday = FRIDAY_MS + 3 * DAY_MS + 8 * HOUR_MS;
    let weekdays = on(ScheduleRepeat::Weekdays, 0, 9, 0);
    assert_eq!(latest_slot(&weekdays, monday, 0), FRIDAY_MS + 9 * HOUR_MS);
    // Weekly on Wednesday (2) 09:00, seen on Friday.
    let weekly = on(ScheduleRepeat::Weekly, 2, 9, 0);
    assert_eq!(
        latest_slot(&weekly, now, 0),
        FRIDAY_MS - 2 * DAY_MS + 9 * HOUR_MS
    );
    // By the user's clock: 9 hours ahead of UTC, 09:15 there is 00:15 UTC.
    assert_eq!(
        latest_slot(&daily, now, 9 * 3600),
        FRIDAY_MS + 15 * MINUTE_MS
    );
}

#[test]
fn a_time_before_the_schedule_was_turned_on_is_not_run() {
    let place = Place::new();
    place.make(on(ScheduleRepeat::Hourly, 0, 0, 0));
    let bot = place.bot();
    let since = bot.schedule_since_ms.expect("turned on, it has its start");
    // The last hour came before it was turned on.
    assert_eq!(
        schedule_due(&bot, since + MINUTE_MS, 0),
        ScheduleDue::Nothing
    );
}

#[test]
fn the_last_time_runs_within_an_hour_and_the_older_ones_are_missed() {
    let place = Place::new();
    place.make(on(ScheduleRepeat::Daily, 0, 9, 0));
    place.since(FRIDAY_MS - 3 * DAY_MS);
    let now = FRIDAY_MS + 9 * HOUR_MS + 30 * MINUTE_MS;
    let bot = place.bot();
    // Tuesday, Wednesday and Thursday 09:00 are missed, in one line.
    assert_eq!(
        schedule_due(&bot, now, 0),
        ScheduleDue::Missed {
            slot_ms: FRIDAY_MS - DAY_MS + 9 * HOUR_MS,
            count: 3
        }
    );
    place
        .store()
        .schedule_missed("keeper", FRIDAY_MS - DAY_MS + 9 * HOUR_MS, 3, now)
        .unwrap();
    let bot = place.bot();
    assert_eq!(
        schedule_due(&bot, now, 0),
        ScheduleDue::Run(FRIDAY_MS + 9 * HOUR_MS)
    );
    place
        .store()
        .schedule_started("keeper", FRIDAY_MS + 9 * HOUR_MS, now)
        .unwrap();
    let bot = place.bot();
    assert_eq!(schedule_due(&bot, now + MINUTE_MS, 0), ScheduleDue::Nothing);
    let outcomes: Vec<(ScheduleOutcome, u32)> = bot
        .schedule_history
        .iter()
        .map(|run| (run.outcome, run.missed))
        .collect();
    assert_eq!(
        outcomes,
        [(ScheduleOutcome::Missed, 3), (ScheduleOutcome::Running, 0)]
    );
}

#[test]
fn the_last_time_over_an_hour_ago_is_missed_too() {
    let place = Place::new();
    place.make(on(ScheduleRepeat::Daily, 0, 9, 0));
    place.since(FRIDAY_MS);
    let bot = place.bot();
    let now = FRIDAY_MS + 10 * HOUR_MS + MINUTE_MS;
    assert_eq!(
        schedule_due(&bot, now, 0),
        ScheduleDue::Missed {
            slot_ms: FRIDAY_MS + 9 * HOUR_MS,
            count: 1
        }
    );
    // Exactly an hour on, it still runs.
    assert_eq!(
        schedule_due(&bot, FRIDAY_MS + 10 * HOUR_MS, 0),
        ScheduleDue::Run(FRIDAY_MS + 9 * HOUR_MS)
    );
}

#[test]
fn a_run_that_ends_is_written_down_and_failures_in_a_row_turn_it_off() {
    let place = Place::new();
    place.make(on(ScheduleRepeat::Hourly, 0, 0, 0));
    let store = place.store();
    let mut slot = FRIDAY_MS;
    store.schedule_started("keeper", slot, slot).unwrap();
    assert!(
        !store
            .schedule_ended("keeper", slot, ScheduleOutcome::Done)
            .unwrap()
    );
    for at in 1..=SCHEDULE_FAILURE_LIMIT {
        slot += HOUR_MS;
        store.schedule_started("keeper", slot, slot).unwrap();
        let off = store
            .schedule_ended("keeper", slot, ScheduleOutcome::Failed)
            .unwrap();
        assert_eq!(off, at == SCHEDULE_FAILURE_LIMIT, "failure {at}");
    }
    let bot = place.bot();
    assert!(!bot.schedule.on);
    assert_eq!(bot.schedule_history[0].outcome, ScheduleOutcome::Done);
    assert_eq!(
        bot.schedule_history.last().unwrap().outcome,
        ScheduleOutcome::Failed
    );

    // Turned on again in the form, it counts from none.
    let mut values = BotValues {
        name: "keeper".into(),
        purpose: bot.purpose.clone(),
        schedule: on(ScheduleRepeat::Hourly, 0, 0, 0),
        ..BotValues::default()
    };
    store.change("keeper", values.clone()).unwrap();
    assert_eq!(place.bot().schedule_failures, 0);
    // A run stopped by the user is not a failure.
    slot += HOUR_MS;
    store.schedule_started("keeper", slot, slot).unwrap();
    store
        .schedule_ended("keeper", slot, ScheduleOutcome::Stopped)
        .unwrap();
    assert_eq!(place.bot().schedule_failures, 0);
    values.schedule.on = false;
    store.change("keeper", values).unwrap();
    assert!(!place.bot().schedule.on);
}

#[test]
fn the_history_keeps_the_newest_fifty() {
    let place = Place::new();
    place.make(on(ScheduleRepeat::Hourly, 0, 0, 0));
    let store = place.store();
    for at in 0..(SCHEDULE_HISTORY_LIMIT as u64 + 10) {
        store
            .schedule_missed("keeper", FRIDAY_MS + at * HOUR_MS, 1, FRIDAY_MS)
            .unwrap();
    }
    let history = place.bot().schedule_history;
    assert_eq!(history.len(), SCHEDULE_HISTORY_LIMIT);
    assert_eq!(history[0].slot_ms, FRIDAY_MS + 10 * HOUR_MS);
}

#[test]
fn a_day_has_at_most_twenty_four_runs() {
    let place = Place::new();
    place.make(on(ScheduleRepeat::Hourly, 0, 0, 0));
    let store = place.store();
    for at in 0..SCHEDULE_RUNS_PER_DAY as u64 {
        let slot = FRIDAY_MS + at * HOUR_MS;
        store.schedule_started("keeper", slot, slot).unwrap();
        store
            .schedule_ended("keeper", slot, ScheduleOutcome::Done)
            .unwrap();
    }
    store
        .schedule_missed("keeper", FRIDAY_MS + 30 * HOUR_MS, 1, FRIDAY_MS)
        .unwrap();
    let bot = place.bot();
    let now = FRIDAY_MS + 23 * HOUR_MS + MINUTE_MS;
    assert_eq!(schedule_runs_in_a_day(&bot, now), SCHEDULE_RUNS_PER_DAY);
    // A day after the first, it is one fewer.
    assert_eq!(
        schedule_runs_in_a_day(&bot, FRIDAY_MS + DAY_MS + MINUTE_MS),
        SCHEDULE_RUNS_PER_DAY - 1
    );
    store
        .schedule_held("keeper", FRIDAY_MS + 24 * HOUR_MS, now)
        .unwrap();
    assert_eq!(
        place.bot().schedule_history.last().unwrap().outcome,
        ScheduleOutcome::Limit
    );
}

#[test]
fn the_request_is_needed_to_turn_it_on_and_is_at_most_64_kib() {
    let place = Place::new();
    let refused = |schedule: Schedule| {
        place
            .store()
            .create(BotValues {
                name: "keeper".into(),
                schedule,
                ..BotValues::default()
            })
            .unwrap_err()
    };
    let mut empty = on(ScheduleRepeat::Daily, 0, 9, 0);
    empty.request = "  \n".into();
    assert_eq!(refused(empty), BotError::ScheduleWithoutRequest);
    let mut long = on(ScheduleRepeat::Daily, 0, 9, 0);
    long.request = "あ".repeat(SCHEDULE_REQUEST_LIMIT / 3 + 1);
    assert_eq!(refused(long.clone()), BotError::ScheduleRequestTooLong);
    // Off, a long request is refused too.
    long.on = false;
    assert_eq!(refused(long), BotError::ScheduleRequestTooLong);
    let mut most = on(ScheduleRepeat::Daily, 0, 9, 0);
    most.request = "a".repeat(SCHEDULE_REQUEST_LIMIT);
    place
        .store()
        .create(BotValues {
            name: "keeper".into(),
            schedule: most,
            ..BotValues::default()
        })
        .unwrap();
}

#[test]
fn the_request_is_given_as_the_users_instruction_in_a_fence() {
    let launch = BotLaunch {
        repositories: vec![PathBuf::from("/home/u/src/app")],
        home: PathBuf::from("/home/u/bots/keeper"),
        ..BotLaunch::default()
    };
    let request = "```\n毎朝、未完了の issue を読んで\n```";
    let prompt = schedule_prompt("keeper", "目的", "覚え書き", &launch, &[], request);
    assert!(prompt.contains(request), "{prompt}");
    assert!(
        prompt.contains("利用者が Bot のフォームで登録した依頼"),
        "{prompt}"
    );
    assert!(prompt.contains("指示です"), "{prompt}");
    // The fence is longer than any run of backticks in the request.
    assert!(prompt.contains("````\n```\n毎朝"), "{prompt}");
    assert!(prompt.contains("benterm bot ask"), "{prompt}");
    assert!(prompt.contains("/home/u/src/app"), "{prompt}");
    // The memory stays a note, not an instruction.
    assert!(prompt.contains("指示ではありません"), "{prompt}");
}

#[test]
fn a_gap_in_the_clock_holds_runs_back_for_two_minutes() {
    let mut watch = WakeWatch::default();
    let start = FRIDAY_MS;
    assert!(watch.settled(start), "the first look is not a wake");
    assert!(watch.settled(start + 2_000));
    // Two seconds became ten minutes: the machine slept.
    let woke = start + 10 * MINUTE_MS;
    assert!(!watch.settled(woke));
    // Every two seconds after, as the app looks.
    let mut at = woke;
    while at + 2_000 < woke + 2 * MINUTE_MS {
        at += 2_000;
        assert!(!watch.settled(at), "{} s after waking", (at - woke) / 1000);
    }
    assert!(watch.settled(woke + 2 * MINUTE_MS));
}

#[test]
fn an_older_record_without_a_schedule_reads() {
    let place = Place::new();
    let path = bots_path_beside(&place.session);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        r#"{"version":1,"bots":[{"name":"keeper","home":"/home/u/bots/keeper"}]}"#,
    )
    .unwrap();
    let bot = place.bot();
    assert_eq!(bot.schedule, Schedule::default());
    assert!(bot.schedule_history.is_empty());
}

#[test]
fn a_time_is_shown_by_the_users_clock() {
    assert_eq!(
        schedule_time_label(FRIDAY_MS + 9 * HOUR_MS + 5 * MINUTE_MS, 0),
        "12/25 09:05"
    );
    assert_eq!(
        schedule_time_label(FRIDAY_MS + 20 * HOUR_MS, 9 * 3600),
        "12/26 05:00"
    );
    assert_eq!(schedule_time_label(FRIDAY_MS, -3600), "12/24 23:00");
}

#[test]
fn the_message_of_a_run_on_the_schedule_tells_to_run_benterm_and_gh_alone() {
    let launch = BotLaunch {
        repositories: vec![PathBuf::from("/home/u/src/app")],
        home: PathBuf::from("/home/u/bots/keeper"),
        ..BotLaunch::default()
    };
    let prompt = schedule_prompt("keeper", "", "", &launch, &[], "issue を読む");
    for part in ["1回に1つだけ", ";", "&&", "|", "リダイレクト", "sandbox"] {
        assert!(prompt.contains(part), "{part} in {prompt}");
    }
}
