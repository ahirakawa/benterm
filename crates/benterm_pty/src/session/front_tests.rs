//! The program in front right after the start, before the child has
//! made the terminal its own. These look at the terminal's foreground
//! group, which only the crate can.

use super::*;

#[test]
fn a_child_that_has_not_taken_its_terminal_yet_is_in_front() {
    // Right after the start the child may not have made the terminal
    // its own yet. Nothing else can be in front then. The child takes
    // the terminal and then runs its program, and while it does, what it
    // runs may not tell its arguments; so only a reading made with no
    // foreground group before and after it counts, which a busy machine
    // only makes more of.
    let mut before_its_own = 0;
    for _ in 0..20 {
        let (session, _events) =
            PtySession::spawn(PtyConfig::command("/bin/sleep", ["100"])).unwrap();
        let master = session.master.as_raw_fd();
        let before = sys::foreground_group(master);
        let front = session.foreground_process();
        let after = sys::foreground_group(master);
        if before.is_none() && after.is_none() {
            before_its_own += 1;
            let front = front.expect("the child is in front");
            assert_eq!(front.pid, session.pid());
        }
    }
    assert!(
        before_its_own > 0,
        "no child was seen before it took its terminal"
    );
}
