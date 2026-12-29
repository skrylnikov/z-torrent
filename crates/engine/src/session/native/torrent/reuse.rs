//! BEP 38 and BEP 49 share the same local piece verification path.
use super::*;

fn digest(layout: &Layout, i: usize, use_v2: bool) -> Option<&[u8]> {
    if use_v2 {
        Some(&layout.v2.as_ref()?.pieces[i])
    } else {
        Some(layout.hashes.get(i)?)
    }
}

impl Torrent {
    pub(in crate::session::native) fn reuse_from(&mut self, old: &Self) -> Result<()> {
        let src = &old.store.layout;
        let dst = &self.store.layout;
        let (verified, files) = {
            let p = old.progress.lock();
            if p.bytes == 0 {
                return Ok(());
            }
            (p.verified.clone(), p.file_progress.clone())
        };
        let mut pieces = HashMap::new();
        let use_v2 = src.v2.is_some() && dst.v2.is_some();
        for (i, ok) in verified.into_iter().enumerate() {
            if ok && let Some(hash) = digest(src, i, use_v2) {
                pieces.insert((hash, src.len(i)), i * src.piece);
            }
        }
        let mut names = HashMap::new();
        let mut hashes = HashMap::new();
        for (f, n) in src.files.iter().zip(files) {
            if n == 0 || n != f.length {
                continue;
            }
            names.insert(f.path.file_name(), f);
            if let Some(hash) = &f.attributes.sha1 {
                hashes.insert((hash, n), f);
            }
        }

        let p = self.progress.get_mut();
        let mut buf = Vec::new();
        for i in 0..dst.count() {
            ensure!(!self.removed.is_cancelled(), "session closed");
            if old.removed.is_cancelled() || p.finished() {
                break;
            }
            if !p.wanted[i] || p.verified[i] {
                continue;
            }
            let len = dst.len(i);
            let start = i * dst.piece;
            buf.clear();
            let offset = digest(dst, i, use_v2).and_then(|hash| pieces.get(&(hash, len)));
            let mut payload = 0;
            let mut complete = true;
            dst.ranges(start, len, |idx, pos, range| {
                payload += range.len();
                if offset.is_some() || !complete {
                    return Ok(());
                }
                let f = &dst.files[idx];
                let candidate = f
                    .attributes
                    .sha1
                    .as_ref()
                    .and_then(|h| hashes.get(&(h, f.length)))
                    .or_else(|| names.get(&f.path.file_name()));
                if let Some(file) = candidate
                    && pos as usize + range.len() <= file.length
                {
                    buf.resize(len, 0);
                    complete = old
                        .store
                        .read(file.offset + pos as usize, &mut buf[range])
                        .is_ok();
                } else {
                    complete = false;
                }
                Ok(())
            })?;
            if !complete || payload == 0 {
                continue;
            }
            if let Some(&offset) = offset {
                buf.resize(len, 0);
                if old.store.read(offset, &mut buf).is_err() {
                    continue;
                }
            }
            if dst.valid(i, &buf) {
                self.store.write(start, &buf)?;
                p.picker.take(i);
                p.mark(dst, i);
                self.reused_bytes += payload;
            }
        }
        Ok(())
    }
}
