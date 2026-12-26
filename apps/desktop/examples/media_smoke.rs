#[cfg(target_os = "macos")]
#[path = "../src/player.rs"]
mod player;

#[cfg(target_os = "macos")]
fn main() {
    use objc2::MainThreadOnly;
    use objc2::{class, msg_send, runtime::AnyObject};
    use objc2_app_kit::{NSBackingStoreType, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{MainThreadMarker, NSDate, NSPoint, NSRect, NSRunLoop, NSSize};
    let url = std::env::var("ZT_TEST_STREAM").unwrap();
    assert!(url.starts_with("http://127.0.0.1:"));
    // SAFETY: this standalone AppKit test runs on the main thread.
    unsafe {
        let _app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if std::env::var_os("ZT_TEST_AUDIO").is_some() {
            let sound = player::Sound::new(&url).unwrap();
            sound.volume(0.);
            sound.pause(false);
            for _ in 0..80 {
                NSRunLoop::currentRunLoop()
                    .runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.1));
                if let Some((at, total)) = sound.progress().unwrap()
                    && at > 0.1
                    && total > 1.0
                {
                    sound.pause(true);
                    sound.seek(1.0);
                    NSRunLoop::currentRunLoop()
                        .runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.5));
                    let position = sound.progress().unwrap().unwrap().0;
                    assert!((position - 1.).abs() < 0.3, "seek: {position}");
                    sound.pause(false);
                    NSRunLoop::currentRunLoop()
                        .runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.4));
                    assert!(sound.progress().unwrap().unwrap().0 > position);
                    println!("Inline playback, pause, seek and resume passed");
                    return;
                }
            }
            panic!("No progress on audio stream")
        }
        let window = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(MainThreadMarker::new().unwrap()),
            NSRect::new(NSPoint::new(0., 0.), NSSize::new(800., 510.)),
            NSWindowStyleMask::Titled | NSWindowStyleMask::Resizable,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setReleasedWhenClosed(false);
        let parent = window.contentView().unwrap();
        let mime = std::env::var("ZT_TEST_MIME").unwrap_or_else(|_| "video/mp4".into());
        let bridged = matches!(mime.as_str(), "video/x-msvideo" | "video/x-matroska");
        let mut video =
            player::Video::attach(&parent, "test".into(), "Movie".into(), &url, &mime).unwrap();
        assert_eq!(video.source, url);
        assert_eq!(video.package, "test");
        assert_eq!(video.title, "Movie");
        let view = parent.subviews().firstObject().unwrap();
        assert_eq!(view.frame().size.height, 450.);
        let player: objc2::rc::Retained<AnyObject> = msg_send![&*view, player];
        let _: () = msg_send![&*player,setVolume:0.0f32];
        window.makeKeyAndOrderFront(None);
        let session = std::sync::Arc::downgrade(&video.session);
        if std::env::var_os("ZT_TEST_RETRY").is_some() {
            video.retry().unwrap();
        }
        let expected = std::env::var("ZT_TEST_DURATION").map_or(20., |s| s.parse::<f64>().unwrap());
        let target = if expected > 60. {
            std::env::var("ZT_TEST_SEEK").map_or(expected / 2., |s| s.parse().unwrap())
        } else if bridged {
            12.
        } else {
            10.
        };
        let start = std::time::Instant::now();
        let mut seek_start = start;
        let mut sought = false;
        let mut observed_seek = false;
        for _ in 0..450 {
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.1));
            let state = video.poll();
            if let player::State::Seeking(t, _) = state {
                observed_seek |= (t as f64 - target).abs() <= 6.;
            }
            if state != video.state {
                println!(
                    "AVKit {state:?}, sought={sought}, elapsed={:?}",
                    start.elapsed()
                );
                video.state = state;
            }
            assert_ne!(video.state, player::State::Failed, "AVPlayerItem failed");
            let status: isize = msg_send![&*player, timeControlStatus];
            let at: objc2_core_media::CMTime = msg_send![&*player, currentTime];
            let ready: bool = msg_send![&*view, isReadyForDisplay];
            if status == 2 && ready && at.seconds() > if bridged { 6.5 } else { 0.2 } {
                if !sought {
                    seek_start = std::time::Instant::now();
                    if expected > 60. {
                        let _: () = msg_send![&*player, pause];
                        assert_eq!(video.poll(), player::State::Paused);
                    }
                    let _: () = msg_send![&*player,seekToTime:objc2_core_media::CMTime::with_seconds(target,600)];
                    if expected > 60. {
                        for _ in 0..15 {
                            NSRunLoop::currentRunLoop()
                                .runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.1));
                            video.state = video.poll();
                            if let player::State::Seeking(t, _) = video.state {
                                observed_seek |= (t as f64 - target).abs() <= 6.;
                                println!("Paused seek {:?}", video.state);
                                break;
                            }
                        }
                        let _: () = msg_send![&*player, play];
                    }
                    sought = true;
                } else if at.seconds() > target + 0.25 {
                    if expected > 60. && bridged {
                        assert!(observed_seek, "no segment wait observed");
                    }
                    assert_eq!(video.state, player::State::Ready);
                    assert!((video.duration().unwrap() - expected).abs() < 1.);
                    drop(video);
                    assert!(session.upgrade().is_none());
                    assert!(view.superview().is_none());
                    let rate: f32 = msg_send![&*player, rate];
                    assert_eq!(rate, 0.);
                    window.close();
                    println!(
                        "Embedded AVKit playback, seek and teardown passed in {:?}",
                        seek_start.elapsed()
                    );
                    return;
                }
            }
        }
        panic!("AVKit playback failed, sought={sought}");
    }
}
#[cfg(not(target_os = "macos"))]
fn main() {}
