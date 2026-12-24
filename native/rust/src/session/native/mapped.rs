//! Benchmark only. Each receiver owns a private, newly created single-file output.
use memmap2::{MmapOptions, MmapRaw};
use std::{fs::File, io, os::unix::fs::FileExt};

pub(super) struct Writer {
    length: usize,
    window: usize,
    allocated: bool,
    mapping: Option<(usize, MmapRaw)>,
}

impl Writer {
    pub fn new(length: usize, window: usize) -> Self {
        Self {
            length,
            window,
            allocated: false,
            mapping: None,
        }
    }

    pub fn write(&mut self, file: &File, offset: usize, data: &[u8]) -> io::Result<()> {
        self.write_with(file, offset, data, reserve)
    }

    fn write_with(
        &mut self,
        file: &File,
        mut offset: usize,
        mut data: &[u8],
        prepare: impl FnOnce(&File, usize) -> io::Result<()>,
    ) -> io::Result<()> {
        if offset > self.length || data.len() > self.length - offset {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if !self.allocated {
            prepare(file, self.length)?;
            self.allocated = true;
        }
        if self.window == 0 {
            return file.write_all_at(data, offset as u64);
        }
        while !data.is_empty() {
            let start = offset / self.window * self.window;
            if self.mapping.as_ref().is_none_or(|(at, _)| *at != start) {
                self.mapping = None;
                let map = MmapOptions::new()
                    .offset(start as u64)
                    .len(self.window.min(self.length - start))
                    .map_raw(file)?;
                self.mapping = Some((start, map));
            }
            let (_, map) = self.mapping.as_ref().unwrap();
            let local = offset - start;
            let n = data.len().min(map.len() - local);
            // The writer mutex pins this writable mapping and serializes writes.
            // The verified piece buffer is disjoint and both ranges are bounded above.
            unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), map.as_mut_ptr().add(local), n) };
            data = &data[n..];
            offset += n;
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn reserve(file: &File, length: usize) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let mut allocation = libc::fstore_t {
        fst_flags: libc::F_ALLOCATEALL,
        fst_posmode: libc::F_PEOFPOSMODE,
        fst_offset: 0,
        fst_length: length as i64,
        fst_bytesalloc: 0,
    };
    // F_PREALLOCATE expects a valid descriptor and a writable fstore_t.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_PREALLOCATE, &mut allocation) } == -1 {
        return Err(io::Error::last_os_error());
    }
    file.set_len(length as u64)
}

#[cfg(target_os = "linux")]
fn reserve(file: &File, length: usize) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // The descriptor stays open throughout the reservation.
    match unsafe { libc::posix_fallocate(file.as_raw_fd(), 0, length as i64) } {
        0 => Ok(()),
        code => Err(io::Error::from_raw_os_error(code)),
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn reserve(_: &File, _: usize) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn reservation_failure_window_boundaries_and_tail() {
        let path = std::env::temp_dir().join(format!("zt-map-{}", rand::random::<u64>()));
        let file = File::options()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        let window = 1 << 20;
        let mut writer = Writer::new(window + 17, window);
        let error = writer
            .write_with(&file, 0, &[1], |_, _| {
                Err(io::Error::from_raw_os_error(libc::ENOSPC))
            })
            .unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::ENOSPC));
        assert!(!writer.allocated && writer.mapping.is_none());
        assert_eq!(file.metadata().unwrap().len(), 0);

        writer.write(&file, window - 4, &[7; 21]).unwrap();
        writer.write(&file, 0, &[9]).unwrap();
        assert!(writer.write(&file, window + 17, &[8]).is_err());
        drop(writer);
        let mut tail = [0; 21];
        file.read_exact_at(&mut tail, (window - 4) as u64).unwrap();
        assert_eq!(tail, [7; 21]);
        let mut first = [0; 1];
        file.read_exact_at(&mut first, 0).unwrap();
        assert_eq!(first, [9]);
    }
}
