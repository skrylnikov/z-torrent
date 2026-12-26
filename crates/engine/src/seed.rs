use crate::{INVALID, IO, Meta, Result, bytes, run, wire};
#[cfg(unix)]
use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
use std::{fs::File, io::Read};

struct PreparedSeed {
    torrent: Vec<u8>,
    data: Vec<u8>,
}

impl PreparedSeed {
    fn open(torrent: &[u8], path: &[u8], limit: usize) -> Result<Self> {
        let m = Meta::parse(torrent).ok_or(INVALID)?;
        if m.size > limit || path.is_empty() || path.contains(&0) {
            return Err(INVALID);
        }
        #[cfg(unix)]
        let path = OsStr::from_bytes(path);
        #[cfg(windows)]
        let path = std::str::from_utf8(path).map_err(|_| INVALID)?;
        let file = File::open(path).map_err(|_| IO)?;
        let stat = file.metadata().map_err(|_| IO)?;
        if !stat.is_file() || stat.len() != m.size as u64 {
            return Err(INVALID);
        }
        // A private copy stays verified even if the original file is replaced or truncated.
        let mut data = Vec::new();
        data.try_reserve_exact(m.size).map_err(|_| IO)?;
        file.take(stat.len())
            .read_to_end(&mut data)
            .map_err(|_| IO)?;
        if data.len() != m.size {
            return Err(IO);
        }
        wire::verify(&m, &data)?;
        Ok(Self {
            torrent: torrent.to_vec(),
            data,
        })
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_seed_open(
    src: *const u8,
    n: usize,
    path: *const u8,
    len: usize,
    limit: usize,
    out: *mut *mut PreparedSeed,
) -> i32 {
    run(|| {
        if out.is_null() {
            return Err(INVALID);
        }
        unsafe { *out = std::ptr::null_mut() };
        let seed = PreparedSeed::open(
            unsafe { bytes(src, n) }?,
            unsafe { bytes(path, len) }?,
            limit,
        )?;
        unsafe { *out = Box::into_raw(Box::new(seed)) };
        Ok(())
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_seed_serve(
    h: u64,
    seed: *const PreparedSeed,
    id: *const u8,
    k: usize,
) -> i32 {
    run(|| {
        if h == 0 || k != 20 {
            return Err(INVALID);
        }
        let seed = unsafe { seed.as_ref() }.ok_or(INVALID)?;
        let m = Meta::parse(&seed.torrent).ok_or(INVALID)?;
        wire::serve(h, &m, unsafe { bytes(id, k) }?, &seed.data)
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_seed_free(seed: *mut PreparedSeed) {
    if !seed.is_null() {
        unsafe { drop(Box::from_raw(seed)) }
    }
}
