//! Benchmark-only FIFO for verified batches. The blocking verifier retains
//! the owning torrent until the writer returns the buffers or an error.
use super::{
    peer::{Piece, Verified},
    *,
};
use std::{
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        mpsc::{SyncSender, sync_channel},
    },
    thread::{Builder, JoinHandle},
};

struct Job {
    batch: Vec<Piece>,
    start: Instant,
    reply: SyncSender<Result<Verified>>,
}

pub(super) struct Queue {
    sender: Option<SyncSender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl Queue {
    pub fn new() -> Result<Self> {
        let (sender, jobs) = sync_channel::<Job>(2);
        let thread = Builder::new().name("zt-writer".into()).spawn(move || {
            for job in jobs {
                let result = Piece::write_verified(job.batch, job.start);
                let _ = job.reply.send(result);
            }
        })?;
        Ok(Self {
            sender: Some(sender),
            thread: Some(thread),
        })
    }

    pub fn submit(&self, batch: Vec<Piece>, start: Instant) -> Result<Verified> {
        let (reply, result) = sync_channel(1);
        self.sender
            .as_ref()
            .unwrap()
            .send(Job {
                batch,
                start,
                reply,
            })
            .map_err(|_| anyhow::anyhow!("writer stopped before submission"))?;
        result.recv().context("writer stopped before completion")?
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

static JOBS: AtomicU64 = AtomicU64::new(0);
static WAIT_NS: AtomicU64 = AtomicU64::new(0);

pub(super) fn record_wait(start: Instant) {
    WAIT_NS.fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
    JOBS.fetch_add(1, Relaxed);
}

#[unsafe(no_mangle)]
extern "C" fn zt_bench_jobs() -> u64 {
    JOBS.load(Relaxed)
}

#[unsafe(no_mangle)]
extern "C" fn zt_bench_wait_ns() -> u64 {
    WAIT_NS.load(Relaxed)
}
