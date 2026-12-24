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

struct Window {
    next: usize,
    bytes: usize,
    expires: Instant,
    range: Range<usize>,
}

#[derive(Default)]
pub(super) struct Ahead {
    window: Option<Window>,
    pub generation: u64,
    pub limit: usize,
}

impl Ahead {
    pub fn observe(&mut self, l: &Layout, file: usize, start: usize, len: usize) {
        if self.limit == 0 {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        let now = Instant::now();
        let end = start + len;
        let f = &l.files[file];
        let bytes = match &self.window {
            Some(prev) if now < prev.expires && prev.next == start && start > f.offset => {
                prev.bytes.saturating_mul(2).max(len).min(self.limit)
            }
            _ => len.max(BLOCK).min(self.limit),
        };
        let stop = end.saturating_add(bytes).min(f.offset + f.length);
        let first = end.div_ceil(l.piece);
        self.window = Some(Window {
            next: end,
            bytes,
            expires: now + Duration::from_secs(2),
            range: first..stop.div_ceil(l.piece).min(first + 64),
        });
    }

    pub fn range(&self) -> Option<Range<usize>> {
        self.window
            .as_ref()
            .filter(|w| !w.range.is_empty() && w.expires > Instant::now())
            .map(|w| w.range.clone())
    }
    pub fn clear(&mut self) {
        self.window = None;
    }
}
