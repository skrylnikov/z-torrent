use super::*;
use std::ops::Range;

// Inclusive on the public API. None overrides the file selection with a gap.
#[derive(Clone, Copy, serde::Serialize, Deserialize)]
pub(super) struct Span {
    pub start: usize,
    pub end: usize,
    pub priority: Option<u32>,
}

impl Span {
    pub fn range(self) -> Range<usize> {
        self.start..self.end + 1
    }
}

pub(super) fn replace(spans: &mut Vec<Span>, new: Span) -> Result<()> {
    let mut next = Vec::new();
    for &old in spans.iter() {
        if old.end < new.start || old.start > new.end {
            next.push(old);
            continue;
        }
        if old.start < new.start {
            next.push(Span {
                end: new.start - 1,
                ..old
            });
        }
        if old.end > new.end {
            next.push(Span {
                start: new.end + 1,
                ..old
            });
        }
    }
    next.push(new);
    next.sort_unstable_by_key(|s| s.start);
    let mut merged: Vec<Span> = Vec::new();
    for span in next {
        if let Some(last) = merged.last_mut()
            && last.end + 1 == span.start
            && last.priority == span.priority
        {
            last.end = span.end;
        } else {
            merged.push(span);
        }
    }
    ensure!(merged.len() <= 1024, "too many piece ranges");
    *spans = merged;
    Ok(())
}

const NEAR_SECONDS: usize = 10;
const PLAYBACK_SECONDS: usize = 60;

pub(super) fn playback_bytes(rate: u32) -> usize {
    (rate as usize).saturating_mul(PLAYBACK_SECONDS)
}

struct Window {
    media_rate: Option<u32>,
    next: usize,
    observed: Instant,
    since: Instant,
    prefetch_at: Instant,
    start: usize,
    piece: usize,
    near_end: usize,
    bytes: usize,
    expires: Instant,
    range: Range<usize>,
}

#[derive(Default)]
pub(super) struct Ahead {
    window: Option<Window>,
    pub generation: u64,
    pub limit: usize,
    pub rebuffer_ms: u32,
    pub playback_bps: Option<u32>,
}

impl Ahead {
    pub fn media_rate(&self) -> Option<u32> {
        let w = self.window.as_ref()?;
        w.media_rate.filter(|_| w.expires > Instant::now())
    }

    pub fn rate(&self) -> Option<u32> {
        self.media_rate().or(self.playback_bps)
    }

    pub fn refill_ms(&self) -> u32 {
        if self.media_rate().is_some() {
            2000
        } else {
            self.rebuffer_ms
        }
    }

    pub fn observe(
        &mut self,
        l: &Layout,
        file: usize,
        start: usize,
        len: usize,
        media: Option<&mut api::Playback>,
        probe: Option<Range<usize>>,
    ) {
        if self.limit == 0 {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        let now = Instant::now();
        let end = start + len;
        let f = &l.files[file];
        let media_rate = media.map(|reader| {
            reader.generation = Some(self.generation);
            reader.rate
        });
        let playback = media_rate.or(self.playback_bps);
        let bytes = if let Some(rate) = media_rate {
            playback_bytes(rate)
        } else if let Some(rate) = self.playback_bps {
            playback_bytes(rate).min(self.limit)
        } else {
            match &self.window {
                Some(prev) if now < prev.expires && prev.next == start && start > f.offset => {
                    prev.bytes.saturating_mul(2).max(len).min(self.limit)
                }
                _ => len.max(BLOCK).min(self.limit),
            }
        };
        let stop = end.saturating_add(bytes).min(f.offset + f.length);
        let first = end.div_ceil(l.piece);
        let last = stop.div_ceil(l.piece);
        let last = if playback.is_some() {
            last
        } else {
            last.min(first.saturating_add(64))
        };
        let previous = self.window.as_ref().filter(|w| {
            now < w.expires && start > f.offset && (w.next == start || w.start == start)
        });
        let probe = probe
            .map(|span| span.start.max(end)..span.end)
            .filter(|span| !span.is_empty() && span.len() <= self.limit);
        let range = probe.as_ref().map_or(first..last, |span| {
            span.start / l.piece..span.end.div_ceil(l.piece)
        });
        self.window = Some(Window {
            media_rate,
            since: previous.map_or(now, |w| w.since),
            prefetch_at: previous
                .filter(|w| w.media_rate == media_rate)
                .map_or(now, |w| w.prefetch_at),
            next: end,
            observed: now,
            start,
            piece: l.piece,
            near_end: playback
                .filter(|_| probe.is_none())
                .map_or(usize::MAX, |rate| {
                    end.saturating_add((rate as usize).saturating_mul(NEAR_SECONDS))
                        .div_ceil(l.piece)
                }),
            bytes,
            expires: now + Duration::from_secs(2),
            range,
        });
    }

    pub fn sequential(&self, start: usize) -> bool {
        self.refill_ms() > 0
            && self.window.as_ref().is_some_and(|w| {
                w.next == start
                    && w.expires > Instant::now()
                    && w.since.elapsed() >= Duration::from_secs(1)
            })
    }

    pub fn refill(&mut self, down: u64) -> Option<(Range<usize>, Instant)> {
        let rate = u64::from(self.rate()?);
        let budget = self.refill_ms();
        let w = self.window.as_mut()?;
        if down == 0 || down >= rate || w.range.is_empty() {
            return None;
        }
        // Cover the shortfall over the next near window, bounded by what
        // the connection can supply within the caller's pause budget.
        let bytes = ((rate - down) * NEAR_SECONDS as u64)
            .min(down * u64::from(budget) / 1000)
            .min(w.bytes as u64);
        let stop = w
            .next
            .saturating_add(bytes as usize)
            .div_ceil(w.piece)
            .min(w.range.end);
        if stop <= w.range.start {
            return None;
        }
        let until = Instant::now() + Duration::from_millis(u64::from(budget));
        w.expires = w.expires.max(until);
        Some((w.range.start..stop, until))
    }

    // A slow piece may take longer than the idle read-ahead TTL. ReadPriority
    // clears this window on cancellation and a completed read refreshes it.
    pub fn wait_for_media(&mut self) {
        if let Some(window) = &mut self.window {
            window.expires = Instant::now() + Duration::from_secs(60);
        }
    }

    pub fn range(&self) -> Option<Range<usize>> {
        self.window
            .as_ref()
            .filter(|w| !w.range.is_empty() && w.expires > Instant::now())
            .map(|w| w.range.clone())
    }

    pub fn near(&self) -> Option<Range<usize>> {
        let range = self.range()?;
        Some(range.start..range.end.min(self.window.as_ref()?.near_end))
    }

    // Share one prefetch budget across all peers. A partial first piece
    // still has to be verified before it counts toward the playback buffer.
    pub fn prefetch_slot(
        &mut self,
        verified: &[bool],
        now: Instant,
    ) -> Option<(Instant, Duration)> {
        let w = self.window.as_mut()?;
        let rate = w.media_rate.or(self.playback_bps)?;
        if now >= w.expires
            || w.near_end >= w.range.end
            || !verified[w.next / w.piece..w.near_end].iter().all(|&v| v)
        {
            w.prefetch_at = now;
            return None;
        }
        let interval = Duration::from_secs_f64(0.8 * w.piece as f64 / f64::from(rate));
        Some((w.prefetch_at.min(w.expires), interval))
    }

    pub fn prefetch_started(&mut self, next: Instant) {
        if let Some(w) = &mut self.window {
            w.prefetch_at = next;
        }
    }

    pub fn distant(&self) -> Option<Range<usize>> {
        self.rate()?;
        let range = self.range()?;
        Some(range.start.max(self.window.as_ref()?.near_end)..range.end)
    }

    pub fn deadlines(&self, now: Instant) -> Option<impl Iterator<Item = (usize, Instant)> + '_> {
        let rate = self.rate()?;
        let w = self.window.as_ref().filter(|w| w.expires > now)?;
        Some((w.range.start..w.range.end.min(w.near_end)).map(move |i| {
            let distance = i * w.piece - w.start;
            (
                i,
                w.observed + Duration::from_secs_f64(distance as f64 / rate as f64),
            )
        }))
    }

    pub fn clear(&mut self) {
        self.window = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playback_window(now: Instant) -> Ahead {
        Ahead {
            playback_bps: Some(1000),
            rebuffer_ms: 5000,
            window: Some(Window {
                media_rate: None,
                next: 100,
                since: now,
                prefetch_at: now,
                observed: now,
                start: 0,
                piece: 100,
                near_end: 101,
                bytes: 60000,
                expires: now + Duration::from_secs(2),
                range: 1..601,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn prefetch_requires_contiguous_verified_data_and_an_active_rate() {
        let now = Instant::now();
        let mut ahead = playback_window(now);
        let mut verified = [true; 601];
        verified[50] = false;
        assert_eq!(ahead.prefetch_slot(&verified, now), None);
        verified[50] = true;
        let interval = Duration::from_millis(80);
        let due = now + interval;
        // A failed buffer reservation must leave the same slot available.
        for _ in 0..2 {
            assert_eq!(ahead.prefetch_slot(&verified, now), Some((now, interval)));
        }
        ahead.prefetch_started(due);
        assert_eq!(ahead.prefetch_slot(&verified, now), Some((due, interval)));
        ahead.playback_bps = None;
        assert_eq!(ahead.prefetch_slot(&verified, due), None);
        let window = ahead.window.as_mut().unwrap();
        window.media_rate = Some(1000);
        window.next = 99;
        let expires = due + Duration::from_millis(10);
        window.expires = expires;
        verified[0] = false;
        assert_eq!(ahead.prefetch_slot(&verified, due), None);
        verified[0] = true;
        assert_eq!(ahead.prefetch_slot(&verified, due), Some((due, interval)));
        ahead.prefetch_started(due + interval);
        assert_eq!(
            ahead.prefetch_slot(&verified, due),
            Some((expires, interval))
        );
        assert_eq!(ahead.prefetch_slot(&verified, expires), None);
    }

    #[test]
    fn refill_covers_near_shortfall_within_time_and_file_limits() {
        let mut ahead = playback_window(Instant::now());
        assert!(!ahead.sequential(0));
        assert!(!ahead.sequential(100));
        ahead.window.as_mut().unwrap().since -= Duration::from_secs(1);
        assert!(ahead.sequential(100));
        assert!(ahead.refill(0).is_none());
        assert!(ahead.refill(1000).is_none());
        assert!(ahead.refill(2000).is_none());
        assert_eq!(ahead.refill(750).unwrap().0, 1..26);
        assert_eq!(ahead.refill(200).unwrap().0, 1..11);
        ahead.window.as_mut().unwrap().range.end = 4;
        assert_eq!(ahead.refill(750).unwrap().0, 1..4);
        ahead.clear();
        assert!(!ahead.sequential(100));
    }
}
