//! Direct C ABI shared with the Blood engine.
use super::*;

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_inspect(src: *const u8, n: usize, out: *mut u8, len: usize) -> u64 {
    if len != 20 || out.is_null() {
        return 0;
    }
    catch_unwind(|| {
        let meta = Meta::parse(unsafe { bytes(src, n) }.ok()?)?;
        unsafe { out.copy_from_nonoverlapping(meta.swarm.as_ptr(), 20) };
        Some(meta.size as u64)
    })
    .ok()
    .flatten()
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_download(
    h: u64,
    src: *const u8,
    n: usize,
    id: *const u8,
    k: usize,
    data: *mut u8,
    len: usize,
) -> i32 {
    run(|| {
        let m = Meta::parse(unsafe { bytes(src, n) }?).ok_or(INVALID)?;
        if h == 0 || k != 20 || len != m.size || data.is_null() {
            return Err(INVALID);
        }
        wire::download(h, &m, unsafe { bytes(id, k) }?, unsafe {
            std::slice::from_raw_parts_mut(data, len)
        })
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_seed(
    h: u64,
    src: *const u8,
    n: usize,
    id: *const u8,
    k: usize,
    data: *const u8,
    len: usize,
) -> i32 {
    run(|| {
        let m = Meta::parse(unsafe { bytes(src, n) }?).ok_or(INVALID)?;
        if h == 0 || k != 20 || len != m.size {
            return Err(INVALID);
        }
        let id = unsafe { bytes(id, k) }?;
        let data = unsafe { bytes(data, len) }?;
        wire::verify(&m, data)?;
        wire::serve(h, &m, id, data)
    })
}

macro_rules! tracker_entry {
    ($name:ident, $initiate:expr) => {
        #[unsafe(no_mangle)]
        unsafe extern "C" fn $name(
            url: *const u8,
            u: usize,
            src: *const u8,
            n: usize,
            id: *const u8,
            k: usize,
            seed: i32,
        ) -> u64 {
            if k != 20 {
                return 0;
            }
            catch_unwind(|| {
                let m = Meta::parse(unsafe { bytes(src, n) }.ok()?)?;
                tracker::join(
                    unsafe { bytes(url, u) }.ok()?,
                    &m,
                    unsafe { bytes(id, k) }.ok()?,
                    seed != 0,
                    $initiate,
                )
            })
            .ok()
            .flatten()
            .unwrap_or(0)
        }
    };
}
tracker_entry!(zt_tracker_connect, true);
tracker_entry!(zt_tracker_accept, false);

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_tcp_connect(ip: *const u8, n: usize, port: u16) -> u64 {
    if ip.is_null() {
        return 0;
    }
    unsafe { io::zt_io_tcp(ip, n, port, 0) }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn zt_tcp_listen(ip: *const u8, n: usize, port: u16) -> u64 {
    if ip.is_null() {
        return 0;
    }
    unsafe { io::zt_io_tcp(ip, n, port, 1) }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn zt_tcp_port(h: u64) -> u16 {
    unsafe { io::zt_io_port(h) }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn zt_tcp_accept(h: u64) -> u64 {
    unsafe { io::zt_io_accept(h) }
}
#[unsafe(no_mangle)]
extern "C" fn zt_rtc_create(initiator: i32) -> u64 {
    unsafe { io::zt_io_rtc(initiator) }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn zt_rtc_local(h: u64, out: *mut u8, n: usize) -> i32 {
    if out.is_null() {
        return INVALID;
    }
    unsafe { io::zt_io_local(h, out, n) }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn zt_rtc_remote(h: u64, sdp: *const u8, n: usize, offer: i32) -> i32 {
    if sdp.is_null() {
        return INVALID;
    }
    unsafe { io::zt_io_remote(h, sdp, n, offer) }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn zt_close(h: u64) {
    unsafe { io::zt_io_close(h) }
}
