//! One bounded history per session. Callers keep independent sequence cursors.
use super::*;
use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;
use tokio::sync::Notify;

const CAPACITY: usize = 512;

#[derive(Default)]
struct Log {
    seq: u64,
    entries: VecDeque<Value>,
}

#[derive(Default)]
pub(super) struct Events {
    log: Mutex<Log>,
    changed: Notify,
    wake: Mutex<Option<Box<dyn Fn() + Send>>>,
    subscribed: AtomicBool,
    pending: AtomicBool,
}

impl Events {
    pub fn subscribe(&self, wake: Option<Box<dyn Fn() + Send>>) {
        let mut slot = self.wake.lock();
        self.subscribed.store(wake.is_some(), Ordering::Release);
        *slot = wake;
    }

    fn signal(&self) {
        if let Some(wake) = self.wake.lock().as_ref() {
            wake();
        }
    }

    // Uploads and partially received pieces do not generate log entries.
    // Batch their updates across the session without an idle timer.
    pub fn traffic(self: &Arc<Self>) {
        if !self.subscribed.load(Ordering::Acquire)
            || self.pending.load(Ordering::Acquire)
            || self.pending.swap(true, Ordering::AcqRel)
        {
            return;
        }
        let events = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            events.pending.store(false, Ordering::Release);
            events.signal();
        });
    }

    pub fn push(&self, id: usize, kind: &str, mut fields: Value) {
        let mut log = self.log.lock();
        log.seq += 1;
        fields["seq"] = json!(log.seq);
        fields["id"] = json!(id);
        fields["type"] = json!(kind);
        if log.entries.len() == CAPACITY {
            log.entries.pop_front();
        }
        log.entries.push_back(fields);
        drop(log);
        self.changed.notify_waiters();
        self.signal();
    }

    pub async fn read(&self, after: u64, limit: usize, wait: bool) -> Result<Value> {
        ensure!(
            (1..=CAPACITY).contains(&limit),
            "event limit must be 1..512"
        );
        loop {
            let ready = self.changed.notified();
            {
                let log = self.log.lock();
                ensure!(after <= log.seq, "cursor ahead of session");
                if !wait || after < log.seq {
                    let before = log.seq - log.entries.len() as u64;
                    let start = after.max(before);
                    let entries: Vec<_> = log
                        .entries
                        .iter()
                        .skip((start - before) as usize)
                        .take(limit)
                        .collect();
                    return Ok(
                        json!({"events":entries,"cursor":start+entries.len() as u64,"lost":start-after}),
                    );
                }
            }
            ready.await;
        }
    }
}

// One second of payload traffic with 250 ms buckets and a weighted trailing bucket. Idle torrents need no timer.
#[derive(Default, Clone, Copy)]
struct Sample {
    tick: u64,
    down: u64,
    up: u64,
}

pub(super) struct Meter {
    start: Instant,
    samples: Mutex<[Sample; 5]>,
}

impl Default for Meter {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            samples: Mutex::default(),
        }
    }
}

impl Meter {
    pub fn record(&self, down: usize, up: usize) {
        let mut samples = self.samples.lock();
        let tick = (self.start.elapsed().as_millis() / 250) as u64;
        let s = &mut samples[tick as usize % 5];
        if s.tick != tick {
            *s = Sample {
                tick,
                ..Default::default()
            };
        }
        s.down += down as u64;
        s.up += up as u64;
    }

    pub fn rates(&self) -> (u64, u64) {
        let samples = self.samples.lock();
        let elapsed = self.start.elapsed().as_millis() as u64;
        let tick = elapsed / 250;
        samples.iter().fold((0, 0), |(d, u), s| {
            let weight = match tick - s.tick {
                0..=3 => 250,
                4 => 250 - elapsed % 250,
                _ => 0,
            };
            (d + s.down * weight / 250, u + s.up * weight / 250)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_rates_expire() {
        let mut meter = Meter::default();
        meter.record(123, 456);
        assert_eq!(meter.rates(), (123, 456));
        meter.start -= Duration::from_secs(2);
        assert_eq!(meter.rates(), (0, 0));
    }
    #[tokio::test]
    async fn wakeups_preserve_history_and_stop_on_unsubscribe() {
        let events = Arc::new(Events::default());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        events.subscribe(Some(Box::new(move || tx.send(()).unwrap())));
        events.push(1, "done", json!({}));
        rx.try_recv().unwrap();
        for _ in 0..100 {
            events.traffic();
        }
        timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(events.read(0, 10, false).await.unwrap()["cursor"], 1);
        events.subscribe(None);
        events.push(2, "paused", json!({}));
        assert_eq!(rx.recv().await, None);
    }

    #[tokio::test]
    async fn bounded_history_reports_gaps() {
        let log = Events::default();
        for _ in 0..CAPACITY + 2 {
            log.push(1, "added", json!({}));
        }
        let page = log.read(0, 2, false).await.unwrap();
        assert_eq!(page["lost"], 2);
        assert_eq!(page["cursor"], 4);
        assert_eq!(page["events"][0]["seq"], 3);
        assert_eq!(page, log.read(0, 2, true).await.unwrap());
    }
}
