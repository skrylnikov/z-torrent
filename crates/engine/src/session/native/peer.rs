use super::*;
use crate::meta::{field, int};
use bytes::{Buf, BufMut, Bytes, BytesMut};
use mse::Stream;
use std::sync::atomic::Ordering::Relaxed;
use torrent::Traffic;

mod availability;
mod handshake;
mod metadata;
mod pipeline;

use availability::RemotePieces;
use handshake::hello;
pub(super) use handshake::{Features, connect, handshake};
pub(super) use metadata::{fetch_metadata, metadata_on};
pub(super) use pipeline::Partial;
use pipeline::Pipeline;
#[cfg(feature = "bench")]
pub(super) use pipeline::{Piece, Verified};

fn word(msg: &[u8], start: usize) -> usize {
    u32::from_be_bytes(msg[start..start + 4].try_into().unwrap()) as usize
}

// Keep partial frames across select! cancellation. A single socket read usually
// satisfies several block replies or a whole window of requests.
async fn next(
    socket: &mut Stream,
    input: &mut BytesMut,
    max: usize,
    read_ahead: usize,
) -> Result<Bytes> {
    loop {
        let missing = if input.len() >= 4 {
            let n = word(input, 0);
            ensure!(n <= max, "oversized frame");
            if input.len() >= 4 + n {
                input.advance(4);
                if n == 0 {
                    continue;
                }
                return Ok(input.split_to(n).freeze());
            }
            4 + n - input.len()
        } else {
            0
        };
        // Grow partial frames in bounded steps, even for large bitfields.
        input.reserve(read_ahead.max(missing.min(64 << 10)));
        ensure!(socket.read_buf(input).await? > 0, "peer disconnected");
    }
}

fn extension(out: &mut Vec<u8>, id: u8, dict: &[u8], payload: &[u8]) {
    out.put_u32((2 + dict.len() + payload.len()) as u32);
    out.extend_from_slice(&[20, id]);
    out.extend_from_slice(dict);
    out.extend_from_slice(payload);
}

fn extension_id(dict: &[u8], key: &[u8]) -> Option<u8> {
    u8::try_from(int(field(dict, b"m")?, key)?)
        .ok()
        .filter(|n| *n != 0)
}

struct Inbound<'a>(&'a AtomicUsize);

impl<'a> Inbound<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Relaxed);
        Self(count)
    }
}

impl Drop for Inbound<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Relaxed);
    }
}

pub(super) struct Connection {
    pub torrent: Arc<Torrent>,
    pub addr: network::Endpoint,
}
impl Drop for Connection {
    fn drop(&mut self) {
        let mut p = self.torrent.progress.lock();
        p.uploads.leave(self.addr);
        if let Some(seed) = &mut p.super_seed {
            seed.leave(self.addr);
        }
        if let Some(stats) = p.peers.remove(&self.addr)
            && !matches!(self.addr, network::Endpoint::Web(_))
        {
            let count = self.torrent.store.layout.count();
            if count > 0 && stats.pieces.load(Relaxed) == count {
                self.torrent
                    .diagnostics
                    .disconnected_seeds
                    .fetch_add(1, Relaxed);
            }
            self.torrent.events.push(
                self.torrent.id,
                "peer_disconnected",
                json!({"addr":self.addr.to_string(),"transport":stats.transport}),
            );
        }
        self.torrent.pex.remove(self.addr);
        drop(p);
        self.torrent.work.notify_waiters();
    }
}

pub(super) async fn exchange(
    n: &Native,
    t: Arc<Torrent>,
    mut socket: Stream,
    addr: network::Endpoint,
    link: (Id20, Features),
    outgoing: bool,
) -> Result<()> {
    let (
        swarm,
        Features {
            extended: ext,
            fast,
        },
    ) = link;
    // Outbound IP connections already hold a slot from before dialing.
    let _slot = if outgoing {
        None
    } else {
        Some(n.peer_slots.try_acquire()?)
    };
    let mut rights = fast::Fast::default();
    let mut pipe = Pipeline::new(n, &t.store.layout);
    let traffic = Arc::new(Traffic {
        transport: socket.transport(),
        incoming: !outgoing && matches!(addr, network::Endpoint::Ip(_)),
        mse: socket.swarm.is_some(),
        fast,
        window: AtomicUsize::new(pipe.target()),
        ..Default::default()
    });
    let index = torrent::TRANSPORTS
        .iter()
        .position(|&name| name == traffic.transport)
        .context("unknown peer transport")?;
    let transport = &t.diagnostics.transports[index];
    let l = &t.store.layout;
    let mut remote_pieces = RemotePieces::new(&t, &traffic, addr);
    let super_seeding;
    // Waiting peers usually send only a bitfield and a few control messages.
    let mut out = Vec::with_capacity(256);
    let mut last_payload = Instant::now();
    let mut interested;
    let mut partial;
    let mut dont_have = None;
    let mut have = t.have.subscribe();
    {
        let mut p = t.progress.lock();
        ensure!(
            p.peers.len() < p.budget.grant && !p.peers.contains_key(&addr),
            "peer limit"
        );
        p.peers.insert(addr, traffic.clone());
        if t.store.read_only {
            n.busy_seeds.lock().insert(t.id);
        }
        transport.connections.fetch_add(1, Relaxed);
        if outgoing {
            &t.diagnostics.outgoing
        } else {
            &t.diagnostics.incoming
        }
        .fetch_add(1, Relaxed);
        t.events.push(
            t.id,
            "peer_connected",
            json!({"addr":addr.to_string(),"transport":traffic.transport}),
        );
        super_seeding = p.super_seed.is_some();
        if super_seeding {
            if fast {
                out.extend_from_slice(&[0, 0, 0, 1, 15]);
            } else {
                out.put_u32((p.bits.len() + 1) as u32);
                out.push(5);
                out.resize(out.len() + p.bits.len(), 0);
            }
        } else if fast && (p.bytes == 0 || p.bytes == l.size) {
            out.extend_from_slice(&[0, 0, 0, 1, if p.bytes == 0 { 15 } else { 14 }]);
        } else {
            out.put_u32((p.bits.len() + 1) as u32);
            out.push(5);
            out.extend_from_slice(&p.bits);
        }
        interested = !p.finished();
        partial = p.partial_seed(l);
    }
    let _inbound = match addr {
        network::Endpoint::Ip(remote) if !outgoing && ports::external(remote.ip()) => {
            let index = usize::from(traffic.transport == "utp");
            n.public_incoming.fetch_or(1 << index, Relaxed);
            Some(Inbound::new(&n.live_incoming[index]))
        }
        _ => None,
    };
    let _guard = Connection {
        torrent: t.clone(),
        addr,
    };
    let mut pex = match addr {
        network::Endpoint::Ip(ip) if n.pex && !l.private => Some(pex::Exchange::new(
            &t.pex,
            ip,
            outgoing,
            socket.transport() == "utp",
        )),
        _ => None,
    };
    if !outgoing && matches!(addr, network::Endpoint::Ip(_)) {
        hello(
            &mut socket,
            swarm,
            n.id,
            swarm == l.hash && l.other_swarm().is_some(),
        )
        .await?;
    }
    let hole = ext && n.utp.is_some() && pex.is_some();
    if ext {
        let extra = match &mut pex {
            Some(p) if hole => {
                p.enable_holepunch();
                "12:ut_holepunchi3e6:ut_pexi2e"
            }
            Some(_) => "6:ut_pexi2e",
            None => "",
        };
        extension(
            &mut out,
            0,
            format!(
                "d1:md11:lt_donthavei4e11:ut_metadatai1e{extra}e13:metadata_sizei{}e1:pi{}e{}e",
                l.info.len(),
                n.announce,
                if partial { "11:upload_onlyi1e" } else { "" }
            )
            .as_bytes(),
            &[],
        );
    }
    if interested {
        out.extend_from_slice(&[0, 0, 0, 1, 2]);
    }
    let mut input = BytesMut::new();
    let mut remote = None;
    let mut choked = true;
    let mut can_serve = false;
    let mut slot: Option<tokio::sync::watch::Receiver<bool>> = None;
    let mut refill = false;
    #[cfg(feature = "bench")]
    let mut sent = Vec::new();
    let mut upload = 0;
    let mut pex_dirty = false;
    let mut got_field = false;
    let mut grant_pending = fast && !super_seeding;
    let mut offered = None;
    // A peer with no pieces may omit its initial bitfield.
    let offer_deadline = tokio::time::Instant::now() + Duration::from_millis(250);
    let mut offer_ready = false;
    let mut refresh_offer = false;
    let mut first_block_deadline = None;
    let mut retire = std::pin::pin!(traffic.retire.cancelled());
    // Keep the notification across select iterations. A simultaneous HAVE
    // must not discard a reader's wake-up while an idle peer advertises it.
    let mut work = std::pin::pin!(t.work.notified());
    loop {
        if super_seeding && (got_field || offer_ready) && refresh_offer {
            refresh_offer = false;
            let mut p = t.progress.lock();
            let Some(seed) = &mut p.super_seed else {
                return Ok(());
            };
            let next = seed.offer(addr, &remote_pieces.bits, offered);
            if let Some(i) = next
                && offered != next
            {
                out.put_u32(5);
                out.push(4);
                out.put_u32(i as u32);
            }
            offered = next;
        }
        let changed = t.pex.changed.notified();
        if pex_dirty {
            if let Some((id, body)) = pex.as_mut().and_then(|p| p.update(Instant::now())) {
                extension(&mut out, id, &body, &[]);
            }
            pex_dirty = false;
        }
        let pex_enabled = pex.as_ref().is_some_and(pex::Exchange::enabled);
        let next_pex = pex.as_ref().and_then(|p| p.next);
        let allowed = slot.as_mut().is_some_and(|s| *s.borrow_and_update());
        if can_serve != allowed {
            can_serve = allowed;
            out.extend_from_slice(&[0, 0, 0, 1, u8::from(allowed)]);
        }
        // Give an immediately unchoked peer its normal selection order before
        // offering the smaller allowed-fast set for periods of contention.
        if grant_pending && slot.is_some() {
            grant_pending = false;
            rights.grant(&mut out, addr, swarm, l.count());
        }
        if refill && (!choked || !rights.allowed.is_empty()) {
            pipe.request(&t, addr, &remote_pieces.bits, &mut rights, choked, &mut out);
            refill = false;
        }
        if pipe.draining && pipe.pending == 0 && pipe.checks.is_empty() && !pipe.has_batch() {
            return Ok(());
        }
        // Coalesce requests already in the current read without waiting on the socket.
        let batch_more = upload > 0
            && upload < 256 << 10
            && input.len() >= 17
            && input.starts_with(&[0, 0, 0, 13, 6])
            && n.up.rate().is_none_or(|rate| {
                // Keep limited writes within roughly two milliseconds of payload.
                word(&input, 13) <= (rate.get() as usize / 500).saturating_sub(upload)
            });
        if !out.is_empty() && !batch_more {
            if upload > 0 && n.up.rate().is_some() {
                n.up.charge(upload).await;
            }
            timeout(Duration::from_secs(30), socket.send_in_place(&mut out)).await??;
            out.clear();
            if upload > 0 {
                #[cfg(feature = "bench")]
                if let Some(trace) = &t.upload_trace {
                    trace.lock().append(&mut sent);
                }
                t.uploaded.fetch_add(upload as u64, Relaxed);
                t.meter.record(0, upload);
                transport.meter.record(0, upload);
                transport.up.fetch_add(upload as u64, Relaxed);
                t.events.traffic();
                last_payload = Instant::now();
                traffic.up.fetch_add(upload as u64, Relaxed);
                upload = 0;
            }
        }
        if pipe.pending == 0 && pipe.checks.is_empty() && interested && t.progress.lock().finished()
        {
            if outgoing && !t.progress.lock().partial_seed(l) {
                return Ok(());
            }
            interested = false;
            out.extend_from_slice(&[0, 0, 0, 1, 3]);
            continue;
        }
        let idle = pipe.deadline.map_or_else(
            || Duration::from_secs(if pipe.pending > 0 { 30 } else { 120 }),
            |at| at.saturating_duration_since(Instant::now()),
        );
        traffic
            .waiting
            .store(pipe.pending > 0 && !choked && !pipe.draining, Relaxed);
        let read_ahead = if pipe.pending > 1 { 64 << 10 } else { 2 << 10 };
        let max_frame = (remote_pieces.bits.len() + 1).max(64 << 10);
        let msg = tokio::select! {
            biased;
            _ = tokio::time::sleep_until((last_payload + Duration::from_secs(60)).into()), if !interested && !partial && (slot.is_none() || can_serve) => return Ok(()),
            Some(result) = pipe.checks.join_next(), if !pipe.checks.is_empty() => {
                pipe.recycle(result??, &mut out);
                continue;
            }
            _ = async { slot.as_mut().unwrap().changed().await }, if slot.is_some() => continue,
            _ = async { pipe.retry.as_ref().unwrap().wait(&t.memory).await },
                if pipe.retry.is_some() && pipe.pending == 0 && (!choked || !rights.allowed.is_empty()) => {
                refill = true;
                continue;
            }
            Some((id,body)) = async { pex.as_mut().unwrap().outgoing().await }, if hole => {
                extension(&mut out,id,&body,&[]);
                continue;
            }
            _ = changed, if pex_enabled && next_pex.is_none() => { pex_dirty=true; continue; }
            _ = async { tokio::time::sleep_until(next_pex.unwrap().into()).await }, if pex_enabled && next_pex.is_some() => { pex_dirty=true; continue; }
            _=tokio::time::sleep_until(offer_deadline), if super_seeding && !got_field && !offer_ready=>{
                offer_ready=true;
                refresh_offer=true;
                continue;
            }
            result = have.recv() => {
                if super_seeding {return Ok(());}
                let i = result.context("peer fell behind local availability")?;
                if !t.progress.lock().verified[i] {
                    if let Some(id) = dont_have {
                        extension(&mut out,id,&(i as u32).to_be_bytes(),&[]);
                    } else {
                        return Ok(());
                    }
                    continue;
                }
                if pipe.cancel(i, &mut out) {
                    refill = true;
                }
                if remote_pieces.bits[i / 8] & (128 >> (i % 8)) == 0 {
                    out.put_u32(5);
                    out.push(4);
                    out.put_u32(i as u32);
                }
                continue;
            }
            _ = &mut retire, if !pipe.draining => {
                // A shrinking grant can arrive while a new peer's replies
                // are still in flight. Bound the wait for an unproven peer.
                if traffic.down.load(Relaxed) == 0 {
                    let p = t.progress.lock();
                    if pipe.pending == 0 || !p.budget.can_drain(p.peers.len()) {
                        return Ok(());
                    }
                    first_block_deadline = Some(tokio::time::Instant::now() + Duration::from_secs(2));
                }
                // Complete existing reservations before yielding this slot.
                pipe.draining = true;
                continue;
            }
            _ = async { tokio::time::sleep_until(first_block_deadline.unwrap()).await },
                if first_block_deadline.is_some() => return Ok(()),
            _ = &mut work, if pipe.pending == 0 => {
                work.set(t.work.notified());
                refresh_offer=true;
                let p = t.progress.lock();
                if ext && partial != p.partial_seed(l) {
                    partial = !partial;
                    extension(&mut out, 0, if partial { b"d11:upload_onlyi1ee" } else { b"d11:upload_onlyi0ee" }, &[]);
                }
                if !interested && !p.finished() {
                    out.extend_from_slice(&[0, 0, 0, 1, 2]);
                    interested = true;
                }
                refill = true;
                continue;
            }
            result = timeout(idle, next(&mut socket, &mut input, max_frame, read_ahead)) => match result {
                Err(_) if pipe.has_batch() => {
                    pipe.dispatch(l.piece, &mut out).await?;
                    continue;
                }
                r => r??,
            },
        };
        match &msg[..] {
            [0] => {
                choked = true;
                if fast {
                    refill = true;
                    continue;
                }
                pipe.choke();
            }
            [1] => {
                choked = false;
                rights.rejected.clear();
                refill = true;
            }
            [2] if n.upload_slots > 0 && slot.is_none() => {
                let mut p = t.progress.lock();
                t.diagnostics.interested.fetch_add(1, Relaxed);
                slot = Some(p.uploads.join(addr, traffic.clone(), n.upload_slots));
                if p.uploads.congested(n.upload_slots) {
                    t.contested.notify_one();
                }
            }
            [2] => (),
            [3] => {
                t.progress.lock().uploads.leave(addr);
                slot = None;
            }
            [4, ..] if msg.len() == 5 => {
                let i = word(&msg, 1);
                ensure!(i < l.count(), "invalid HAVE");
                rights.rejected.remove(&i);
                remote_pieces.have(i);
                refresh_offer |= offered == Some(i);
                refill = true;
            }
            [5, rest @ ..] if rest.len() == remote_pieces.bits.len() => {
                ensure!(!fast || !got_field, "duplicate bitfield");
                got_field = true;
                refresh_offer = true;
                remote_pieces.replace(rest);
                refill = true;
            }
            [14 | 15] if fast => {
                ensure!(!got_field, "duplicate bitfield");
                got_field = true;
                refresh_offer = true;
                if msg[0] == 14 {
                    let mut all = vec![255; remote_pieces.bits.len()];
                    if !l.count().is_multiple_of(8) {
                        *all.last_mut().unwrap() <<= 8 - l.count() % 8;
                    }
                    remote_pieces.replace(&all);
                }
                refill = true;
            }
            [13 | 17, ..] if fast && msg.len() == 5 => {
                let i = word(&msg, 1);
                ensure!(i < l.count(), "invalid fast piece");
                if msg[0] == 13 {
                    rights.suggested = Some(i);
                } else if rights.allowed.len() < 64 && !rights.allowed.contains(&i) {
                    rights.allowed.push(i);
                }
                refill = true;
            }
            [16, ..] if fast && msg.len() == 13 => {
                if !pipe.reject(&msg, &mut out)? {
                    continue;
                }
                ensure!(rights.rejected.len() < 256, "too many rejected pieces");
                rights.rejected.insert(word(&msg, 1));
                refill = true;
            }
            [13..=17, ..] => bail!("invalid or unnegotiated Fast message"),
            [6, ..] if msg.len() == 13 => {
                let (i, off, len) = (word(&msg, 1), word(&msg, 5), word(&msg, 9));
                ensure!(
                    i < l.count() && (1..=BLOCK).contains(&len) && off + len <= l.wire_len(i),
                    "invalid request"
                );
                t.diagnostics.requests.fetch_add(1, Relaxed);
                let allowed = (can_serve || rights.granted.contains(&i)) && {
                    let mut p = t.progress.lock();
                    p.verified[i]
                        && (!super_seeding
                            || p.super_seed
                                .as_mut()
                                .is_some_and(|seed| seed.requested(addr, i)))
                };
                if !allowed {
                    t.diagnostics.rejected.fetch_add(1, Relaxed);
                    if fast {
                        out.put_u32(13);
                        out.push(16);
                        out.extend_from_slice(&msg[1..]);
                    }
                    continue;
                }
                out.put_u32((len + 9) as u32);
                out.push(7);
                out.extend_from_slice(&msg[1..9]);
                let at = out.len();
                out.resize(at + len, 0);
                let actual = len.min(l.len(i).saturating_sub(off));
                t.memory
                    .read(&t, i * l.piece + off, &mut out[at..at + actual])
                    .inspect_err(|_| {
                        t.diagnostics.read_errors.fetch_add(1, Relaxed);
                    })?;
                #[cfg(feature = "bench")]
                if t.upload_trace.is_some() {
                    sent.push((i * l.piece + off, len));
                }
                upload += len;
            }
            [7, ..] if msg.len() > 9 => {
                if n.down.rate().is_some() {
                    let mut charge = std::pin::pin!(n.down.charge(msg.len() - 9));
                    if !pipe.has_batch() {
                        charge.await;
                    } else if futures::poll!(charge.as_mut()).is_pending() {
                        // Verify this burst while the next block waits for its budget.
                        pipe.dispatch(l.piece, &mut out).await?;
                        charge.await;
                    }
                }
                let completed = pipe.accept(&msg)?;
                first_block_deadline = None;
                t.received.fetch_add((msg.len() - 9) as u64, Relaxed);
                t.meter.record(msg.len() - 9, 0);
                transport.meter.record(msg.len() - 9, 0);
                transport.down.fetch_add((msg.len() - 9) as u64, Relaxed);
                t.events.traffic();
                traffic.down.fetch_add((msg.len() - 9) as u64, Relaxed);
                if let Some(piece) = completed {
                    pipe.complete(piece, l, &mut out).await?;
                }
                if traffic.window.load(Relaxed) != pipe.target() {
                    traffic.window.store(pipe.target(), Relaxed);
                }
                refill = pipe.pending <= pipe.target() / 2;
            }
            [21, ..] if msg.len() == 49 => {
                let t = t.clone();
                let request = msg.clone();
                let result = tokio::task::spawn_blocking(move || {
                    v2::response(
                        &t,
                        request[1..33].try_into().unwrap(),
                        word(&request, 33) as u32,
                        word(&request, 37),
                        word(&request, 41),
                        word(&request, 45) as u32,
                    )
                })
                .await?;
                out.put_u32(49 + result.as_ref().map_or(0, |data| data.len() as u32));
                out.push(if result.is_ok() { 22 } else { 23 });
                out.extend_from_slice(&msg[1..]);
                if let Ok(data) = result {
                    out.extend(data);
                }
            }
            [20, 0, dict @ ..] if ext => {
                if field(dict, b"m")
                    .and_then(|m| field(m, b"lt_donthave"))
                    .is_some()
                {
                    dont_have = extension_id(dict, b"lt_donthave");
                }
                if let Some(limit) = int(dict, b"reqq") {
                    pipe.set_limit(limit);
                    traffic.window.store(pipe.target(), Relaxed);
                }
                if field(dict, b"m")
                    .and_then(|m| field(m, b"ut_metadata"))
                    .is_some()
                {
                    remote = extension_id(dict, b"ut_metadata");
                }
                if let Some(p) = &mut pex {
                    p.handshake(dict);
                    pex_dirty = true;
                }
            }
            [20, 1, dict @ ..] if ext => {
                let i = int(dict, b"piece").context("metadata index")?;
                ensure!(
                    int(dict, b"msg_type") == Some(0) && i < l.info.len().div_ceil(BLOCK),
                    "invalid metadata request"
                );
                let dict = format!("d8:msg_typei1e5:piecei{i}e10:total_sizei{}ee", l.info.len());
                extension(
                    &mut out,
                    remote.context("missing extension id")?,
                    dict.as_bytes(),
                    &l.info[i * BLOCK..((i + 1) * BLOCK).min(l.info.len())],
                );
            }
            [20, 2, body @ ..] if ext => {
                if let Some(p) = &mut pex {
                    p.receive(body);
                }
            }
            [20, 3, body @ ..] if hole => {
                pex.as_mut().unwrap().holepunch(body, n.listen);
            }
            [20, 4, ..] if ext => {
                ensure!(msg.len() == 6, "invalid lt_donthave length");
                let i = word(&msg, 2);
                ensure!(i < l.count(), "invalid lt_donthave piece");
                remote_pieces.dont_have(i);
                refresh_offer = true;
                if !fast {
                    pipe.cancel(i, &mut Vec::new());
                }
                refill = true;
            }
            [0..=7, ..] => bail!("unexpected peer message"),
            _ => (),
        }
    }
}
