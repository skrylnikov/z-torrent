mod ldc;
mod strom;
mod webrtc;
use anyhow::{Result, bail, ensure};
use base64::{Engine, prelude::BASE64_STANDARD};
use std::{
    net::{SocketAddr, UdpSocket},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const HIGH: usize = 512 * 1024;
const LOW: usize = HIGH / 2;

struct Transfer {
    data: bytes::Bytes,
    frame: usize,
    start: Instant,
    done: AtomicBool,
    wait_ack: bool,
}

fn cpu() -> f64 {
    let mut r = std::mem::MaybeUninit::uninit();
    // getrusage reports all worker threads in this process.
    let usage = unsafe {
        assert_eq!(libc::getrusage(libc::RUSAGE_SELF, r.as_mut_ptr()), 0);
        r.assume_init()
    };
    let seconds = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    seconds(usage.ru_utime) + seconds(usage.ru_stime)
}

struct Checker<'a> {
    t: &'a Transfer,
    pos: usize,
    first: Option<(Instant, f64, usize)>,
}
impl Transfer {
    fn for_peer(&self, index: usize, count: usize) -> Self {
        let data = if self.wait_ack {
            let chunk = self.data.len() / count;
            let end = if index + 1 == count {
                self.data.len()
            } else {
                (index + 1) * chunk
            };
            self.data.slice(index * chunk..end)
        } else {
            self.data.clone()
        };
        Self {
            data,
            frame: self.frame,
            start: self.start,
            done: AtomicBool::new(false),
            wait_ack: self.wait_ack,
        }
    }

    fn checker(&self) -> Checker<'_> {
        Checker {
            t: self,
            pos: 0,
            first: None,
        }
    }
}
impl Checker<'_> {
    fn accept(&mut self, bytes: &[u8]) -> Result<()> {
        if self.t.wait_ack {
            ensure!(bytes == [1], "missing browser acknowledgement");
            self.t.done.store(true, Ordering::Release);
            return Ok(());
        }
        let end = self.pos + bytes.len();
        ensure!(
            !bytes.is_empty() && self.t.data.get(self.pos..end) == Some(bytes),
            "wrong bytes at {}",
            self.pos
        );
        self.pos = end;
        let (at, cpu0, skip) = *self
            .first
            .get_or_insert_with(|| (Instant::now(), cpu(), end));
        if end == self.t.data.len() {
            let elapsed = at.elapsed().as_secs_f64();
            let used = cpu() - cpu0;
            self.t.done.store(true, Ordering::Release);
            let mib = (end - skip) as f64 / 1048576.;
            println!(
                r#"{{"bytes":{end},"startup_ms":{:.3},"active_s":{elapsed:.6},"mib_s":{:.3},"cpu_ms_mib":{:.3}}}"#,
                at.duration_since(self.t.start).as_secs_f64() * 1000.,
                mib / elapsed,
                used * 1000. / mib
            );
        }
        Ok(())
    }
}

trait Endpoint: Send + Sized {
    fn answer(addr: SocketAddr, offer: String) -> Result<(Self, String)>;
    fn pair(a: SocketAddr, b: SocketAddr) -> Result<(Self, Self)>;
    fn drive(&mut self, socket: &UdpSocket, check: &mut Checker) -> Result<Instant>;
    fn write(&mut self, data: &[u8]) -> Result<bool>;
    fn input(&mut self, local: SocketAddr, src: SocketAddr, data: &[u8]) -> Result<()>;
    fn timeout(&mut self, now: Instant) -> Result<()>;
}
fn serve(mut peer: impl Endpoint, sock: UdpSocket, t: &Transfer, sender: bool) -> Result<()> {
    let local = sock.local_addr()?;
    sock.set_read_timeout(Some(Duration::from_millis(2)))?;
    let mut buf = [0; 65536];
    let mut check = t.checker();
    let mut offset = 0;
    while !t.done.load(Ordering::Acquire) {
        ensure!(
            t.start.elapsed() < Duration::from_secs(60),
            "timeout sent {offset} received {}",
            check.pos
        );
        let until = peer.drive(&sock, &mut check)?;
        if sender && offset < t.data.len() {
            let end = (offset + t.frame).min(t.data.len());
            if peer.write(&t.data[offset..end])? {
                offset = end;
                continue;
            }
        }
        let now = Instant::now();
        if now >= until {
            peer.timeout(now)?;
            continue;
        }
        match sock.recv_from(&mut buf) {
            Ok((n, src)) => peer.input(local, src, &buf[..n])?,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

fn run<E: Endpoint>(t: &Transfer) -> Result<()> {
    let a = UdpSocket::bind("127.0.0.1:0")?;
    let b = UdpSocket::bind("127.0.0.1:0")?;
    let (tx, rx) = E::pair(a.local_addr()?, b.local_addr()?)?;
    std::thread::scope(|s| {
        let worker = s.spawn(|| {
            let r = serve(tx, a, t, true);
            if r.is_err() {
                t.done.store(true, Ordering::Release)
            }
            r
        });
        let r = serve(rx, b, t, false);
        t.done.store(true, Ordering::Release);
        worker.join().unwrap()?;
        r
    })
}
fn browser<E: Endpoint>(t: &Transfer, offer: String, ip: std::net::Ipv4Addr) -> Result<()> {
    let sock = UdpSocket::bind((ip, 0))?;
    let (peer, answer) = E::answer(sock.local_addr()?, offer)?;
    println!("{}", BASE64_STANDARD.encode(answer));
    serve(peer, sock, t, t.wait_ack)
}

fn read_offer() -> Result<String> {
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(String::from_utf8(BASE64_STANDARD.decode(line.trim())?)?)
}

// Each receiver reports times relative to the same Instant. Read and answer
// offers in order before Chromium applies all the answers together.
fn browser_group(t: &Transfer, ip: std::net::Ipv4Addr, count: usize, high: usize) -> Result<()> {
    ensure!((1..=8).contains(&count) && (1..=HIGH).contains(&high));
    let mut peers = Vec::new();
    for index in 0..count {
        let offer = read_offer()?;
        let socket = UdpSocket::bind((ip, 0))?;
        let (mut peer, answer) = webrtc::Peer::answer(socket.local_addr()?, offer)?;
        peer.high = high;
        println!("{}", BASE64_STANDARD.encode(answer));
        peers.push((peer, socket, t.for_peer(index, count)));
    }
    std::thread::scope(|scope| {
        let workers: Vec<_> = peers
            .into_iter()
            .map(|(peer, socket, transfer)| {
                scope.spawn(move || serve(peer, socket, &transfer, transfer.wait_ack))
            })
            .collect();
        for worker in workers {
            worker.join().unwrap()?;
        }
        Ok(())
    })
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let backend = args.next().unwrap_or_default();
    let size: usize = args.next().unwrap_or("64".into()).parse()?;
    let frame: usize = args.next().unwrap_or("16384".into()).parse()?;
    ensure!((1..=512).contains(&size) && (1024..=65536).contains(&frame));
    let mut data = vec![0; size * 1048576 + 17];
    for (i, word) in data.chunks_mut(8).enumerate() {
        word.copy_from_slice(
            &(i as u64).wrapping_mul(0x9e3779b97f4a7c15).to_le_bytes()[..word.len()],
        );
    }
    let mode = args.next();
    let t = Transfer {
        wait_ack: mode.as_deref() == Some("send"),
        data: data.into(),
        frame,
        start: Instant::now(),
        done: AtomicBool::new(false),
    };
    if let Some(mode) = mode {
        ensure!(mode == "send" || mode == "receive");
        let ip = args.next().unwrap_or("127.0.0.1".into()).parse()?;
        if let Some(count) = args.next() {
            ensure!(backend == "rtc" && size <= 128);
            let high = args
                .next()
                .map(|value| value.parse())
                .transpose()?
                .unwrap_or(HIGH);
            return browser_group(&t, ip, count.parse()?, high);
        }
        let offer = read_offer()?;
        match backend.as_str() {
            "ldc" => ldc::browser(&t, offer)?,
            "str0m" => browser::<strom::Peer>(&t, offer, ip)?,
            "rtc" => browser::<webrtc::Peer>(&t, offer, ip)?,
            _ => bail!("unknown backend"),
        }
    } else {
        match backend.as_str() {
            "ldc" => ldc::run(&t)?,
            "str0m" => run::<strom::Peer>(&t)?,
            "rtc" => run::<webrtc::Peer>(&t)?,
            _ => bail!("usage: zt-rtc-compare ldc|str0m|rtc [MiB] [message bytes]"),
        }
    }
    ensure!(t.done.load(Ordering::Acquire), "incomplete");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn transfer() -> Transfer {
        Transfer {
            data: bytes::Bytes::from_static(&[0, 1, 2, 3, 4]),
            frame: 2,
            start: Instant::now(),
            done: AtomicBool::new(false),
            wait_ack: false,
        }
    }
    #[test]
    fn peers_share_a_clock_and_only_senders_split_the_payload() {
        let mut t = transfer();
        let receiver = t.for_peer(1, 2);
        assert_eq!(receiver.start, t.start);
        assert_eq!(receiver.data, t.data);
        t.wait_ack = true;
        let a = t.for_peer(0, 2);
        let b = t.for_peer(1, 2);
        assert_eq!(&a.data[..], &[0, 1]);
        assert_eq!(&b.data[..], &[2, 3, 4]);
        a.done.store(true, Ordering::Release);
        assert!(!b.done.load(Ordering::Acquire));
    }

    #[test]
    fn only_a_complete_ordered_stream_finishes() -> Result<()> {
        let t = transfer();
        let mut c = t.checker();
        c.accept(&[0, 1])?;
        ensure!(!t.done.load(Ordering::Acquire));
        ensure!(c.accept(&[0, 1]).is_err());
        ensure!(c.accept(&[2, 3, 4, 5]).is_err());
        ensure!(c.accept(&[]).is_err());
        c.accept(&[2, 3, 4])?;
        ensure!(t.done.load(Ordering::Acquire));
        Ok(())
    }
    #[test]
    fn browser_ack_is_distinct_from_payload() -> Result<()> {
        let mut t = transfer();
        t.wait_ack = true;
        let mut c = t.checker();
        ensure!(c.accept(&[0]).is_err());
        ensure!(!t.done.load(Ordering::Acquire));
        c.accept(&[1])?;
        ensure!(t.done.load(Ordering::Acquire));
        Ok(())
    }
}
