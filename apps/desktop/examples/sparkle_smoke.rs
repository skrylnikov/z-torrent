#[cfg(target_os = "macos")]
#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}
#[cfg(target_os = "macos")]
#[path = "../src/updates.rs"]
mod updates;

#[cfg(target_os = "macos")]
fn main() {
    use objc2::{class, msg_send, runtime::AnyObject};
    unsafe {
        let _: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
    }
    assert!(updates::available());
    let _ = updates::check as fn();
}
#[cfg(not(target_os = "macos"))]
fn main() {}
