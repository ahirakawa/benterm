//! The reports of the workers the app starts: kept beside the session
//! file with the worker, its request, the status, the text and the time,
//! still there after a restart, and as limited as an inbox is.

use std::path::PathBuf;

use benterm_report::ReportStatus;
use benterm_task::{
    WORKER_REPORT_LIMIT, WORKER_REPORTS_LIMIT, WorkerReportError, WorkerReports,
    worker_reports_path_beside,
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
    fn store(&self) -> WorkerReports {
        WorkerReports::open(Some(&worker_reports_path_beside(&self.session)))
    }
}

#[test]
fn a_report_is_kept_with_its_worker_request_status_text_and_time() {
    let place = Place::new();
    let store = place.store();
    let id = store.start("w1", "fix the typo in README").unwrap();
    store
        .report(id, Some(ReportStatus::Pass), "PR #9 is open")
        .unwrap();

    let workers = store.workers().unwrap();
    assert_eq!(workers.len(), 1);
    let worker = &workers[0];
    assert_eq!(worker.id, id);
    assert_eq!(worker.name, "w1");
    assert_eq!(worker.request, "fix the typo in README");
    assert_eq!(worker.reports.len(), 1);
    let report = &worker.reports[0];
    assert_eq!(report.status, Some(ReportStatus::Pass));
    assert_eq!(report.text, "PR #9 is open");
    assert!(report.at_ms >= worker.started_at_ms);
    assert!(report.at_ms > 0);
}

#[test]
fn the_reports_are_still_there_after_a_restart() {
    let place = Place::new();
    let id = {
        let store = place.store();
        let id = store.start("w1", "the request").unwrap();
        store
            .report(id, Some(ReportStatus::Blocked), "cannot build")
            .unwrap();
        store.report(id, None, "a note without a status").unwrap();
        id
    };

    let after = place.store().workers().unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].id, id);
    assert_eq!(after[0].request, "the request");
    let texts: Vec<_> = after[0].reports.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, ["cannot build", "a note without a status"]);
    assert_eq!(after[0].reports[0].status, Some(ReportStatus::Blocked));
    assert_eq!(after[0].reports[1].status, None);
}

#[test]
fn a_worker_started_later_gets_another_number_after_a_restart() {
    let place = Place::new();
    let first = place.store().start("w1", "one").unwrap();
    let second = place.store().start("w1", "two").unwrap();
    assert_ne!(first, second);
    let workers = place.store().workers().unwrap();
    assert_eq!(workers.len(), 2);
}

#[test]
fn a_worker_that_ends_without_a_report_is_recorded_so() {
    let place = Place::new();
    let store = place.store();
    let silent = store.start("silent", "do it").unwrap();
    let reported = store.start("reported", "do it").unwrap();
    store
        .report(reported, Some(ReportStatus::Pass), "done")
        .unwrap();
    store.end(silent).unwrap();
    store.end(reported).unwrap();
    // Ending again changes nothing.
    store.end(silent).unwrap();

    let workers = place.store().workers().unwrap();
    let ended = |name: &str| {
        let worker = workers.iter().find(|w| w.name == name).unwrap();
        worker.ended.clone().expect("the end is recorded")
    };
    assert!(ended("silent").without_report);
    assert!(!ended("reported").without_report);
}

#[test]
fn a_report_after_the_end_is_refused() {
    let place = Place::new();
    let store = place.store();
    let id = store.start("w1", "do it").unwrap();
    store.end(id).unwrap();
    assert_eq!(
        store.report(id, None, "late"),
        Err(WorkerReportError::Ended(id))
    );
    assert_eq!(
        store.report(id + 100, None, "nobody"),
        Err(WorkerReportError::NoWorker(id + 100))
    );
}

#[test]
fn a_report_longer_than_an_inbox_takes_is_refused() {
    let place = Place::new();
    let store = place.store();
    let id = store.start("w1", "do it").unwrap();
    let longest = "x".repeat(WORKER_REPORT_LIMIT);
    store.report(id, None, &longest).unwrap();
    let longer = "x".repeat(WORKER_REPORT_LIMIT + 1);
    assert_eq!(
        store.report(id, None, &longer),
        Err(WorkerReportError::TooLong)
    );
    assert_eq!(place.store().workers().unwrap()[0].reports.len(), 1);
}

#[test]
fn a_worker_keeps_no_more_reports_than_an_inbox_holds() {
    let place = Place::new();
    let store = place.store();
    let id = store.start("w1", "do it").unwrap();
    for n in 0..WORKER_REPORTS_LIMIT {
        store.report(id, None, &format!("report {n}")).unwrap();
    }
    assert_eq!(
        store.report(id, None, "one more"),
        Err(WorkerReportError::TooMany)
    );
    let kept = &place.store().workers().unwrap()[0].reports;
    assert_eq!(kept.len(), WORKER_REPORTS_LIMIT);
    assert_eq!(
        kept.last().unwrap().text,
        format!("report {}", WORKER_REPORTS_LIMIT - 1)
    );
    // Another worker has its own reports.
    let other = store.start("w2", "do it").unwrap();
    store.report(other, None, "first").unwrap();
}

#[test]
fn without_a_session_file_the_reports_are_kept_in_the_store() {
    let store = WorkerReports::open(None);
    let id = store.start("w1", "do it").unwrap();
    store.report(id, None, "done").unwrap();
    assert_eq!(store.workers().unwrap()[0].reports.len(), 1);
}

#[test]
fn the_file_is_the_users_alone() {
    use std::os::unix::fs::PermissionsExt;
    let place = Place::new();
    place.store().start("w1", "do it").unwrap();
    let path = worker_reports_path_beside(&place.session);
    let mode = std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}
