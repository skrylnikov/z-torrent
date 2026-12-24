#[cfg(target_os = "macos")]
use objc2::{
    msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyClass, AnyObject},
};

#[cfg(target_os = "macos")]
thread_local! {
    static CONTROLLER: Option<Retained<AnyObject>> = controller();
}

#[cfg(target_os = "macos")]
fn controller() -> Option<Retained<AnyObject>> {
    use objc2_foundation::{NSBundle, NSString};
    let app = NSBundle::mainBundle();
    app.objectForInfoDictionaryKey(&NSString::from_str("SUPublicEDKey"))?;
    app.objectForInfoDictionaryKey(&NSString::from_str("SUFeedURL"))?;
    let path = NSString::from_str(&format!(
        "{}/Sparkle.framework",
        app.privateFrameworksPath()?
    ));
    let framework = NSBundle::bundleWithPath(&path)?;
    // Called on GPUI's main thread. Only load the framework inside the signed app.
    unsafe {
        if !framework.load() {
            return None;
        }
        let class = AnyClass::get(c"SPUStandardUpdaterController")?;
        let instance: Allocated<AnyObject> = msg_send![class, alloc];
        let nil = std::ptr::null_mut::<AnyObject>();
        msg_send![instance, initWithStartingUpdater: true, updaterDelegate: nil, userDriverDelegate: nil]
    }
}

pub fn available() -> bool {
    #[cfg(target_os = "macos")]
    return CONTROLLER.with(Option::is_some);
    #[cfg(not(target_os = "macos"))]
    false
}

pub fn check() {
    #[cfg(target_os = "macos")]
    CONTROLLER.with(|controller| {
        if let Some(controller) = controller {
            unsafe {
                let _: () =
                    msg_send![controller, checkForUpdates: std::ptr::null_mut::<AnyObject>()];
            }
        }
    });
}
