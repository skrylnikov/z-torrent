use crate::{Result, Transfer};
use anyhow::ensure;

unsafe extern "C" {
    fn rtcInitLogger(level: i32, callback: Option<extern "C" fn(i32, *const libc::c_char)>);
    fn zt_io_rtc(initiator: i32) -> u64;
    fn zt_io_local(h: u64, buf: *mut u8, n: usize) -> i32;
    fn zt_io_remote(h: u64, buf: *const u8, n: usize, offer: i32) -> i32;
    fn zt_io_ready(h: u64) -> i32;
    fn zt_io_send(h: u64, data: *const u8, n: usize) -> i32;
    fn zt_io_read(h: u64, data: *mut u8, n: usize) -> i32;
    fn zt_io_close(h: u64);
}

struct Peer(u64);
impl Drop for Peer {
    fn drop(&mut self) {
        unsafe { zt_io_close(self.0) }
    }
}

pub fn run(t: &Transfer) -> Result<()> {
    // Each handle has one owner and remains alive until both workers exit.
    unsafe {
        let tx = Peer(zt_io_rtc(1));
        let rx = Peer(zt_io_rtc(0));
        ensure!(tx.0 != 0 && rx.0 != 0, "libdatachannel initialization");
        let mut buf = vec![0u8; 65536];
        for (src, dst, offer) in [(&tx, &rx, 1), (&rx, &tx, 0)] {
            let n = zt_io_local(src.0, buf.as_mut_ptr(), buf.len());
            ensure!(
                n > 0 && zt_io_remote(dst.0, buf.as_ptr(), n as usize, offer) == 0,
                "SDP"
            );
        }
        ensure!(zt_io_ready(tx.0) == 0 && zt_io_ready(rx.0) == 0, "open");
        std::thread::scope(|s| -> Result<()> {
            let sender = s.spawn(|| -> Result<()> {
                for msg in t.data.chunks(t.frame) {
                    ensure!(zt_io_send(tx.0, msg.as_ptr(), msg.len()) == 0, "send");
                }
                Ok(())
            });
            let mut check = t.checker();
            for msg in t.data.chunks(t.frame) {
                ensure!(zt_io_read(rx.0, buf.as_mut_ptr(), msg.len()) == 1, "read");
                check.accept(&buf[..msg.len()])?;
            }
            sender.join().unwrap()
        })
    }
}

pub fn browser(t: &Transfer, offer: String) -> Result<()> {
    use base64::{Engine, prelude::BASE64_STANDARD};
    unsafe {
        if std::env::var_os("ZT_RTC_DEBUG").is_some() {
            extern "C" fn log(_: i32, line: *const libc::c_char) {
                if !line.is_null() {
                    eprintln!(
                        "{}",
                        unsafe { std::ffi::CStr::from_ptr(line) }.to_string_lossy()
                    );
                }
            }
            rtcInitLogger(5, Some(log));
        }
        let peer = Peer(zt_io_rtc(0));
        ensure!(
            peer.0 != 0 && zt_io_remote(peer.0, offer.as_ptr(), offer.len(), 1) == 0,
            "remote"
        );
        let mut buf = vec![0u8; 65536];
        let n = zt_io_local(peer.0, buf.as_mut_ptr(), buf.len());
        ensure!(n > 0, "answer");
        println!("{}", BASE64_STANDARD.encode(&buf[..n as usize]));
        ensure!(zt_io_ready(peer.0) == 0, "open");
        let mut check = t.checker();
        if t.wait_ack {
            for msg in t.data.chunks(t.frame) {
                ensure!(zt_io_send(peer.0, msg.as_ptr(), msg.len()) == 0, "send");
            }
            ensure!(zt_io_read(peer.0, buf.as_mut_ptr(), 1) == 1, "ack");
            check.accept(&buf[..1])?;
        } else {
            for msg in t.data.chunks(t.frame) {
                let rc = zt_io_read(peer.0, buf.as_mut_ptr(), msg.len());
                ensure!(rc == 1, "read {rc} after {} bytes", check.pos);
                check.accept(&buf[..msg.len()])?;
            }
        }
        Ok(())
    }
}
