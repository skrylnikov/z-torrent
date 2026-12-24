//! Scheduling shared by wire peers and HTTP mirrors.
use super::*;
use network::Endpoint;
use std::ops::Range;
use tokio::sync::watch;
use torrent::Traffic;

const MAX_BACKUPS: usize = 8;
const STALL: Duration = Duration::from_millis(750);

struct Flight {
    first: Endpoint,
    second: Option<Endpoint>,
    progress: Instant,
    writing: bool,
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
}

impl Picker {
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

    fn release(&mut self, i: usize) {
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
        wanted: &[bool],
        verified: &[bool],
        available: impl Fn(usize) -> bool,
        retry: &mut Option<Instant>,
    ) -> Option<usize> {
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
        // A spare peer can rescue a stalled read even before the endgame.
        if urgent.is_none()
            && self.backups < MAX_BACKUPS
            && (!self.reads.is_empty() || !self.critical.is_empty() || tail)
        {
            let now = Instant::now();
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
                let at = flight.progress + STALL;
                if at <= now {
                    self.backups += 1;
                    flight.second = Some(addr);
                    flight.progress = now;
                    return Some(i);
                }
                *retry = Some(retry.map_or(at, |prev| at.min(prev)));
            }
        }
        let eligible = |&i: &usize| free(i) && !self.flights.contains_key(&i);
        let urgent = urgent
            .or_else(|| self.ahead.range().and_then(|mut r| r.find(eligible)))
            .or_else(|| self.priority.iter().find_map(|s| s.range().find(eligible)));
        let i = urgent.or_else(|| {
            self.background(wanted.len(), matches!(addr, Endpoint::Web(_)), |i| {
                free(i) && !self.flights.contains_key(&i)
            })
        })?;
        if urgent.is_none() {
            self.cursor = (i + 1) % wanted.len();
        }
        self.take(i);
        self.flights.insert(
            i,
            Flight {
                first: addr,
                second: None,
                progress: Instant::now(),
                writing: false,
            },
        );
        Some(i)
    }

    pub fn progressed(&mut self, i: usize) {
        if let Some(f) = self.flights.get_mut(&i) {
            f.progress = Instant::now();
        }
    }

    // Only one hash-verified copy can acquire the write, including batched I/O.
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
            if missing {
                self.release(i);
                self.cursor = i;
            }
        }
        missing
    }
}

// Target roughly half a second of replies. Start with the existing LAN burst
// and exclude periods with no outstanding requests from rate samples.
pub(super) struct Window {
    pub target: usize,
    start: Option<Instant>,
    blocks: usize,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            target: 64,
            start: None,
            blocks: 0,
        }
    }
}

impl Window {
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
        if ms >= 200 {
            let target = (2 + 500 * self.blocks / ms).clamp(4, 128);
            self.target = (self.target + target * 3).div_ceil(4);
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
    fn stalled_read_can_race_once_and_only_one_copy_writes() {
        let mut picker = Picker::new(2, Strategy::Sequential);
        let wanted = [true, true];
        let verified = [false, false];
        picker.reset(&wanted, &verified);
        picker.reads.push(0..1);
        let pick = |p: &mut Picker, addr| {
            p.pick(
                Endpoint::Web(addr),
                &wanted,
                &verified,
                |i| i == 0,
                &mut None,
            )
        };
        assert_eq!(pick(&mut picker, 0), Some(0));
        assert_eq!(pick(&mut picker, 1), None);
        picker.flights.get_mut(&0).unwrap().progress -= STALL;
        assert_eq!(pick(&mut picker, 0), None);
        assert_eq!(pick(&mut picker, 1), Some(0));
        picker.flights.get_mut(&0).unwrap().progress -= STALL;
        assert_eq!(pick(&mut picker, 2), None);
        assert!(picker.claim(0..1));
        assert!(!picker.claim(0..1));
        picker.finish(0, Endpoint::Web(0), false);
        assert!(!picker.claim(0..1));
        picker.finish(0, Endpoint::Web(1), false);
        assert_eq!(picker.free, 1);
        assert_eq!(picker.backups, 0);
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
        let pick =
            |p: &mut Picker, wanted: &[bool]| p.pick(addr, wanted, &verified, |_| true, &mut None);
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
