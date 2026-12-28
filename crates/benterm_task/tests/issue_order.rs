//! The order of the issues under a heading of the list: by priority,
//! then by how many issues wait for each, then the oldest first.

use benterm_task::{IssueRank, LocalIssuePriority};

fn rank(
    number: u64,
    priority: Option<LocalIssuePriority>,
    waiting: usize,
    created_at_ms: Option<u64>,
) -> IssueRank {
    IssueRank {
        priority,
        waiting,
        created_at_ms,
        number,
    }
}

fn sorted(mut ranks: Vec<IssueRank>) -> Vec<u64> {
    ranks.sort();
    ranks.into_iter().map(|rank| rank.number).collect()
}

#[test]
fn a_higher_priority_comes_first_and_none_last() {
    use LocalIssuePriority::{High, Low, Normal};
    let ranks = vec![
        rank(1, None, 0, Some(10)),
        rank(2, Some(Low), 0, Some(20)),
        rank(3, Some(Normal), 0, Some(30)),
        rank(4, Some(High), 0, Some(40)),
    ];
    assert_eq!(sorted(ranks), [4, 3, 2, 1]);
}

#[test]
fn within_a_priority_the_issue_most_wait_for_comes_first() {
    use LocalIssuePriority::{High, Normal};
    let ranks = vec![
        rank(1, Some(Normal), 3, Some(10)),
        rank(2, Some(High), 0, Some(20)),
        rank(3, Some(High), 2, Some(30)),
        rank(4, Some(High), 1, Some(5)),
    ];
    assert_eq!(sorted(ranks), [3, 4, 2, 1]);
}

#[test]
fn then_the_oldest_comes_first_and_an_issue_without_a_time_is_older() {
    use LocalIssuePriority::Normal;
    let ranks = vec![
        rank(1, Some(Normal), 0, Some(300)),
        rank(2, Some(Normal), 0, Some(100)),
        rank(5, Some(Normal), 0, None),
        rank(3, Some(Normal), 0, None),
        rank(4, Some(Normal), 0, Some(100)),
    ];
    // Without times the smaller number is the older; they are older
    // than every issue with a time, which were made after them.
    assert_eq!(sorted(ranks), [3, 5, 2, 4, 1]);
}
