//! The notifications a window keeps in memory after they went from the
//! corner.

use benterm_core::{KEPT_NOTIFICATIONS, NotificationLog};

#[test]
fn the_newest_come_first() {
    let mut log = NotificationLog::default();
    log.push(1, "a");
    log.push(2, "b");
    let shown: Vec<_> = log
        .newest_first()
        .map(|n| (n.at_ms, n.notification))
        .collect();
    assert_eq!(shown, [(2, "b"), (1, "a")]);
}

#[test]
fn a_hundred_are_kept_and_the_101st_pushes_out_the_oldest() {
    let mut log = NotificationLog::default();
    for n in 0..KEPT_NOTIFICATIONS as u64 {
        log.push(n, n);
    }
    assert_eq!(KEPT_NOTIFICATIONS, 100);
    assert_eq!(log.len(), 100);
    assert_eq!(log.newest_first().last().unwrap().notification, 0);

    log.push(100, 100);
    assert_eq!(log.len(), 100);
    assert_eq!(log.newest_first().next().unwrap().notification, 100);
    assert_eq!(log.newest_first().last().unwrap().notification, 1);
}
