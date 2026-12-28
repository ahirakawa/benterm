//! The work bots ask for with `benterm bot work`: kept beside the session
//! file from the request to how it ended, so it is still there after a
//! restart, and held against the limits before a worker starts.

use std::path::{Path, PathBuf};

use benterm_report::ReportStatus;
use benterm_task::{
    BOT_WORK_REQUEST_LIMIT, BotWorkError, BotWorkLimits, BotWorkState, BotWorks, DAY_MS,
    LimitReached, bot_work_path_beside, limit_reached, overdue,
};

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

    /// The store as an app that has just started has it.
    fn store(&self) -> BotWorks {
        BotWorks::open(Some(&bot_work_path_beside(&self.session)))
    }
}

const REPO: &str = "/home/u/work/app";
const OTHER: &str = "/home/u/work/notes";

fn limits() -> BotWorkLimits {
    BotWorkLimits {
        max_running: 1,
        max_per_day: 3,
        max_minutes: 120,
        max_open_pull_requests: 2,
    }
}

#[test]
fn a_request_is_kept_with_its_bot_repository_text_and_issue() {
    let place = Place::new();
    let work = place
        .store()
        .ask(
            "keeper",
            Path::new(REPO),
            "README の誤字を直す",
            Some(7),
            true,
        )
        .unwrap();
    assert_eq!(work.state, BotWorkState::Approval);

    let works = place.store().works().unwrap();
    assert_eq!(works.len(), 1);
    let kept = &works[0];
    assert_eq!(kept.id, work.id);
    assert_eq!(kept.bot, "keeper");
    assert_eq!(kept.repository, Path::new(REPO));
    assert_eq!(kept.request, "README の誤字を直す");
    assert_eq!(kept.issue, Some(7));
    assert!(kept.asked_at_ms > 0);
    assert_eq!(kept.branch, None, "nothing is made before it starts");
}

#[test]
fn a_request_without_approval_waits_to_start() {
    let place = Place::new();
    let work = place
        .store()
        .ask("keeper", Path::new(REPO), "直す", None, false)
        .unwrap();
    assert_eq!(work.state, BotWorkState::Queued);
}

#[test]
fn an_empty_or_long_request_is_refused() {
    let place = Place::new();
    let store = place.store();
    assert_eq!(
        store.ask("keeper", Path::new(REPO), "  \n", None, false),
        Err(BotWorkError::NoRequest)
    );
    let long = "a".repeat(BOT_WORK_REQUEST_LIMIT + 1);
    assert_eq!(
        store.ask("keeper", Path::new(REPO), &long, None, false),
        Err(BotWorkError::TooLong)
    );
    assert!(store.works().unwrap().is_empty());
}

#[test]
fn approval_queues_the_work_and_declining_cancels_it_with_news_for_the_bot() {
    let place = Place::new();
    let store = place.store();
    let a = store
        .ask("keeper", Path::new(REPO), "a", None, true)
        .unwrap();
    let b = store
        .ask("keeper", Path::new(REPO), "b", None, true)
        .unwrap();
    assert_eq!(store.approve(a.id).unwrap().state, BotWorkState::Queued);
    let declined = store.decline(b.id).unwrap();
    assert_eq!(declined.state, BotWorkState::Cancelled);
    assert!(declined.untold.is_some(), "the bot is to be told");
    assert_eq!(
        store.approve(b.id),
        Err(BotWorkError::NotWaiting(b.id)),
        "a cancelled work is not started"
    );
    let untold = store.untold("keeper").unwrap();
    assert_eq!(untold.iter().map(|w| w.id).collect::<Vec<_>>(), [b.id]);
    store.told(&[b.id]).unwrap();
    assert!(store.untold("keeper").unwrap().is_empty());
}

#[test]
fn a_started_work_runs_and_a_report_ends_it_with_news_for_the_bot() {
    let place = Place::new();
    let store = place.store();
    let work = store
        .ask("keeper", Path::new(REPO), "a", None, false)
        .unwrap();
    store.start(work.id).unwrap();
    let running = store.running(work.id, 4, "bot-work-1", 9).unwrap();
    assert_eq!(running.state, BotWorkState::Running);
    assert_eq!(running.task, Some(4));
    assert_eq!(running.branch.as_deref(), Some("bot-work-1"));

    let reported = store
        .reported(9, Some(ReportStatus::Pass), "PR #3 を作りました")
        .unwrap()
        .unwrap();
    assert_eq!(reported.state, BotWorkState::Reported);
    let news = reported.untold.unwrap();
    assert!(news.contains("PR #3 を作りました"), "{news}");
    assert!(
        store.reported(10, None, "x").unwrap().is_none(),
        "another worker"
    );
}

#[test]
fn a_failed_or_blocked_report_fails_the_work_and_nothing_starts_it_again() {
    for status in [ReportStatus::Issues, ReportStatus::Blocked] {
        let place = Place::new();
        let store = place.store();
        let work = store
            .ask("keeper", Path::new(REPO), "a", None, false)
            .unwrap();
        store.start(work.id).unwrap();
        store.running(work.id, 1, "b", 1).unwrap();
        let failed = store
            .reported(1, Some(status), "進めません")
            .unwrap()
            .unwrap();
        assert_eq!(failed.state, BotWorkState::Failed, "{status:?}");
        assert!(failed.untold.unwrap().contains("進めません"));
        assert_eq!(store.start(work.id), Err(BotWorkError::NotWaiting(work.id)));
    }
}

#[test]
fn a_worker_that_ends_without_a_report_fails_its_work() {
    let place = Place::new();
    let store = place.store();
    let work = store
        .ask("keeper", Path::new(REPO), "a", None, false)
        .unwrap();
    store.start(work.id).unwrap();
    store.running(work.id, 1, "b", 5).unwrap();
    let failed = store.worker_ended(5).unwrap().unwrap();
    assert_eq!(failed.state, BotWorkState::Failed);
    assert!(failed.untold.is_some());

    // One that has reported is left as it is.
    let other = store
        .ask("keeper", Path::new(REPO), "b", None, false)
        .unwrap();
    store.start(other.id).unwrap();
    store.running(other.id, 2, "c", 6).unwrap();
    store.reported(6, None, "done").unwrap();
    assert!(store.worker_ended(6).unwrap().is_none());
}

#[test]
fn stopping_cancels_every_open_work_and_refuses_new_ones_until_resumed() {
    let place = Place::new();
    let store = place.store();
    let a = store
        .ask("keeper", Path::new(REPO), "a", None, true)
        .unwrap();
    let b = store
        .ask("keeper", Path::new(REPO), "b", None, false)
        .unwrap();
    store.start(b.id).unwrap();
    store.running(b.id, 1, "x", 3).unwrap();

    let stopped = store.stop_all().unwrap();
    assert_eq!(
        stopped.iter().map(|w| w.id).collect::<Vec<_>>(),
        [a.id, b.id]
    );
    assert!(place.store().is_stopped().unwrap(), "kept in the file");
    for work in place.store().works().unwrap() {
        assert_eq!(work.state, BotWorkState::Cancelled);
        assert!(work.untold.is_some());
    }
    assert_eq!(
        store.ask("keeper", Path::new(REPO), "c", None, false),
        Err(BotWorkError::Stopped)
    );
    store.resume().unwrap();
    assert!(!store.is_stopped().unwrap());
    store
        .ask("keeper", Path::new(REPO), "c", None, false)
        .unwrap();
}

#[test]
fn work_that_was_starting_or_running_when_the_app_closed_is_interrupted_and_not_started_again() {
    let place = Place::new();
    let store = place.store();
    let a = store
        .ask("keeper", Path::new(REPO), "a", None, false)
        .unwrap();
    let b = store
        .ask("keeper", Path::new(REPO), "b", None, false)
        .unwrap();
    let c = store
        .ask("keeper", Path::new(REPO), "c", None, false)
        .unwrap();
    store.start(a.id).unwrap();
    store.running(a.id, 1, "x", 1).unwrap();
    store.start(b.id).unwrap();

    let interrupted = place.store().interrupt().unwrap();
    assert_eq!(
        interrupted.iter().map(|w| w.id).collect::<Vec<_>>(),
        [a.id, b.id]
    );
    let works = place.store().works().unwrap();
    assert_eq!(works[0].state, BotWorkState::Interrupted);
    assert_eq!(works[1].state, BotWorkState::Interrupted);
    assert_eq!(works[2].state, BotWorkState::Queued, "{}", c.id);
    assert!(works[0].untold.is_some());
    assert_eq!(store.start(a.id), Err(BotWorkError::NotWaiting(a.id)));

    // The user has seen it.
    store.acknowledge(a.id).unwrap();
    assert!(place.store().works().unwrap()[0].acknowledged);
}

#[test]
fn one_running_work_holds_back_the_next() {
    let place = Place::new();
    let store = place.store();
    let a = store
        .ask("keeper", Path::new(REPO), "a", None, false)
        .unwrap();
    store
        .ask("other", Path::new(OTHER), "b", None, false)
        .unwrap();
    let works = store.works().unwrap();
    assert_eq!(
        limit_reached(&works, Path::new(OTHER), 0, &limits(), now()),
        None
    );
    store.start(a.id).unwrap();
    let works = store.works().unwrap();
    assert_eq!(
        limit_reached(&works, Path::new(OTHER), 0, &limits(), now()),
        Some(LimitReached::Running(1)),
        "one at a time across the repositories"
    );
    let two = BotWorkLimits {
        max_running: 2,
        ..limits()
    };
    assert_eq!(
        limit_reached(&works, Path::new(OTHER), 0, &two, now()),
        None
    );
}

#[test]
fn three_works_started_in_a_day_hold_back_a_fourth_of_the_repository() {
    let place = Place::new();
    let store = place.store();
    for (n, worker) in (0..3).zip(1..) {
        let work = store
            .ask("keeper", Path::new(REPO), &format!("w{n}"), None, false)
            .unwrap();
        store.start(work.id).unwrap();
        store.running(work.id, n, &format!("b{n}"), worker).unwrap();
        store.reported(worker, None, "done").unwrap();
    }
    let works = store.works().unwrap();
    assert_eq!(
        limit_reached(&works, Path::new(REPO), 0, &limits(), now()),
        Some(LimitReached::PerDay(3))
    );
    assert_eq!(
        limit_reached(&works, Path::new(OTHER), 0, &limits(), now()),
        None,
        "each repository has its own"
    );
    assert_eq!(
        limit_reached(&works, Path::new(REPO), 0, &limits(), now() + DAY_MS + 1),
        None,
        "a day later"
    );
}

#[test]
fn two_open_pull_requests_hold_back_the_next_work_of_the_repository() {
    let works = Vec::new();
    assert_eq!(
        limit_reached(&works, Path::new(REPO), 1, &limits(), now()),
        None
    );
    assert_eq!(
        limit_reached(&works, Path::new(REPO), 2, &limits(), now()),
        Some(LimitReached::OpenPullRequests(2))
    );
}

#[test]
fn each_limit_says_why_in_japanese() {
    for reached in [
        LimitReached::Running(1),
        LimitReached::PerDay(3),
        LimitReached::OpenPullRequests(2),
        LimitReached::Minutes(120),
    ] {
        let text = reached.to_string();
        assert!(
            text.chars()
                .any(|ch| ('\u{3040}'..='\u{30ff}').contains(&ch)),
            "{text}"
        );
    }
}

#[test]
fn a_work_running_over_its_time_is_overdue() {
    let place = Place::new();
    let store = place.store();
    let work = store
        .ask("keeper", Path::new(REPO), "a", None, false)
        .unwrap();
    store.start(work.id).unwrap();
    store.running(work.id, 1, "x", 1).unwrap();
    let works = store.works().unwrap();
    let started = works[0].started_at_ms.unwrap();
    let two_hours = 120 * 60 * 1000;
    assert!(overdue(&works, &limits(), started + two_hours).is_empty());
    assert_eq!(
        overdue(&works, &limits(), started + two_hours + 1),
        [work.id]
    );

    let failed = store
        .fail(work.id, &LimitReached::Minutes(120).to_string())
        .unwrap();
    assert_eq!(failed.state, BotWorkState::Failed);
    assert!(failed.untold.unwrap().contains("120"));
}

#[test]
fn a_held_work_keeps_why_until_it_starts() {
    let place = Place::new();
    let store = place.store();
    let work = store
        .ask("keeper", Path::new(REPO), "a", None, false)
        .unwrap();
    store
        .hold(work.id, &LimitReached::Running(1).to_string())
        .unwrap();
    let held = &store.works().unwrap()[0];
    assert_eq!(held.state, BotWorkState::Queued);
    assert!(held.reason.is_some());
    store.start(work.id).unwrap();
    assert_eq!(store.works().unwrap()[0].reason, None);
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

#[test]
fn stopping_a_bot_interrupts_its_running_work_alone_and_leaves_the_rest_waiting() {
    let place = Place::new();
    let store = place.store();
    let running = store
        .ask("keeper", Path::new(REPO), "a", None, false)
        .unwrap();
    let queued = store
        .ask("keeper", Path::new(REPO), "b", None, false)
        .unwrap();
    let approval = store
        .ask("keeper", Path::new(REPO), "c", None, true)
        .unwrap();
    let other = store
        .ask("other", Path::new(OTHER), "d", None, false)
        .unwrap();
    store.start(running.id).unwrap();
    store.running(running.id, 1, "x", 1).unwrap();
    store.start(other.id).unwrap();

    let interrupted = store.interrupt_bot("keeper").unwrap();
    assert_eq!(
        interrupted.iter().map(|w| w.id).collect::<Vec<_>>(),
        [running.id]
    );
    let works = place.store().works().unwrap();
    assert_eq!(works[0].state, BotWorkState::Interrupted);
    assert!(works[0].untold.as_deref().unwrap().contains("止め"));
    assert_eq!(works[1].state, BotWorkState::Queued, "{}", queued.id);
    assert_eq!(works[2].state, BotWorkState::Approval, "{}", approval.id);
    assert_eq!(works[3].state, BotWorkState::Starting);
    assert!(!store.is_stopped().unwrap(), "all work is not stopped");
}
