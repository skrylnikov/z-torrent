# DataChannel transport comparison

Standalone Rust experiment for the Z-Torrent engine. The three peers use reliable
ordered binary messages. The baseline compiles the Blood experiment's io.cpp
and calls its blocking API. The alternatives use one blocking UDP worker per
peer, local host candidates and the same timer loop. They share 512/256 KiB
high/low thresholds with the baseline. Each library accounts for buffered
bytes differently. None of the three runs a torrent scheduler, tracker or disk
store. WebRTC remains unchanged in the shipping engine.

## Reproduce

Run from experiments/rtc on macOS or Linux. Install the same libdatachannel
headers and shared library used by the engine under ../../native/.deps, or
set RTC_PREFIX. Browser runs also need the workspace's Playwright Chromium.
Build the release binary before using the scripts.

```sh
cargo build --release --locked
cargo test --release --locked
python3 compare.py --mib 128 --rounds 6 --json native-results.json
node browser.mjs 32 3 16384 > chromium-16.jsonl
node browser.mjs 32 3 65536 > chromium-64.jsonl
```

The Python driver discards one warmup per backend and rotates backend order.
Each sample uses a fresh process with both endpoints. Each transfer appends 17
bytes to exercise a short final message. The receiver checks the full ordered
byte sequence. Active throughput excludes the first received message and time
before it. CPU includes all threads at both ends during that interval.
Startup runs from peer construction through the first checked message.

Chromium creates the offer using a local UDP IPv4 host candidate. The scripts
exchange SDP via pipes. Each trial opens a fresh page and native process on the
same host. The JS receiver verifies the bytes before acknowledging completion.
Browser rows use the native endpoint's perspective for send and receive.
Compare active rates within each direction since the receiver also performs
the byte check. Browser total_ms includes answer application and process exit.
The driver records failures and exits nonzero after finishing the series.
To isolate one case, append the backend and direction, for example
`ZT_RTC_DEBUG=1 node browser.mjs 8 1 16384 ldc receive`. Debug logging may
include local ICE addresses.

## Local measurements

macOS 27.3 arm64, Node 26.15.1, Chromium 161.0.8219.4. Six trials per
native pair, three per browser direction and frame size. Rates are medians
in MiB/s. CPU is process milliseconds per MiB for native pairs.

| Backend            | Frame KiB | Native pair |   CPU | To Chromium | From Chromium |
| ------------------ | --------: | ----------: | ----: | ----------: | ------------: |
| libdatachannel     |        16 |       53.35 | 57.05 |       31.68 | 0/3 completed |
| str0m 0.26.0       |        16 |      153.17 | 12.93 |       45.36 |         46.18 |
| rtc 0.22.0-alpha.2 |        16 |      173.52 | 11.42 |       50.96 |         46.63 |
| libdatachannel     |        64 |       54.83 | 55.04 |       32.74 |         38.55 |
| str0m 0.26.0       |        64 |      157.82 | 12.43 |       49.12 |         47.58 |
| rtc 0.22.0-alpha.2 |        64 |      182.27 | 10.78 |       55.73 |         47.91 |

[Native trials](macos.json) and [browser trials](chromium-macos.json)
include the outliers and failures. One rtc 64 KiB native trial fell to
113.15 MiB/s. The libdatachannel 16 KiB receive trials closed after 2,506,752
bytes each. A separate debug run showed ICE moving from completed to failed
before the read returned EOF. The cause remains open.

The rtc alpha is the first candidate for an opt-in engine adapter. Check
multi-peer scheduling, WAN loss and latency, TURN, browser coverage and
long transfers before considering a default change.

## Multiple Rust peers on one Chromium page

Use the release build above. These commands exercise independent ordered
DataChannels without a tracker, torrent scheduler or file store.

```sh
for frame in 16384 65536; do
  ZT_RTC_PEERS=1,2,4,8 node browser.mjs 32 3 "$frame" rtc
  ZT_RTC_SHARED_WINDOW=1 ZT_RTC_PEERS=2,4,8 node browser.mjs 32 3 "$frame" rtc send
done
```

The driver reverses the order of peer counts each round. For browser download
(Rust send), the senders split 32 MiB plus 17 bytes into fixed contiguous
ranges. Chromium checks each range against the expected bytes. For browser
upload (Rust receive), each Rust thread checks a whole copy. Aggregate
throughput uses the first checked message through the last completion on a
common receiver clock, excluding the first message's bytes. Setup and final
acknowledgements are outside that interval. Where present, `finishedMs` lists
completion times relative to the first message. Rust receiver times are in
completion order. Earlier 16 KiB samples only recorded overall throughput.

By default each Rust sender pauses above 512 KiB outstanding and resumes at
256 KiB. `ZT_RTC_SHARED_WINDOW=1` divides both thresholds by the peer count.
These are per-peer watermarks, so a final message can overshoot the threshold.
Browser send thresholds stay unchanged.

[macOS arm64 samples](chromium-peers-macos.json), Chromium 161, rtc
0.22.0-alpha.2. Medians of three trials in MiB/s from Chromium's perspective.
The paired numbers are for 16 KiB / 64 KiB messages.

| Peers | Download, default | Download, divided | Upload, default |
| ---: | ---: | ---: | ---: |
| 1 | 49.31 / 52.41 | same | 45.90 / 46.01 |
| 2 | 44.96 / 49.46 | 55.74 / 63.48 | 48.92 / 49.70 |
| 4 | 21.82 / 18.80 | 57.73 / 56.14 | 46.99 / 50.33 |
| 8 | 23.21 / 20.05 | 52.34 / 54.30 | 47.00 / 48.56 |

The [torrent benchmark](../../benchmarks/native/README.md#scaling-one-chromium-client-across-rust-peers)
can assign work dynamically. Fixed ranges here make the slowest peer determine
completion. The differences include scheduling, framing and timing effects.
This local experiment cannot establish a Chromium speed limit or an optimal
window for remote peers with different bandwidth and latency.

A follow-up used the same final release binary for six eight-peer 16 KiB
downloads, alternating which setting ran first in each pair. The default
ranged from 9.08 to 9.41 MiB/s and the divided thresholds from 52.36 to
52.80 MiB/s. The default varied considerably across batches. To repeat:

```sh
for setting in 0 1 1 0 0 1; do
  ZT_RTC_SHARED_WINDOW=$setting ZT_RTC_PEERS=8 node browser.mjs 32 1 16384 rtc send
done
```
