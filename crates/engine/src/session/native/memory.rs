//! Shared session budgets for incomplete pieces and verified disk reads.
use super::*;
use std::collections::VecDeque;
use std::ops::{Deref, DerefMut};

const PAGE: usize = 64 << 10;
type Key = (usize, usize, usize);

#[derive(Default)]
struct Cache {
    pages: HashMap<Key, Arc<Vec<u8>>>,
    order: VecDeque<Key>,
    bytes: usize,
    hits: u64,
    misses: u64,
    evictions: u64,
}

#[derive(Default)]
struct Pool {
    active: usize,
    peak: usize,
    idle: Vec<Box<[u8]>>,
    retained: usize,
    waits: u64,
}

pub(super) struct Memory {
    available: tokio::sync::Notify,
    pool: Mutex<Pool>,
    cache: Mutex<Cache>,
    pub limit: usize,
    cache_limit: usize,
}

impl Memory {
    pub fn new(limit: usize, cache_limit: usize) -> Arc<Self> {
        Arc::new(Self {
            available: tokio::sync::Notify::new(),
            pool: Mutex::default(),
            cache: Mutex::default(),
            limit,
            cache_limit,
        })
    }

    pub async fn wait_for(&self, size: usize) {
        loop {
            let ready = self.available.notified();
            if self.pool.lock().active <= self.limit - size {
                return;
            }
            ready.await;
        }
    }

    pub fn stats(&self) -> Value {
        let p = self.pool.lock();
        let c = self.cache.lock();
        json!({"buffer_limit":self.limit,"active_bytes":p.active,"peak_active_bytes":p.peak,
            "idle_bytes":p.retained,"waits":p.waits,"cache_limit":self.cache_limit,
            "cache_bytes":c.bytes,"hits":c.hits,"misses":c.misses,"evictions":c.evictions})
    }

    pub fn acquire(self: &Arc<Self>, size: usize) -> Option<PieceBuffer> {
        let mut p = self.pool.lock();
        if size > self.limit - p.active {
            p.waits += 1;
            return None;
        }
        let spare = p.idle.iter().rposition(|v| v.len() == size).map(|pos| {
            p.retained -= size;
            p.idle.swap_remove(pos)
        });
        p.active += size;
        p.peak = p.peak.max(p.active);
        while p.retained > self.limit - p.active {
            p.retained -= p.idle.pop().unwrap().len();
        }
        drop(p);
        Some(PieceBuffer {
            memory: self.clone(),
            data: spare.unwrap_or_else(|| vec![0; size].into_boxed_slice()),
        })
    }

    pub fn read(&self, t: &Torrent, mut at: usize, mut dest: &mut [u8]) -> std::io::Result<()> {
        let layout = &t.store.layout;
        let _guard = t.writes.read();
        if !dest.is_empty()
            && !t.progress.lock().verified
                [at / layout.piece..(at + dest.len()).div_ceil(layout.piece)]
                .iter()
                .all(|v| *v)
        {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        if self.cache_limit == 0 {
            return t.store.read(at, dest);
        }
        while !dest.is_empty() {
            let i = at / layout.piece;
            let within = at % layout.piece;
            let start = within / PAGE * PAGE;
            let len = PAGE.min(layout.len(i) - start);
            let key = (t.id, i, start);
            let cached = {
                let mut c = self.cache.lock();
                let hit = c.pages.get(&key).cloned();
                if hit.is_some() {
                    c.hits += 1;
                } else {
                    c.misses += 1;
                }
                hit
            };
            let page = if let Some(page) = cached {
                page
            } else {
                // Never serialize disk IO across different torrents.
                let mut data = vec![0; len];
                t.store.read(i * layout.piece + start, &mut data)?;
                let page = Arc::new(data);
                let mut c = self.cache.lock();
                if !c.pages.contains_key(&key) && !t.removed.is_cancelled() {
                    while c.bytes + len > self.cache_limit || c.order.len() >= 8192 {
                        let old = c.order.pop_front().unwrap();
                        c.bytes -= c.pages.remove(&old).unwrap().len();
                        c.evictions += 1;
                    }
                    c.bytes += len;
                    c.pages.insert(key, page.clone());
                    c.order.push_back(key);
                }
                page
            };
            let src = &page[within - start..];
            let n = src.len().min(dest.len());
            dest[..n].copy_from_slice(&src[..n]);
            dest = &mut dest[n..];
            at += n;
        }
        Ok(())
    }

    pub fn forget(&self, id: usize, piece: Option<usize>) {
        let mut c = self.cache.lock();
        let keep = |key: &Key| key.0 != id || piece.is_some_and(|i| i != key.1);
        c.pages.retain(|key, _| keep(key));
        c.order.retain(keep);
        c.bytes = c.pages.values().map(|p| p.len()).sum();
    }
}

pub(super) struct PieceBuffer {
    memory: Arc<Memory>,
    data: Box<[u8]>,
}
impl Deref for PieceBuffer {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.data
    }
}
impl DerefMut for PieceBuffer {
    fn deref_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }
}
impl Drop for PieceBuffer {
    fn drop(&mut self) {
        let mut p = self.memory.pool.lock();
        let size = self.data.len();
        p.active -= size;
        if p.idle.len() < 128 && p.retained + size <= self.memory.limit.min(8 << 20) {
            p.retained += size;
            p.idle.push(std::mem::take(&mut self.data));
        }
        drop(p);
        self.memory.available.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reservations_share_a_limit_and_reclaim_idle_allocations() {
        let m = Memory::new(65536, 0);
        let a = m.acquire(32768).unwrap();
        let b = m.acquire(32768).unwrap();
        assert!(m.acquire(1).is_none());
        drop(a);
        let c = m.acquire(16384).unwrap();
        assert_eq!(m.stats()["idle_bytes"], 0);
        drop((b, c));
        assert_eq!(m.stats()["active_bytes"], 0);
        assert!(m.acquire(65536).is_some());
    }
}
