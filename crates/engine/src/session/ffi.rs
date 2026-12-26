//! C session entry points, host callbacks and reply buffer ownership.
use super::{Backend, Client, Config, Reply};
use crate::{INVALID, IO, bytes};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

#[repr(C)]
#[derive(Default)]
struct Buffer {
    data: *mut u8,
    len: usize,
}

unsafe fn reply(out: *mut Buffer, f: impl FnOnce() -> Reply) -> i32 {
    if out.is_null() {
        return INVALID;
    }
    let (code, data) = match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(data)) => (0, data),
        Ok(Err((code, message))) => (code, message.into_bytes()),
        Err(_) => (IO, b"session operation panicked".to_vec()),
    };
    let mut buffer = Buffer::default();
    if !data.is_empty() {
        buffer.len = data.len();
        buffer.data = Box::into_raw(data.into_boxed_slice()).cast();
    }
    unsafe { out.write(buffer) };
    code
}

unsafe fn parse<T: serde::de::DeserializeOwned>(
    p: *const u8,
    n: usize,
) -> std::result::Result<T, (i32, String)> {
    if p.is_null() || n == 0 || n > 1024 * 1024 {
        return Err((INVALID, "expected 1..1048576 bytes of JSON".into()));
    }
    serde_json::from_slice(unsafe { std::slice::from_raw_parts(p, n) })
        .map_err(|e| (INVALID, e.to_string()))
}

type StoreRead =
    unsafe extern "C" fn(*mut std::ffi::c_void, *const u8, usize, usize, *mut u8, usize) -> i32;
type StoreWrite =
    unsafe extern "C" fn(*mut std::ffi::c_void, *const u8, usize, *const u8, usize) -> i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Callbacks {
    pub(super) context: *mut std::ffi::c_void,
    pub(super) read: Option<StoreRead>,
    pub(super) write: Option<StoreWrite>,
}
// The host contract requires thread-safe callbacks and a live context through close.
unsafe impl Send for Callbacks {}
unsafe impl Sync for Callbacks {}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_session_open(
    config: *const u8,
    n: usize,
    client: *mut *mut Client,
    out: *mut Buffer,
) -> i32 {
    unsafe { zt_session_open_with_store(config, n, std::ptr::null(), client, out) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_session_open_with_store(
    config: *const u8,
    n: usize,
    store: *const Callbacks,
    client: *mut *mut Client,
    out: *mut Buffer,
) -> i32 {
    if !client.is_null() {
        unsafe { client.write(std::ptr::null_mut()) };
    }
    unsafe {
        reply(out, || {
            if client.is_null() {
                return Err((INVALID, "missing session output".into()));
            }
            let mut cfg: Config = parse(config, n)?;
            if let Some(cb) = store.as_ref() {
                if cb.read.is_none() || cb.write.is_none() {
                    return Err((INVALID, "missing store callback".into()));
                }
                cfg.custom_store = Some(*cb);
            }
            let session = Client::open(cfg).map_err(|e| (IO, format!("{e:#}")))?;
            client.write(Box::into_raw(Box::new(session)));
            Ok(Vec::new())
        })
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_session_call(
    client: *const Client,
    json: *const u8,
    n: usize,
    payload: *const u8,
    len: usize,
    timeout_ms: u32,
    out: *mut Buffer,
) -> i32 {
    unsafe {
        reply(out, || {
            let client = client.as_ref().ok_or((INVALID, "missing session".into()))?;
            if len > 64 * 1024 * 1024 || timeout_ms == 0 {
                return Err((
                    INVALID,
                    "expected a positive timeout and at most 64 MiB of metainfo".into(),
                ));
            }
            let data = if len == 0 {
                &[]
            } else {
                bytes(payload, len).map_err(|code| (code, "missing payload".into()))?
            };
            let cmd = parse(json, n)?;
            client.request(cmd, data, Duration::from_millis(timeout_ms.into()))
        })
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_buffer_free(buffer: *mut Buffer) {
    if let Some(buf) = unsafe { buffer.as_mut() } {
        let Buffer { data, len } = std::mem::take(buf);
        if !data.is_null() {
            unsafe { drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(data, len))) };
        }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_session_subscribe(
    client: *const Client,
    wake: Option<unsafe extern "C" fn(usize)>,
    context: usize,
) -> i32 {
    let Some(client) = (unsafe { client.as_ref() }) else {
        return INVALID;
    };
    match &client.backend {
        Backend::Native(n) => {
            n.subscribe(
                wake.map(|f| Box::new(move || unsafe { f(context) }) as Box<dyn Fn() + Send>),
            );
            0
        }
        #[cfg(feature = "rqbit")]
        Backend::Rqbit(_) => INVALID,
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_session_cancel(client: *const Client) {
    if let Some(client) = unsafe { client.as_ref() } {
        client.cancel.cancel();
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_session_close(client: *mut Client) {
    if !client.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let client = unsafe { Box::from_raw(client) };
            unsafe { zt_session_subscribe(&*client, None, 0) };
            client.stop();
        }));
    }
}
