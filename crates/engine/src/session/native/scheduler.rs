//! Scheduling shared by wire peers and HTTP mirrors.
use super::*;
use network::Endpoint;
use std::ops::Range;
use tokio::sync::watch;
use torrent::Traffic;

const MAX_BACKUPS: usize = 8;
const RESCUE_PIECES: usize = 8;
const STALL: Duration = Duration::from_millis(750);
const READ_START_STALL: Duration = Duration::from_millis(250);

#[derive(Clone, Copy)]
pub(super) struct Delivery {
    eta: Duration,
    block: Duration,
    idle: bool,
}

impl Delivery {
    // Estimate how many pieces the swarm can deliver while this peer
    // sends one. Leave earlier slots to peers faster than the mean.
    fn playback_target(self, range: Range<usize>, rate: u64, peers: usize) -> Option<usize> {
        let pieces = (self.block.as_secs_f64() * rate as f64 / BLOCK as f64) as usize;
        (pieces > peers && pieces < range.len()).then(|| range.start + pieces - 1)
    }
}

// Idle peers can wake on the retry timer. A busy peer can claim a backup
// during refill, but must never win a reservation it cannot wake up to take.
struct BackupChoice {
    peer: Endpoint,
    eta: Duration,
    decide: Instant,
}

impl BackupChoice {
    fn retry(
        choice: &mut Option<Self>,
        addr: Endpoint,
        delivery: Delivery,
        now: Instant,
        due: Instant,
    ) -> Option<Instant> {
        const COLLECT: Duration = Duration::from_millis(4);
        const FALLBACK: Duration = Duration::from_millis(12);
        if now + COLLECT < due {
            return Some(due - COLLECT);
        }
        if choice.as_ref().is_some_and(|c| c.decide < due) {
            *choice = None;
        }
        if delivery.idle && choice.is_none() {
            *choice = Some(Self {
                peer: addr,
                eta: delivery.eta,
                decide: now + COLLECT,
            });
        }
        let Some(best) = choice else {
            return (now < due).then_some(due);
        };
        if now < best.decide {
            if delivery.idle && delivery.eta < best.eta {
                best.peer = addr;
                best.eta = delivery.eta;
            }
            return Some(best.decide);
        }
        let fallback = best.decide + FALLBACK;
        (addr != best.peer && delivery.eta >= best.eta && now < fallback).then_some(fallback)
    }
}

struct Flight {
    choice: Option<BackupChoice>,
    first: Endpoint,
    second: Option<Endpoint>,
    progress: Instant,
    started: Instant,
    partial: std::sync::Weak<Mutex<peer::Partial>>,
    writing: bool,
}

impl Flight {
    fn rescue_at(&self, now: Instant, deadline: Instant, delivery: Delivery) -> Option<Instant> {
        let source = self.partial.upgrade()?;
        let (received, missing) = source.try_lock()?.progress();
        if missing == 0 {
            return None;
        }
        let eta = delivery.eta + delivery.block * (missing - 1) as u32;
        // Don't race a peer on track to meet the deadline or beat the backup.
        if received > 0 {
            let age = now.duration_since(self.started);
            let left = age.mul_f64(missing as f64 / received as f64);
            if now + left <= deadline || eta >= left {
                return None;
            }
        }
        let lead = eta.clamp(Duration::from_millis(500), Duration::from_secs(10));
        Some((deadline - lead).max(self.started + Duration::from_millis(150)))
    }

    // Race a progressing straggler only when an idle peer can finish
    // the missing blocks in less than half the projected time.
    fn faster_backup(&self, now: Instant, delivery: Delivery) -> bool {
        if !delivery.idle || now < self.started + STALL {
            return false;
        }
        let Some(source) = self.partial.upgrade() else {
            return false;
        };
        let Some(partial) = source.try_lock() else {
            return false;
        };
        let (received, missing) = partial.progress();
        if received < 2 || missing == 0 {
            return false;
        }
        let left = now
            .duration_since(self.started)
            .mul_f64(missing as f64 / received as f64);
        let eta = delivery.eta + delivery.block * (missing - 1) as u32;
        left >= READ_START_STALL && eta * 2 < left
    }

    fn start_backup(&mut self, addr: Endpoint, now: Instant) {
        self.choice = None;
        self.second = Some(addr);
        self.started = now;
        self.progress = now;
    }
}

// Count only free, wanted pieces in each bucket. A complete seed can stop
// searching as soon as it reaches the least populated replication level.
struct Rarity {
    copies: Vec<u16>,
    buckets: Vec<usize>,
}

pub(super) struct Picker {
    flights: HashMap<usize, Flight>,
    rarity: Option<Rarity>,
    pub free: usize,
    backups: usize,
    cursor: usize,
    pub reads: Vec<Range<usize>>,
    pub critical: Vec<selection::Span>,
    pub priority: Vec<selection::Span>,
    pub ahead: selection::Ahead,
    pub constrained: Option<(u64, usize)>,
}

impl Picker {
    pub fn in_flight(&self, index: usize) -> bool {
        self.flights.contains_key(&index)
    }

    pub fn new(count: usize, strategy: Strategy) -> Self {
        Self {
            flights: HashMap::new(),
            rarity: (strategy == Strategy::Rarest).then(|| Rarity {
                copies: vec![0; count],
                buckets: Vec::new(),
            }),
            free: 0,
            backups: 0,
            cursor: 0,
            reads: Vec::new(),
            critical: Vec::new(),
            priority: Vec::new(),
            ahead: Default::default(),
            constrained: None,
        }
    }

    pub fn suggest(&mut self, i: usize) {
        self.cursor = i;
    }
    pub fn strategy(&self) -> Strategy {
        if self.rarity.is_some() {
            Strategy::Rarest
        } else {
            Strategy::Sequential
        }
    }

    pub fn reset(&mut self, wanted: &[bool], verified: &[bool]) {
        self.cursor = 0;
        self.free = 0;
        if let Some(r) = &mut self.rarity {
            r.buckets.fill(0);
        }
        for (i, &want) in wanted.iter().enumerate() {
            if want && !verified[i] && !self.flights.contains_key(&i) {
                self.release(i);
            }
        }
    }

    pub fn availability(&mut self, i: usize, added: bool, missing: bool) {
        let Some(r) = &mut self.rarity else { return };
        let old = r.copies[i] as usize;
        let new = if added { old + 1 } else { old - 1 };
        r.copies[i] = new as u16;
        if missing && !self.flights.contains_key(&i) {
            if new >= r.buckets.len() {
                r.buckets.resize(new + 1, 0);
            }
            r.buckets[old] -= 1;
            r.buckets[new] += 1;
        }
    }

    pub fn release(&mut self, i: usize) {
        self.free += 1;
        if let Some(r) = &mut self.rarity {
            let copies = r.copies[i] as usize;
            if copies >= r.buckets.len() {
                r.buckets.resize(copies + 1, 0);
            }
            r.buckets[copies] += 1;
        }
    }

    pub fn take(&mut self, i: usize) {
        self.free -= 1;
        if let Some(r) = &mut self.rarity {
            r.buckets[r.copies[i] as usize] -= 1;
        }
    }

    fn background(&self, n: usize, web: bool, eligible: impl Fn(usize) -> bool) -> Option<usize> {
        if self.free == 0 {
            return None;
        }
        let order = (self.cursor..n).chain(0..self.cursor);
        let Some(r) = &self.rarity else {
            return order.into_iter().find(|&i| eligible(i));
        };
        let min = r
            .buckets
            .iter()
            .enumerate()
            .skip(usize::from(!web))
            .find(|(_, count)| **count > 0)?
            .0;
        let mut best = None;
        let mut score = usize::MAX;
        for i in order {
            let copies = r.copies[i] as usize;
            if copies < score && eligible(i) {
                best = Some(i);
                score = copies;
                if score == min {
                    break;
                }
            }
        }
        best
    }

    pub fn pick(
        &mut self,
        addr: Endpoint,
        delivery: Option<Delivery>,
        wanted: &[bool],
        verified: &[bool],
        available: impl Fn(usize) -> bool,
        retry: &mut Option<Instant>,
    ) -> Option<(usize, Option<Instant>)> {
        // Retire completed prefixes once instead of rescanning them on every block refill.
        // File selection rebuilds the priority list and verified pieces never revert.
        for spans in [&mut self.priority, &mut self.critical] {
            spans.retain_mut(|s| {
                while s.start <= s.end && verified[s.start] {
                    s.start += 1;
                }
                s.start <= s.end
            });
        }
        let free = |i: usize| wanted[i] && !verified[i] && available(i);
        let eligible = |&i: &usize| free(i) && !self.flights.contains_key(&i);
        let urgent = self
            .reads
            .iter()
            .rev()
            .cloned()
            .chain(self.critical.iter().map(|s| s.range()))
            .find_map(|mut range| range.find(eligible));
        let tail = self.free == 0;
        // Below the media rate, spend capacity on fresh nearby data first.
        // Peers with nothing useful to add can still rescue a late piece.
        let fresh = self.constrained.and_then(|(rate, peers)| {
            if tail || urgent.is_some() {
                return None;
            }
            let mut range = self.ahead.near()?;
            if let Some(target) =
                delivery.and_then(|d| d.playback_target(range.clone(), rate, peers))
                && let Some(i) = (target..range.end).find(eligible)
            {
                return Some(i);
            }
            range.find(eligible)
        });
        // An active reader and explicit critical ranges always go first.
        // Look for a single endangered prefetch before filling background queues.
        if urgent.is_none()
            && fresh.is_none()
            && self.reads.is_empty()
            && self.backups == 0
            && self.ahead.rate().is_some()
            && let Some(delivery) = delivery
            && let Some(deadlines) = self.ahead.deadlines(Instant::now())
        {
            let now = Instant::now();
            for (i, deadline) in deadlines {
                if !free(i) {
                    continue;
                }
                let Some(flight) = self.flights.get_mut(&i) else {
                    break;
                };
                if flight.writing || flight.first == addr {
                    continue;
                }
                let Some(at) = flight.rescue_at(now, deadline, delivery) else {
                    continue;
                };
                if at > now {
                    *retry = Some(retry.map_or(at, |prev| at.min(prev)));
                    continue;
                }
                self.backups += 1;
                flight.start_backup(addr, now);
                return Some((i, None));
            }
        }
        // A spare peer can rescue a stalled read even before the endgame.
        if urgent.is_none()
            && self.backups < MAX_BACKUPS
            && (!self.reads.is_empty() || !self.critical.is_empty() || tail)
        {
            let now = Instant::now();
            let remaining = self.flights.len();
            for (&i, flight) in &mut self.flights {
                if flight.writing
                    || flight.second.is_some()
                    || flight.first == addr
                    || !wanted[i]
                    || verified[i]
                    || !available(i)
                    || !(tail
                        || self.reads.iter().any(|r| r.contains(&i))
                        || self.critical.iter().any(|s| s.range().contains(&i)))
                {
                    continue;
                }
                // A trickle of blocks must not postpone a blocked reader indefinitely.
                let waiting = self.backups == 0 && self.reads.iter().any(|r| r.start == i);
                let can_share =
                    !matches!(addr, Endpoint::Web(_)) && flight.partial.strong_count() > 0;
                let at = if fresh.is_some() && waiting {
                    flight.progress + STALL
                } else if waiting && (can_share || flight.started == flight.progress) {
                    flight.started + READ_START_STALL
                } else if tail
                    && can_share
                    && (remaining == 1
                        || remaining <= RESCUE_PIECES
                            && delivery.is_some_and(|d| flight.faster_backup(now, d)))
                {
                    flight.started + STALL
                } else if tail
                    && can_share
                    && self.reads.is_empty()
                    && self.critical.is_empty()
                    && self.ahead.range().is_none()
                    && flight.progress == flight.started
                    && delivery.is_some_and(|candidate| candidate.block >= STALL / 8)
                {
                    // A queued piece can be waiting behind earlier requests.
                    // Wait one more interval if the spare would need at least
                    // that long to deliver even eight blocks.
                    flight.started + STALL * 2
                } else {
                    flight.progress + STALL
                };
                let retry_at = if tail && let Some(delivery) = delivery {
                    BackupChoice::retry(&mut flight.choice, addr, delivery, now, at)
                } else {
                    (now < at).then_some(at)
                };
                if let Some(at) = retry_at {
                    *retry = Some(retry.map_or(at, |prev| at.min(prev)));
                } else {
                    self.backups += 1;
                    flight.start_backup(addr, now);
                    return Some((i, None));
                }
            }
        }
        let eligible = |&i: &usize| free(i) && !self.flights.contains_key(&i);
        let urgent = urgent
            .or(fresh)
            .or_else(|| self.ahead.near().and_then(|mut r| r.find(eligible)))
            .or_else(|| self.priority.iter().find_map(|s| s.range().find(eligible)));
        let preferred = urgent.or_else(|| self.ahead.distant().and_then(|mut r| r.find(eligible)));
        let i = preferred.or_else(|| {
            self.background(wanted.len(), matches!(addr, Endpoint::Web(_)), |i| {
                free(i) && !self.flights.contains_key(&i)
            })
        })?;
        let now = Instant::now();
        let mut next_prefetch = None;
        if urgent.is_none()
            && self.reads.is_empty()
            && let Some((at, interval)) = self.ahead.prefetch_slot(verified, now)
        {
            if at > now {
                *retry = Some(retry.map_or(at, |prev| at.min(prev)));
                return None;
            }
            next_prefetch = Some(now + interval);
        }
        if preferred.is_none() {
            self.cursor = (i + 1) % wanted.len();
        }
        self.take(i);
        self.flights.insert(
            i,
            Flight {
                first: addr,
                choice: None,
                second: None,
                progress: now,
                started: now,
                partial: Default::default(),
                writing: false,
            },
        );
        Some((i, next_prefetch))
    }

    pub fn track_partial(
        &mut self,
        i: usize,
        addr: Endpoint,
        partial: &Arc<Mutex<peer::Partial>>,
    ) -> Option<Arc<Mutex<peer::Partial>>> {
        let flight = self.flights.get_mut(&i).unwrap();
        if flight.first == addr {
            flight.partial = Arc::downgrade(partial);
            None
        } else {
            flight.partial.upgrade()
        }
    }

    pub fn progressed(&mut self, i: usize) {
        if let Some(f) = self.flights.get_mut(&i) {
            f.progress = Instant::now();
        }
    }

    // Only one hash-verified copy can acquire the write, including batched I/O.
    pub fn has_backups(&self) -> bool {
        self.backups != 0
    }

    pub fn claim(&mut self, range: Range<usize>) -> bool {
        if range.clone().any(|i| self.flights[&i].writing) {
            return false;
        }
        for i in range {
            self.flights.get_mut(&i).unwrap().writing = true;
        }
        true
    }

    pub fn finish(&mut self, i: usize, addr: Endpoint, missing: bool) -> bool {
        let f = self.flights.get_mut(&i).unwrap();
        if let Some(other) = f.second.take() {
            self.backups -= 1;
            if f.first == addr {
                f.first = other;
            }
            return self.backups == MAX_BACKUPS - 1;
        } else {
            self.flights.remove(&i);
            if !missing && self.free == 0 && matches!(self.flights.len(), 1 | RESCUE_PIECES) {
                return true;
            }
            if missing {
                self.release(i);
                self.cursor = i;
            }
        }
        missing
    }
}

const INITIAL_WINDOW: usize = 16;
const MAX_WINDOW: usize = 128;

pub(super) struct Window {
    target: usize,
    limit: usize,
    pub playback: bool,
    warming: bool,
    horizon_ms: usize,
    first_reply: Option<Duration>,
    block_time: Option<Duration>,
    start: Option<Instant>,
    blocks: usize,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            target: INITIAL_WINDOW,
            limit: MAX_WINDOW,
            playback: false,
            warming: true,
            horizon_ms: 500,
            first_reply: None,
            block_time: None,
            start: None,
            blocks: 0,
        }
    }
}

impl Window {
    // Leave room for an Ogg duration probe before queuing the rest of the track.
    pub fn start_small(&mut self) {
        self.target = 4;
    }

    pub fn delivery(&self, pending: usize) -> Delivery {
        // The first reply already includes one block. Estimate remaining
        // serialization from the same active samples used to size the window.
        let block = self.block_time.unwrap_or(Duration::from_millis(50));
        let first = self.first_reply.unwrap_or(Duration::from_millis(150));
        Delivery {
            block,
            eta: first.max(block) + block * pending as u32,
            idle: pending == 0,
        }
    }

    pub fn target(&self) -> usize {
        self.target.min(self.limit)
    }

    pub fn set_limit(&mut self, limit: usize) {
        if limit > 0 {
            self.limit = limit.min(MAX_WINDOW);
        }
    }

    pub fn start(&mut self, now: Instant) {
        if self.start.is_none() {
            self.start = Some(now);
            self.blocks = 0;
        }
    }

    pub fn received(&mut self, now: Instant) {
        let Some(start) = self.start else { return };
        self.blocks += 1;
        let ms = now.duration_since(start).as_millis() as usize;
        // First reply includes serialization and remote queueing. Bound its
        // influence and allow two round trips because we refill at half depth.
        if self.warming && self.blocks == 1 {
            self.first_reply = Some(now.duration_since(start));
            self.horizon_ms = (2 * ms.min(500)).max(500);
        }
        if ms < 200 {
            if self.warming {
                self.target = (self.target + 1).min(MAX_WINDOW);
            }
        } else {
            let sample = now.duration_since(start) / self.blocks as u32;
            // A retransmission can consume a whole sample. Smooth a slowdown
            // over several samples, but catch up quickly when replies resume.
            self.block_time = Some(self.block_time.map_or(sample, |old| {
                if !self.playback && sample > old {
                    (old * 3 + sample.min(old * 4)) / 4
                } else {
                    (old + sample * 3) / 4
                }
            }));
            self.warming = false;
            let target = (2 + self.horizon_ms * self.blocks / ms).clamp(4, MAX_WINDOW);
            self.target = if !self.playback && target < self.target {
                (self.target * 3 + target) / 4
            } else {
                (self.target + target * 3).div_ceil(4)
            };
            self.start = Some(now);
            self.blocks = 0;
        }
    }
    pub fn idle(&mut self) {
        self.start = None;
    }
}

struct Candidate {
    addr: Endpoint,
    allowed: watch::Sender<bool>,
    traffic: Arc<Traffic>,
    down: u64,
    up: u64,
}

#[derive(Default)]
pub(super) struct Uploads {
    interested: Vec<Candidate>,
    rotation: usize,
}

impl Uploads {
    pub fn demand(&self) -> (usize, usize) {
        (
            self.interested.len(),
            self.interested
                .iter()
                .filter(|peer| *peer.allowed.borrow())
                .count(),
        )
    }
    pub fn join(
        &mut self,
        addr: Endpoint,
        traffic: Arc<Traffic>,
        slots: usize,
    ) -> watch::Receiver<bool> {
        let (allowed, rx) = watch::channel(self.interested.len() < slots);
        self.interested.push(Candidate {
            addr,
            allowed,
            down: traffic.down.load(Ordering::Relaxed),
            up: traffic.up.load(Ordering::Relaxed),
            traffic,
        });
        rx
    }

    pub fn leave(&mut self, addr: Endpoint) {
        if let Some(pos) = self.interested.iter().position(|p| p.addr == addr) {
            let old = self.interested.remove(pos);
            if *old.allowed.borrow()
                && let Some(next) = self.interested.iter().find(|p| !*p.allowed.borrow())
            {
                next.allowed.send_replace(true);
            }
        }
    }

    pub fn congested(&self, slots: usize) -> bool {
        self.interested.len() > slots
    }

    pub fn rotate(&mut self, slots: usize, seed: bool) {
        let mut ranked = Vec::new();
        for (index, p) in self.interested.iter_mut().enumerate() {
            let down = p.traffic.down.load(Ordering::Relaxed);
            let up = p.traffic.up.load(Ordering::Relaxed);
            let score = if seed { up - p.up } else { down - p.down };
            ranked.push((index, score));
            p.down = down;
            p.up = up;
        }
        ranked.sort_by_key(|&(_, score)| std::cmp::Reverse(score));
        // Reserve one rotating slot for peers outside the regular set.
        let others = &ranked[slots - 1..];
        let count = self.interested.len();
        let optimistic = others
            .iter()
            .map(|&(i, _)| i)
            .min_by_key(|&i| (i + count - (self.rotation + 1) % count) % count)
            .unwrap();
        self.rotation = optimistic;
        for (rank, &(i, _)) in ranked.iter().enumerate() {
            let allow = rank < slots - 1 || i == optimistic;
            self.interested[i].allowed.send_if_modified(|old| {
                let changed = *old != allow;
                *old = allow;
                changed
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;

    #[test]
    fn upload_slots_reward_contribution_and_rotate_optimistically() {
        let mut uploads = Uploads::default();
        let peers: Vec<_> = (0..4).map(|_| Arc::new(Traffic::default())).collect();
        let slots: Vec<_> = peers
            .iter()
            .enumerate()
            .map(|(i, t)| uploads.join(Endpoint::Web(i), t.clone(), 2))
            .collect();
        let allowed = || slots.iter().map(|r| *r.borrow()).collect::<Vec<_>>();
        assert_eq!(allowed(), [true, true, false, false]);
        let mut tried = [false; 3];
        for _ in 0..3 {
            peers[3].down.fetch_add(50, Relaxed);
            uploads.rotate(2, false);
            let active = allowed();
            assert!(active[3]);
            assert_eq!(active.iter().filter(|v| **v).count(), 2);
            for i in 0..3 {
                tried[i] |= active[i];
            }
        }
        assert!(tried.into_iter().all(|v| v));
        peers[1].up.fetch_add(50, Relaxed);
        uploads.rotate(2, true);
        assert!(allowed()[1]);
    }

    #[test]
    fn delivery_accounts_for_pending_blocks_and_first_response() {
        let start = Instant::now();
        let mut window = Window::default();
        window.start(start);
        for n in 1..=10 {
            window.received(start + Duration::from_millis(n * 20));
        }
        assert_eq!(window.delivery(0).eta, Duration::from_millis(20));
        assert_eq!(window.delivery(4).eta, Duration::from_millis(100));
        assert!(!window.delivery(4).idle);
        window.idle();
        assert_eq!(window.delivery(0).eta, Duration::from_millis(20));
    }

    #[test]
    fn backup_prefers_shorter_eta_but_expires_when_peer_leaves() {
        let mut choice = None;
        let due = Instant::now();
        let mut retry = |n, ms, pending: bool, at| {
            BackupChoice::retry(
                &mut choice,
                Endpoint::Web(n),
                Delivery {
                    block: Duration::from_millis(ms),
                    eta: Duration::from_millis(ms),
                    idle: !pending,
                },
                at,
                due,
            )
        };
        let decide = retry(1, 120, false, due).unwrap();
        assert_eq!(retry(2, 20, false, due), Some(decide));
        assert_eq!(retry(3, 10, true, due), Some(decide));
        let fallback = retry(1, 120, false, decide).unwrap();
        assert_eq!(retry(2, 20, false, decide), None);
        assert!(fallback > decide && fallback <= due + Duration::from_millis(20));
        assert_eq!(retry(1, 120, false, fallback), None);
    }

    #[test]
    fn cold_window_grows_under_remote_limit() {
        let mut window = Window::default();
        let start = Instant::now();
        window.start(start);
        assert_eq!(window.target(), 16);
        for n in 1..=16 {
            window.received(start + Duration::from_millis(n));
        }
        assert_eq!(window.target(), 32);
        window.set_limit(1);
        window.set_limit(0);
        window.received(start + Duration::from_millis(201));
        assert_eq!(window.target(), 1);
        window.set_limit(usize::MAX);
        assert!((32..=128).contains(&window.target()));
    }

    #[test]
    fn isolated_delay_preserves_capacity_but_sustained_slowdown_shrinks_window() {
        let start = Instant::now();
        let mut window = Window::default();
        window.start(start);
        for n in 1..=20 {
            window.received(start + Duration::from_millis(n * 10));
        }
        let steady = window.target();
        window.received(start + Duration::from_millis(800));
        assert!(window.target() >= steady * 3 / 4);
        assert!(window.delivery(0).block < Duration::from_millis(20));
        for n in 1..=16 {
            window.received(start + Duration::from_millis(800 + n * 600));
        }
        assert_eq!(window.target(), 4);
        assert!(window.delivery(0).block > Duration::from_millis(500));
    }

    #[test]
    fn playback_reacts_immediately_to_slower_delivery() {
        let start = Instant::now();
        let mut window = Window {
            playback: true,
            ..Window::default()
        };
        window.start(start);
        for n in 1..=20 {
            window.received(start + Duration::from_millis(n * 10));
        }
        let steady = window.target();
        window.received(start + Duration::from_millis(800));
        assert_eq!(window.target(), (steady + 3 * 4).div_ceil(4));
        assert_eq!(window.delivery(0).block, Duration::from_micros(452_500));
    }

    #[test]
    fn slow_first_reply_extends_but_bounds_queue_time() {
        let mut window = Window::default();
        let start = Instant::now();
        window.start(start);
        window.received(start + Duration::from_secs(2));
        assert_eq!(window.horizon_ms, 1000);
        assert!(window.target() < INITIAL_WINDOW);
        for n in 1..=20 {
            window.received(start + Duration::from_millis(2000 + n * 10));
        }
        assert!((75..=MAX_WINDOW).contains(&window.target()));
    }

    #[test]
    fn adaptive_window_recovers_without_counting_idle_time() {
        let mut window = Window::default();
        let start = Instant::now();
        window.start(start);
        window.received(start + Duration::from_secs(1));
        let reduced = window.target;
        assert!(reduced < 64);
        window.idle();
        let restart = start + Duration::from_secs(60);
        window.start(restart);
        for n in 1..=200 {
            window.received(restart + Duration::from_millis(n));
        }
        assert!(window.target > reduced && window.target <= 128);
    }

    #[test]
    fn only_slower_peers_skip_ahead_within_the_near_window() {
        let delivery = Delivery {
            block: Duration::from_millis(125),
            eta: Duration::from_millis(200),
            idle: false,
        };
        let rate = 64 * BLOCK as u64;
        assert_eq!(delivery.playback_target(10..30, rate, 5), Some(17));
        assert_eq!(delivery.playback_target(10..30, rate, 8), None);
        assert_eq!(delivery.playback_target(10..15, rate, 5), None);
    }

    #[test]
    fn early_backup_only_for_the_start_of_an_unanswered_web_read() {
        let mut picker = Picker::new(3, Strategy::Sequential);
        picker.reset(&[true; 3], &[false; 3]);
        picker.reads.push(0..3);
        let pick = |p: &mut Picker, peer, index| {
            p.pick(
                Endpoint::Web(peer),
                None,
                &[true; 3],
                &[false; 3],
                |i| i == index,
                &mut None,
            )
            .map(|(i, _)| i)
        };
        for i in 0..3 {
            assert_eq!(pick(&mut picker, 0, i), Some(i));
        }
        for flight in picker.flights.values_mut() {
            flight.started -= READ_START_STALL;
            flight.progress -= READ_START_STALL;
        }
        assert_eq!(pick(&mut picker, 1, 2), None);
        picker.reads.push(1..2);
        picker.progressed(1);
        assert_eq!(pick(&mut picker, 1, 1), None);
        assert_eq!(pick(&mut picker, 1, 0), Some(0));
        picker.reads.push(2..3);
        assert_eq!(pick(&mut picker, 1, 2), None);
    }

    #[test]
    fn stalled_read_can_race_once_and_only_one_copy_writes() {
        let mut picker = Picker::new(2, Strategy::Sequential);
        let wanted = [true, true];
        let verified = [false, false];
        picker.reset(&wanted, &verified);
        picker.reads.push(0..1);
        let pick = |p: &mut Picker, addr| {
            p.pick(
                Endpoint::Web(addr),
                None,
                &wanted,
                &verified,
                |i| i == 0,
                &mut None,
            )
            .map(|(i, _)| i)
        };
        assert_eq!(pick(&mut picker, 0), Some(0));
        assert_eq!(pick(&mut picker, 1), None);
        picker.flights.get_mut(&0).unwrap().progress -= STALL;
        assert_eq!(pick(&mut picker, 0), None);
        assert_eq!(pick(&mut picker, 1), Some(0));
        picker.flights.get_mut(&0).unwrap().progress -= STALL;
        assert_eq!(pick(&mut picker, 2), None);
        assert!(picker.has_backups());
        assert!(picker.claim(0..1));
        assert!(!picker.claim(0..1));
        picker.finish(0, Endpoint::Web(0), false);
        assert!(!picker.claim(0..1));
        picker.finish(0, Endpoint::Web(1), false);
        assert_eq!(picker.free, 1);
        assert!(!picker.has_backups());
    }

    #[test]
    fn rarity_tracks_release_disconnect_and_changed_selection() {
        let mut p = Picker::new(3, Strategy::Rarest);
        let verified = [false; 3];
        p.reset(&[true; 3], &verified);
        for i in [0, 0, 1, 2, 2] {
            p.availability(i, true, true);
        }
        let addr = Endpoint::Ip("127.0.0.1:1".parse().unwrap());
        let pick = |p: &mut Picker, wanted: &[bool]| {
            p.pick(addr, None, wanted, &verified, |_| true, &mut None)
                .map(|(i, _)| i)
        };
        assert_eq!(pick(&mut p, &[true; 3]), Some(1));
        let wanted = [true, false, true];
        p.reset(&wanted, &verified);
        p.finish(1, addr, false);
        p.availability(0, false, true);
        assert_eq!(pick(&mut p, &wanted), Some(0));
        p.finish(0, addr, true);
        assert_eq!(pick(&mut p, &wanted), Some(0));
        assert_eq!(p.free, 1);
    }
}
