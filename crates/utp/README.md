# Z-Torrent µTP

This crate is a local fork of [librqbit-utp 0.7.0](https://crates.io/crates/librqbit-utp/0.7.0)
from commit `c26f57b2debbe35ed0ace1ad419de529f7a5bf95`. See [the upstream
notice](LICENSE) and [Apache 2.0 license](LICENSE-APACHE).

`SocketOpts::fast_start` defaults to false. When enabled each stream uses a
5 ms delayed ACK timer until the first 64 KiB of in-order data have arrived.
The normal 40 ms timer then resumes. Immediate ACK rules still apply. The
sender starts CUBIC at ten segments instead of two. During slow start,
if smoothed RTT exceeds the observed minimum by more than the larger of
20 ms and 25%, growth slows to roughly one segment per RTT.

If fast recovery cuts the window below ten segments, the sender keeps
tracking RTT. At low delay it takes the larger of CUBIC's window and an
additive increase of one segment per window of acknowledged bytes. An
individual ACK contributes at most one segment to this increase. Higher
delay suspends the extra growth. A retransmission timeout or a loss that
leaves at least ten segments permanently ends the adjustment for the stream.

MTU probes carry a normal data segment and a skippable [BEP 29 extension](https://www.bittorrent.org/beps/bep_0029.html#extension)
(type 255) with up to 255 bytes of zero padding. After a local size error or
the configured number of unacknowledged retries, the sender drops only the
extension. The sequence number and data stay identical even if the original
packet arrived and its ACK was lost. Each direction learns its own MTU.

With fast start, once 1200 bytes of payload fit
and the configured ceiling is within 256 bytes, the next probe tries the
ceiling. A failed probe at or above that 1200-byte floor ends the search
at the last working size.

In both modes each connection queues at most 256 incoming datagrams for
dispatch. Overflow drops a datagram without blocking other peers. Recovery
counts distinct SACKed segments beyond a gap and uses the last available
full segment of the window for a second loss. It includes the last sent
segment in flight estimates. During shutdown a dropped reader can advertise up to
two segments of free space so libutp can send its FIN.

`SocketOpts::congestion.kind` selects the local sender's controller. The
default is `CongestionControllerKind::Cubic`. Four experimental alternatives
are available in the Rust library and the [transfer benchmark](examples/transfer.rs).

- `PacedCubic` spreads fresh data across the RTT using the CUBIC window.
  The rate multiplier is 2 in slow start and 1.2 afterwards.
- `Bbr` uses a [BBRv1](https://datatracker.ietf.org/doc/html/draft-cardwell-iccrg-bbr-congestion-control-00)
  model with startup, drain, bandwidth probes and minimum RTT probes. It
  samples delivered bytes over RTT-sized intervals and retains the maximum
  of ten samples. It lacks per-packet rate sampling and application-limited
  filtering. Loss recovery uses the existing µTP implementation.
- `Hybrid` starts with unpaced CUBIC while the BBR model samples delivery.
  After 64 KiB of distinct acknowledged payload and at least one rate sample,
  it switches to BBR if the sender has entered loss recovery or timed out,
  or if smoothed RTT exceeds the minimum by more than the larger of 20 ms
  and 25% for at least one minimum RTT. The switch is permanent for this
  stream. Timeouts clear the rate estimate. Fast start is independent.
  After the switch, the sender estimates queueing from smoothed RTT minus
  minimum RTT. The target is one third of minimum RTT, bounded to 20–40 ms.
  The pacing ceiling falls linearly from 150% of estimated bandwidth at
  zero excess delay to 100% at the target and bottoms out at 90%. Lower
  BBR rates still apply, including drain. This is a soft target because
  RTT includes jitter and reverse-path delay.
- `Ledbat` uses a [LEDBAT](https://www.rfc-editor.org/rfc/rfc6817.html)
  delay target of 100 ms. It compares the minimum of three recent samples
  with ten one-minute minima. It relies on the peer reporting meaningful
  timestamp differences.

Pacing starts once an RTT sample is available. ACKs and retransmissions
remain independent of the pacing timer. All modes use the existing
[BEP 29](https://www.bittorrent.org/beps/bep_0029.html) fields. SYN timestamps
use microseconds and the returned timestamp difference is captured on
receipt, excluding local delayed ACK time.

The local manifest omits upstream examples, test logging and the external
libutp test harness. Run `cargo test --locked -p z-torrent-utp` from the
repository root. The [streaming benchmark](../../benchmarks/native/README.md#rust-µtp-startup-breakdown)
compares both endpoints independently.
