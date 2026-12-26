//! Playback views belong to the main AppKit window.
#[path = "avi.rs"]
mod avi;
use objc2::{
    msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyClass, AnyObject},
};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSView};
use objc2_foundation::{NSArray, NSString, NSURL};
use std::io;

#[link(name = "AVKit", kind = "framework")]
unsafe extern "C" {}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}

pub struct Video {
    pub package: String,
    pub title: String,
    pub source: String,
    view: Retained<NSView>,
    _bridge: Option<avi::Bridge>,
}

impl Video {
    pub fn duration(&self) -> Option<f64> {
        // SAFETY: the AVPlayerView and its player are accessed on the AppKit thread.
        unsafe {
            let player: Option<Retained<AnyObject>> = msg_send![&*self.view, player];
            let item: Option<Retained<AnyObject>> = msg_send![&*player?, currentItem];
            let total: CMTime = msg_send![&*item?, duration];
            let seconds = total.seconds();
            (seconds.is_finite() && seconds > 0.).then_some(seconds)
        }
    }

    pub fn attach(
        parent: &NSView,
        package: String,
        title: String,
        url: &str,
        avi: bool,
    ) -> io::Result<Self> {
        let original = url.to_owned();
        let bridge = avi.then(|| avi::Bridge::new(url.to_owned())).transpose()?;
        let source = bridge.as_ref().map_or(url, |b| b.url.as_str());
        let url = NSURL::URLWithString(&NSString::from_str(source))
            .ok_or_else(|| io::Error::other("Invalid stream URL"))?;
        let mut frame = parent.bounds();
        frame.size.height = (frame.size.height - 60.).max(1.);
        if parent.isFlipped() {
            frame.origin.y += 60.;
        }
        // SAFETY: parent is the GPUI host on the main thread. The view retains its AVPlayer.
        unsafe {
            let instance: Allocated<NSView> = msg_send![objc2::class!(AVPlayerView), alloc];
            let view: Retained<NSView> = msg_send![instance,initWithFrame:frame];
            let player: Retained<AnyObject> =
                msg_send![objc2::class!(AVPlayer),playerWithURL:&*url];
            let _: () = msg_send![&*view,setPlayer:&*player];
            view.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewHeightSizable,
            );
            parent.addSubview(&view);
            let _: () = msg_send![&*player, play];
            Ok(Self {
                package,
                title,
                source: original,
                view,
                _bridge: bridge,
            })
        }
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        unsafe {
            let player: *mut AnyObject = msg_send![&*self.view, player];
            if !player.is_null() {
                let _: () = msg_send![player, pause];
                let _: () = msg_send![&*self.view,setPlayer:std::ptr::null_mut::<AnyObject>()];
            }
        }
        self.view.removeFromSuperview();
    }
}

use objc2_core_media::CMTime;

/// AVQueuePlayer removes its single item at EOF. The app owns the playlist.
pub struct Sound(Retained<AnyObject>);

impl Sound {
    pub fn new(url: &str) -> Option<Self> {
        let url = NSURL::URLWithString(&NSString::from_str(url))?;
        let class = AnyClass::get(c"AVPlayerItem")?;
        let queue = AnyClass::get(c"AVQueuePlayer")?;
        // SAFETY: all messages below target AVQueuePlayer and its own AVPlayerItem.
        unsafe {
            let item: Retained<AnyObject> = msg_send![class,playerItemWithURL:&*url];
            let items = NSArray::from_retained_slice(&[item]);
            let player: Retained<AnyObject> = msg_send![queue,queuePlayerWithItems:&*items];
            Some(Self(player))
        }
    }

    pub fn pause(&self, paused: bool) {
        unsafe {
            if paused {
                let _: () = msg_send![&*self.0, pause];
            } else {
                let _: () = msg_send![&*self.0, play];
            }
        }
    }
    pub fn volume(&self, value: f32) {
        unsafe {
            let _: () = msg_send![&*self.0,setVolume:value.clamp(0.,1.)];
        }
    }
    pub fn seek(&self, seconds: f64) {
        unsafe {
            let _: () = msg_send![&*self.0,seekToTime:CMTime::with_seconds(seconds,600)];
        }
    }
    pub fn progress(&self) -> Result<Option<(f64, f64)>, ()> {
        unsafe {
            let item: Option<Retained<AnyObject>> = msg_send![&*self.0, currentItem];
            let Some(item) = item else { return Ok(None) };
            let status: isize = msg_send![&*item, status];
            if status == 2 {
                return Err(());
            }
            let at: CMTime = msg_send![&*self.0, currentTime];
            let total: CMTime = msg_send![&*item, duration];
            Ok(Some((at.seconds().max(0.), total.seconds().max(0.))))
        }
    }
}
impl Drop for Sound {
    fn drop(&mut self) {
        self.pause(true);
    }
}
