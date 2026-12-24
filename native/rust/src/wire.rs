use crate::{
    BLOCK, HASH, IO, PROTOCOL, Result,
    adaptive::Adaptive,
    io,
    meta::{Meta, field, int},
};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::time::{Duration, Instant};

const WINDOW: usize = 64;
const REQUEST: usize = 17;
const RESPONSE: usize = BLOCK + 13;
const BATCH: usize = 16;
const PARALLEL_THRESHOLD: usize = 8 * 1024 * 1024;

fn word(msg: &[u8], at: usize) -> usize {
    u32::from_be_bytes(msg[at..at + 4].try_into().unwrap()) as usize
}

fn put(msg: &mut [u8], at: usize, n: usize) {
    msg[at..at + 4].copy_from_slice(&(n as u32).to_be_bytes());
}

struct Peer {
    h: u64,
    input: Vec<u8>,
    start: usize,
    end: usize,
    max_message: usize,
}

impl Peer {
    fn open(h: u64, meta: &Meta, id: &[u8], seed: bool) -> Result<Self> {
        let mut msg = [0; 68];
        msg[..20].copy_from_slice(b"\x13BitTorrent protocol");
        let extended = seed && meta.layer.is_none();
        if extended {
            msg[25] = 16;
        }
        msg[28..48].copy_from_slice(&meta.swarm);
        msg[48..].copy_from_slice(id);
        io::send(h, &msg)?;
        if !io::read(h, &mut msg)? {
            return Err(IO);
        }
        if &msg[..20] != b"\x13BitTorrent protocol" || msg[28..48] != meta.swarm || &msg[48..] == id
        {
            return Err(PROTOCOL);
        }
        let bytes = meta.count.div_ceil(8);
        let max_message = (bytes + 1).max(BLOCK + 9);
        let mut input = vec![0; (max_message + 4).max(4 * RESPONSE)];
        put(&mut input, 0, bytes + 1);
        input[4] = 5;
        if seed {
            input[5..5 + bytes].fill(255);
            input[4 + bytes] <<= (8 - meta.count % 8) % 8;
        }
        io::send(h, &input[..bytes + 5])?;
        if extended && msg[25] & 16 != 0 {
            extension(
                h,
                0,
                format!(
                    "d1:md11:ut_metadatai1ee13:metadata_sizei{}ee",
                    meta.info.len()
                ),
                &[],
            )?;
        }
        Ok(Self {
            h,
            input,
            start: 0,
            end: 0,
            max_message,
        })
    }

    fn next(&mut self) -> Result<Option<&[u8]>> {
        loop {
            let available = self.end - self.start;
            if available >= 4 {
                let n = word(&self.input, self.start);
                if n > self.max_message {
                    return Err(PROTOCOL);
                }
                if available >= n + 4 {
                    let body = self.start + 4;
                    self.start = body + n;
                    if n == 0 {
                        continue;
                    }
                    return Ok(Some(&self.input[body..self.start]));
                }
            }
            if self.start != 0 {
                self.input.copy_within(self.start..self.end, 0);
                self.start = 0;
                self.end = available;
            }
            let n = io::read_some(self.h, &mut self.input[self.end..])?;
            if n == 0 {
                return if available == 0 { Ok(None) } else { Err(IO) };
            }
            self.end += n;
        }
    }

    fn next_is_request(&self) -> bool {
        let rest = &self.input[self.start..self.end];
        rest.len() >= REQUEST && rest.starts_with(&[0, 0, 0, 13, 6])
    }
}

fn extension(h: u64, id: u8, dict: String, payload: &[u8]) -> Result<()> {
    let mut msg = Vec::with_capacity(6 + dict.len() + payload.len());
    msg.extend_from_slice(&((2 + dict.len() + payload.len()) as u32).to_be_bytes());
    msg.extend_from_slice(&[20, id]);
    msg.extend_from_slice(dict.as_bytes());
    msg.extend_from_slice(payload);
    io::send(h, &msg)
}

#[cfg(feature = "bench")]
thread_local! {
    static SCAN_NS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(feature = "bench")]
#[unsafe(no_mangle)]
extern "C" fn zt_bench_seed_scan_ns() -> u64 {
    SCAN_NS.with(|ns| ns.get())
}

pub fn verify(m: &Meta, data: &[u8]) -> Result<()> {
    #[cfg(feature = "bench")]
    let start = std::time::Instant::now();
    let workers = if data.len() < PARALLEL_THRESHOLD || m.count < 2 {
        1
    } else {
        std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(4)
    };
    let stride = m.count.div_ceil(workers);
    let check = |first: usize| (first..(first + stride).min(m.count)).all(|i| m.verify(i, data));
    let valid = std::thread::scope(|scope| {
        let mut jobs = Vec::new();
        for first in (stride..m.count).step_by(stride) {
            match std::thread::Builder::new().spawn_scoped(scope, move || check(first)) {
                Ok(job) => jobs.push(job),
                Err(_) if !check(first) => return false,
                Err(_) => {}
            }
        }
        check(0) && jobs.into_iter().all(|job| job.join().unwrap_or(false))
    });
    if !valid {
        return Err(HASH);
    }
    #[cfg(feature = "bench")]
    SCAN_NS.with(|ns| ns.set(start.elapsed().as_nanos() as u64));
    Ok(())
}

pub fn serve(h: u64, m: &Meta, id: &[u8], data: &[u8]) -> Result<()> {
    let mut peer = Peer::open(h, m, id, true)?;
    let mut interested = false;
    let mut remote = 0;
    let mut batch = vec![0; BATCH * RESPONSE];
    let mut used = 0;
    while let Some(msg) = peer.next()? {
        match msg {
            [2] => {
                if !interested {
                    io::send(h, &[0, 0, 0, 1, 1])?;
                }
                interested = true;
            }
            [3] => interested = false,
            [20, 0, dict @ ..] => {
                remote = field(dict, b"m")
                    .and_then(|map| int(map, b"ut_metadata"))
                    .and_then(|v| u8::try_from(v).ok())
                    .unwrap_or(0);
            }
            [20, 1, dict @ ..] if m.layer.is_none() => {
                let piece = int(dict, b"piece").ok_or(PROTOCOL)?;
                if remote == 0
                    || int(dict, b"msg_type") != Some(0)
                    || piece >= m.info.len().div_ceil(BLOCK)
                {
                    return Err(PROTOCOL);
                }
                let start = piece * BLOCK;
                let reply = format!(
                    "d8:msg_typei1e5:piecei{piece}e10:total_sizei{}ee",
                    m.info.len()
                );
                extension(
                    h,
                    remote,
                    reply,
                    &m.info[start..(start + BLOCK).min(m.info.len())],
                )?;
            }
            [6, ..] => {
                if msg.len() != 13 || !interested {
                    return Err(PROTOCOL);
                }
                let (i, offset, len) = (word(msg, 1), word(msg, 5), word(msg, 9));
                if i >= m.count || !(1..=BLOCK).contains(&len) || offset + len > m.len(i) {
                    return Err(PROTOCOL);
                }
                let start = i * m.piece + offset;
                let response = &mut batch[used..];
                put(response, 0, len + 9);
                response[4] = 7;
                response[5..13].copy_from_slice(&msg[1..9]);
                response[13..13 + len].copy_from_slice(&data[start..start + len]);
                used += 13 + len;
                // Never wait for another request with an unsent reply.
                if batch.len() - used < RESPONSE || !peer.next_is_request() {
                    io::send(h, &batch[..used])?;
                    used = 0;
                }
            }
            [2, ..] => return Err(PROTOCOL),
            _ => {}
        }
    }
    Ok(())
}

struct Window {
    first: usize,
    next: usize,
    received: [bool; WINDOW],
}

impl Window {
    fn request(&mut self, h: u64, m: &Meta, bits: &[u8], resend: bool) -> Result<()> {
        let mut batch = [0; WINDOW * REQUEST];
        let mut n = 0;
        let per = m.piece.div_ceil(BLOCK);
        let mut cursor = if resend { self.first } else { self.next };
        while cursor < self.first + WINDOW {
            let i = cursor / per;
            let offset = cursor % per * BLOCK;
            if i >= m.count || bits[i / 8] & (128 >> (i % 8)) == 0 || offset >= m.len(i) {
                break;
            }
            if !self.received[cursor % WINDOW] {
                put(&mut batch, n, 13);
                batch[n + 4] = 6;
                put(&mut batch, n + 5, i);
                put(&mut batch, n + 9, offset);
                put(&mut batch, n + 13, (m.len(i) - offset).min(BLOCK));
                n += REQUEST;
            }
            cursor += 1;
        }
        self.next = cursor;
        if n > 0 {
            io::send(h, &batch[..n])?;
        }
        Ok(())
    }

    fn accept(&mut self, m: &Meta, msg: &[u8], out: &mut Output) -> Result<()> {
        if msg.len() <= 9 {
            return Err(PROTOCOL);
        }
        let (i, offset) = (word(msg, 1), word(msg, 5));
        if i >= m.count
            || offset >= m.len(i)
            || !offset.is_multiple_of(BLOCK)
            || msg.len() - 9 != (m.len(i) - offset).min(BLOCK)
        {
            return Err(PROTOCOL);
        }
        let per = m.piece.div_ceil(BLOCK);
        let block = i * per + offset / BLOCK;
        if !(self.first..self.next).contains(&block) || self.received[block % WINDOW] {
            return Err(PROTOCOL);
        }
        let start = (i - out.submitted) * m.piece + offset;
        out.remaining[start..start + msg.len() - 9].copy_from_slice(&msg[9..]);
        self.received[block % WINDOW] = true;
        // Only verify the contiguous prefix even when replies arrive out of order.
        while self.first < self.next && self.received[self.first % WINDOW] {
            let index = self.first / per;
            let end = (self.first % per + 1) * BLOCK >= m.len(index);
            self.received[self.first % WINDOW] = false;
            self.first += 1;
            if end {
                out.submit(m)?;
            }
        }
        Ok(())
    }
}

struct CheckWorker<'a> {
    pieces: SyncSender<(usize, &'a [u8])>,
    results: Receiver<Result<Duration>>,
}

fn check(m: &Meta, i: usize, piece: &[u8]) -> Result<Duration> {
    let start = Instant::now();
    if !m.verify_piece(i, piece) {
        return Err(HASH);
    }
    Ok(start.elapsed())
}

impl CheckWorker<'_> {
    fn verified(&self, wait: bool) -> Result<Option<Duration>> {
        let result = if wait {
            self.results.recv().map_err(|_| IO)?
        } else {
            match self.results.try_recv() {
                Ok(ok) => ok,
                Err(TryRecvError::Empty) => return Ok(None),
                Err(TryRecvError::Disconnected) => return Err(IO),
            }
        };
        result.map(Some)
    }
}

struct Output<'a> {
    remaining: &'a mut [u8],
    submitted: usize,
    confirmed: usize,
    workers: Vec<CheckWorker<'a>>,
    adaptive: Adaptive,
}

impl<'a> Output<'a> {
    fn submit(&mut self, m: &Meta) -> Result<()> {
        // Retire only complete, contiguous pieces. Reordered blocks beyond this
        // prefix stay in the writable suffix, disjoint from all worker borrows.
        let (piece, rest) = std::mem::take(&mut self.remaining).split_at_mut(m.len(self.submitted));
        self.remaining = rest;
        if !self.workers.is_empty() {
            self.workers[self.submitted % self.workers.len()]
                .pieces
                .send((self.submitted, piece))
                .map_err(|_| HASH)?;
        } else if self.adaptive.enabled() {
            let elapsed = check(m, self.submitted, piece)?;
            self.adaptive.record(piece.len(), elapsed);
        } else if !m.verify_piece(self.submitted, piece) {
            return Err(HASH);
        }
        self.submitted += 1;
        Ok(())
    }

    fn confirm(&mut self, h: u64, m: &Meta, wait: bool) -> Result<()> {
        // Drain in submission order so a slow or failed check cannot be skipped.
        while self.confirmed < self.submitted {
            if !self.workers.is_empty() {
                let worker = &self.workers[self.confirmed % self.workers.len()];
                let Some(elapsed) = worker.verified(wait)? else {
                    break;
                };
                self.adaptive.record(m.len(self.confirmed), elapsed);
            }
            if self.confirmed + 1 < m.count {
                let mut have = [0, 0, 0, 5, 4, 0, 0, 0, 0];
                put(&mut have, 5, self.confirmed);
                io::send(h, &have)?;
            }
            self.confirmed += 1;
        }
        Ok(())
    }

    fn adjust(
        &mut self,
        h: u64,
        m: &Meta,
        spawn: &mut impl FnMut() -> Option<CheckWorker<'a>>,
    ) -> Result<()> {
        let target = self.adaptive.target(Instant::now(), self.workers.len());
        if target == self.workers.len() {
            return Ok(());
        }
        // Drain before changing the round-robin divisor, including when a spawn fails.
        self.confirm(h, m, true)?;
        self.workers.truncate(target);
        while self.workers.len() < target {
            let Some(worker) = spawn() else {
                self.adaptive.cap(self.workers.len());
                break;
            };
            self.workers.push(worker);
        }
        #[cfg(feature = "bench")]
        if std::env::var_os("ZT_BENCH_WORKERS").is_some() {
            eprintln!("workers {} {}", self.confirmed, self.workers.len());
        }
        self.adaptive.reset(Instant::now());
        Ok(())
    }
}

pub fn download(h: u64, m: &Meta, id: &[u8], data: &mut [u8]) -> Result<()> {
    let mut peer = Peer::open(h, m, id, false)?;
    std::thread::scope(|scope| {
        let limit = if m.size >= PARALLEL_THRESHOLD && m.count > 1 && m.piece >= BLOCK {
            std::thread::available_parallelism()
                .map_or(0, |cores| cores.get() - 1)
                .min(m.count)
        } else {
            0
        };
        let mut out = Output {
            remaining: data,
            submitted: 0,
            confirmed: 0,
            workers: Vec::new(),
            adaptive: Adaptive::new(Instant::now(), limit),
        };
        receive(&mut peer, m, &mut out, || {
            let capacity = (2 * 1024 * 1024 / m.piece).clamp(1, 16);
            let (pieces, work) = mpsc::sync_channel::<(usize, &[u8])>(capacity);
            let (done, results) = mpsc::channel();
            std::thread::Builder::new()
                .spawn_scoped(scope, move || {
                    for (i, piece) in work {
                        let result = check(m, i, piece);
                        if done.send(result).is_err() || result.is_err() {
                            break;
                        }
                    }
                })
                .ok()?;
            Some(CheckWorker { pieces, results })
        })
    })
}

fn receive<'a>(
    peer: &mut Peer,
    m: &Meta,
    out: &mut Output<'a>,
    mut spawn: impl FnMut() -> Option<CheckWorker<'a>>,
) -> Result<()> {
    let h = peer.h;
    let mut bits = vec![0; m.count.div_ceil(8)];
    let mut window = Window {
        first: 0,
        next: 0,
        received: [false; WINDOW],
    };
    let mut choked = true;
    io::send(h, &[0, 0, 0, 1, 2])?;
    while let Some(msg) = peer.next()? {
        let mut resend = false;
        match msg {
            [0] => choked = true,
            [1] => {
                resend = choked;
                choked = false;
            }
            [2] | [3] => {}
            [4, ..] if msg.len() == 5 && word(msg, 1) < m.count => {
                let i = word(msg, 1);
                bits[i / 8] |= 128 >> (i % 8);
            }
            [5, rest @ ..] if rest.len() == bits.len() => bits.copy_from_slice(rest),
            [0..=5, ..] => return Err(PROTOCOL),
            [7, ..] => window.accept(m, msg, out)?,
            _ => {}
        }
        if !choked && (msg[0] != 7 || window.next - window.first <= WINDOW / 2) {
            window.request(h, m, &bits, resend)?;
        }
        // With no further replies expected, flush HAVE before waiting on the peer.
        let before = out.confirmed;
        out.confirm(h, m, choked || window.first == window.next)?;
        if out.confirmed == m.count {
            return Ok(());
        }
        if out.confirmed != before && out.submitted < m.count && out.adaptive.enabled() {
            out.adjust(h, m, &mut spawn)?;
        }
    }
    Err(IO)
}
