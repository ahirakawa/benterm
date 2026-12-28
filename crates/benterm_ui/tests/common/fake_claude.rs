//! A made-up `claude` for the tests of the bots. It writes down its
//! environment and its arguments in the folder `args`, under the id of
//! its pane, waits until the test lets it go on, then writes down what it
//! is given to read.
//!
//! A test that tells the pane a hook before it lets the made-up claude
//! go on has the hook come while the made-up claude is the program in
//! front, as it is with a real one.
//!
//! It stays in front while `cat` reads. With `exec`, the window would
//! take `cat` coming to the front for the end of the agent, and forget
//! what the hooks told.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Writes the made-up claude at `path`. `before_reading` is shell code it
/// runs after it has written down its arguments.
pub fn fake_claude(path: &Path, args: &Path, before_reading: &str) {
    let text = format!(
        "#!/bin/sh\nf={}/$BENTERM_PANE_ID\nenv > $f.env\n\
         printf '%s\\0' \"$@\" > $f.part && mv $f.part $f\n{before_reading}\n\
         while [ ! -e $f.go ]; do sleep 0.01; done\ncat > $f.in\n",
        args.display()
    );
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Lets the made-up claude of `pane` go on to read. It has begun to read
/// once [`given`] exists.
pub fn let_go(args: &Path, pane: u64) {
    std::fs::write(args.join(format!("{pane}.go")), "").unwrap();
}

/// Where the made-up claude of `pane` writes down what it is given.
pub fn given(args: &Path, pane: u64) -> std::path::PathBuf {
    args.join(format!("{pane}.in"))
}
