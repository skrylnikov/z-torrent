//! Optional, disposable resume snapshot. Session options remain independent.
use super::*;
use sha2::Sha256;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

#[derive(Clone, Copy, PartialEq, serde::Serialize, Deserialize)]
pub(super) struct Stamp {
    dev: u64,
    ino: u64,
    len: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

#[cfg(windows)]
pub(super) fn stamp(file: &fs::File) -> std::io::Result<Stamp> {
    use std::os::windows::fs::MetadataExt;
    let s = file.metadata()?;
    let (dev, ino, change) = super::windows::info(file, true)?;
    Ok(Stamp {
        dev,
        ino,
        len: s.len(),
        modified: (s.last_write_time() as i64, 0),
        changed: (change, 0),
    })
}

#[cfg(unix)]
pub(super) fn stamp(file: &fs::File) -> std::io::Result<Stamp> {
    let s = file.metadata()?;
    Ok(Stamp {
        dev: s.dev(),
        ino: s.ino(),
        len: s.len(),
        modified: (s.mtime(), s.mtime_nsec()),
        changed: (s.ctime(), s.ctime_nsec()),
    })
}

#[derive(serde::Serialize, Deserialize)]
struct Snapshot {
    files: Vec<Stamp>,
    bits: Vec<u8>,
}

fn digest(t: &Torrent, data: &[u8]) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"zt-resume-1")
        .chain_update(Sha256::digest(&t.raw))
        .chain_update(data)
        .finalize()
        .into()
}

impl Torrent {
    pub fn track_files(&mut self) -> Result<()> {
        self.store.stamps = Some(Mutex::new(
            self.store
                .files
                .iter()
                .map(stamp)
                .collect::<std::io::Result<_>>()?,
        ));
        Ok(())
    }

    pub fn record_write(&self, pieces: std::ops::Range<usize>) {
        let Some(stamps) = &self.store.stamps else {
            return;
        };
        self.dirty.store(true, Ordering::Relaxed);
        let mut files = stamps.lock();
        let l = &self.store.layout;
        for i in pieces {
            l.ranges(i * l.piece, l.len(i), |index, _, _| {
                if let Ok(s) = stamp(&self.store.files[index]) {
                    files[index] = s;
                }
                Ok(())
            })
            .expect("valid written range");
        }
    }

    pub fn snapshot(&self) -> Result<Vec<u8>> {
        let stamps = self.store.stamps.as_ref().context("missing file stamps")?;
        let _guard = self.writes.write();

        let snapshot = Snapshot {
            files: stamps.lock().clone(),
            bits: self.progress.lock().bits.clone(),
        };
        drop(_guard);
        let mut raw = serde_json::to_vec(&snapshot)?;
        raw.extend_from_slice(&digest(self, &raw));
        Ok(raw)
    }
    pub fn checkpoint(&self, dir: &Path) -> Result<()> {
        let path = dir.join(self.store.layout.hash.as_string());
        fs::write(path.with_extension("resume-part"), self.snapshot()?)?;
        fs::rename(
            path.with_extension("resume-part"),
            path.with_extension("ztresume"),
        )?;
        Ok(())
    }

    pub fn restore_bits(&self, path: &Path) -> Option<Vec<Option<bool>>> {
        let stamps = self.store.stamps.as_ref()?.lock();
        let l = &self.store.layout;
        let size = fs::metadata(path).ok()?.len();
        if size > (1024 + stamps.len() * 256 + l.count().div_ceil(8) * 4) as u64 {
            return None;
        }
        let raw = fs::read(path).ok()?;
        drop(stamps);
        self.decode_snapshot(&raw)
    }
    pub fn decode_snapshot(&self, raw: &[u8]) -> Option<Vec<Option<bool>>> {
        let stamps = self.store.stamps.as_ref()?.lock();
        let l = &self.store.layout;
        let (data, checksum) = raw.split_at_checked(raw.len().checked_sub(32)?)?;
        if checksum != digest(self, data) {
            return None;
        }
        let old: Snapshot = serde_json::from_slice(data).ok()?;
        if old.files.len() != stamps.len() || old.bits.len() != l.count().div_ceil(8) {
            return None;
        }
        let mut result: Vec<_> = (0..l.count())
            .map(|i| Some(old.bits[i / 8] & (128 >> (i % 8)) != 0))
            .collect();
        for ((a, b), f) in old.files.iter().zip(stamps.iter()).zip(&l.files) {
            if a != b && f.length != 0 {
                result[f.offset / l.piece..(f.offset + f.length).div_ceil(l.piece)].fill(None);
            }
        }
        Some(result)
    }
}
