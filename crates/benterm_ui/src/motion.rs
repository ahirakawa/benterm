//! Whether macOS is set to reduce motion, which the app follows as it
//! follows `[ui] motion = false`.

use objc2::msg_send;
use objc2::runtime::{AnyClass, AnyObject, Bool};

/// Whether "Reduce motion" is on in the accessibility settings of
/// macOS. Asked at each drawing, so that a change there is followed at
/// once. Without AppKit, as in some tests, it is off.
pub(crate) fn system_reduces_motion() -> bool {
    let Some(class) = AnyClass::get(c"NSWorkspace") else {
        return false;
    };
    unsafe {
        let workspace: *mut AnyObject = msg_send![class, sharedWorkspace];
        if workspace.is_null() {
            return false;
        }
        let reduces: Bool = msg_send![workspace, accessibilityDisplayShouldReduceMotion];
        reduces.as_bool()
    }
}
