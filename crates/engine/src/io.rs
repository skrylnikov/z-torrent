use crate::{IO, Result};

unsafe extern "C" {
    pub fn zt_io_tcp(ip: *const u8, n: usize, port: u16, listen: i32) -> u64;
    pub fn zt_io_port(h: u64) -> u16;
    pub fn zt_io_accept(h: u64) -> u64;
    pub fn zt_io_rtc(initiator: i32) -> u64;
    pub fn zt_io_ice_valid(urls: *const u8) -> i32;
    pub fn zt_io_rtc_async(initiator: i32, urls: *const u8, wake: i32) -> u64;
    pub fn zt_io_ws_async(url: *const u8, n: usize, wake: i32) -> u64;
    pub fn zt_io_ready(h: u64) -> i32;
    pub fn zt_io_candidate(h: u64, line: *const u8, n: usize) -> i32;
    pub fn zt_io_remote(h: u64, sdp: *const u8, n: usize, offer: i32) -> i32;
    pub fn zt_io_local(h: u64, sdp: *mut u8, n: usize) -> i32;
    pub fn zt_io_close(h: u64);
    pub fn zt_io_ws(url: *const u8, n: usize) -> u64;
    pub fn zt_io_ws_send(h: u64, data: *const u8, n: usize) -> i32;
    pub fn zt_io_ws_read(h: u64, data: *mut u8, n: usize) -> i32;
    pub fn zt_io_send(h: u64, data: *const u8, n: usize) -> i32;
    pub fn zt_io_send_some(h: u64, data: *const u8, n: usize) -> i32;
    fn zt_io_read(h: u64, data: *mut u8, n: usize) -> i32;
    pub fn zt_io_read_some(h: u64, data: *mut u8, n: usize) -> isize;
}

// Blocking helpers for the direct API.
pub fn send(h: u64, data: &[u8]) -> Result<()> {
    match unsafe { zt_io_send(h, data.as_ptr(), data.len()) } {
        0 => Ok(()),
        _ => Err(IO),
    }
}
pub fn read(h: u64, data: &mut [u8]) -> Result<bool> {
    match unsafe { zt_io_read(h, data.as_mut_ptr(), data.len()) } {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(IO),
    }
}

pub fn read_some(h: u64, data: &mut [u8]) -> Result<usize> {
    let n = unsafe { zt_io_read_some(h, data.as_mut_ptr(), data.len()) };
    usize::try_from(n).map_err(|_| IO)
}
