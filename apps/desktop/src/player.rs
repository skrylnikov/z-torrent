//! Playback views belong to the main AppKit window.
#[path = "hls.rs"]
mod hls;
use objc2::{
    msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyClass, AnyObject},
};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSView};
use objc2_foundation::{NSArray, NSString, NSURL};
use std::{io, time::Instant};

#[link(name = "AVKit", kind = "framework")]
unsafe extern "C" {}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}

pub struct Video {
    pub package: String,
    pub title: String,
    pub source: String,
    view: Retained<NSView>,
    bridge: Option<hls::Bridge>,
    mime: String,
    pub state: State,
    pub session: std::sync::Arc<()>,
    waiting: Instant,
    last_position: f64,
    last_progress: Instant,
    resume: Option<f64>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Ready,
    Paused,
    Buffering(u64),
    Seeking(usize, u64),
    Failed,
}

impl Video {
    fn player(&self) -> Retained<AnyObject> {
        // SAFETY: the view retains the player until Drop on the AppKit thread.
        unsafe { msg_send![&*self.view, player] }
    }

    pub fn poll(&mut self) -> State {
        let player = self.player();
        // SAFETY: AVPlayer and its current item are only accessed on the AppKit thread.
        unsafe {
            let item: Option<Retained<AnyObject>> = msg_send![&*player, currentItem];
            let Some(item) = item else {
                return State::Failed;
            };
            let status: isize = msg_send![&*item, status];
            if status == 2 {
                return State::Failed;
            }
            if status == 1
                && let Some(target) = self.resume.take()
            {
                let _: () = msg_send![&*player,seekToTime:CMTime::with_seconds(target,600)];
                let _: () = msg_send![&*player, play];
            }
            let control: isize = msg_send![&*player, timeControlStatus];
            let at: CMTime = msg_send![&*player, currentTime];
            let position = at.seconds();
            if control != 2 || position != self.last_position {
                self.last_progress = Instant::now();
            }
            if position.is_finite() {
                self.last_position = position;
            }
            if let Some(target) = self.bridge.as_ref().and_then(hls::Bridge::pending_seek) {
                if !matches!(self.state, State::Seeking(t, _) if t == target) {
                    self.waiting = Instant::now();
                }
                return State::Seeking(target, self.waiting.elapsed().as_secs());
            }
            // AVPlayer can report playing while its clock is stalled after a seek.
            if status == 0 || control == 1 || self.last_progress.elapsed().as_secs() >= 1 {
                if !matches!(self.state, State::Buffering(_) | State::Seeking(_, _)) {
                    self.waiting = Instant::now();
                }
                State::Buffering(self.waiting.elapsed().as_secs())
            } else if control == 0 {
                State::Paused
            } else {
                State::Ready
            }
        }
    }

    pub fn retry(&mut self) -> io::Result<()> {
        let bridge = hls::Bridge::for_media(&self.source, &self.mime)?;
        let source = bridge
            .as_ref()
            .map_or(self.source.as_str(), |b| b.url.as_str());
        let url = NSURL::URLWithString(&NSString::from_str(source))
            .ok_or_else(|| io::Error::other("Invalid stream URL"))?;
        let player = self.player();
        // SAFETY: replace the failed item on its owning AppKit thread.
        unsafe {
            let item: Retained<AnyObject> =
                msg_send![objc2::class!(AVPlayerItem), playerItemWithURL:&*url];
            if bridge.is_some() {
                let _: () = msg_send![&*item, setPreferredForwardBufferDuration:12.0f64];
            }
            let _: () = msg_send![&*player, replaceCurrentItemWithPlayerItem:&*item];
            let _: () = msg_send![&*player, play];
        }
        self.bridge = bridge;
        self.resume = match self.state {
            State::Seeking(target, _) => Some(target as f64),
            _ => self
                .resume
                .or_else(|| (self.last_position > 0.).then_some(self.last_position)),
        };
        self.waiting = Instant::now();
        self.state = State::Buffering(0);
        Ok(())
    }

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
        mime: &str,
    ) -> io::Result<Self> {
        let original = url.to_owned();
        let bridge = hls::Bridge::for_media(url, mime)?;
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
            if bridge.is_some() {
                let item: Retained<AnyObject> = msg_send![&*player, currentItem];
                let _: () = msg_send![&*item, setPreferredForwardBufferDuration:12.0f64];
            }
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
                bridge,
                mime: mime.into(),
                state: State::Buffering(0),
                session: Default::default(),
                waiting: Instant::now(),
                last_progress: Instant::now(),
                last_position: 0.,
                resume: None,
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
