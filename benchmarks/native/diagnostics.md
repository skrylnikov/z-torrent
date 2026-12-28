# What changes the TCP benchmark?

> Historical results for the single-peer Rust ABI use the original binaries. Current `rust` and `rust-native` runs use native sessions. `rust-ram` uses a Python piece store. The `rust-prepared` and seed scan modes have been retired. Build Blood separately to include it.

The measurements below use the same M3 Pro as the [baseline](README.md), one TCP pair, 32 KiB v1 pieces, a warmup, rotating case order and a full SHA-256 comparison on every transfer. Numbers are medians. Compare engines **within** a run. Loopback speeds varied substantially across runs.

## Reproduce

After [installing the dependencies](README.md#reproduce), run from the project root. Add `RAK_PREFIX=/path/to/prefix` for a non-default Rakshasa installation.

```sh
make -C native diagnose BENCH_ARGS="--mib 256 --runs 7 --json /tmp/phases.json"
make -C native diagnose BENCH_ARGS="--rasterbar --mib 256 --runs 5 --json /tmp/rasterbar.json"
make -C native diagnose BENCH_ARGS="--compare --mib 512 --runs 5 --json /tmp/compare.json"
```

The Rasterbar-only experiment can also run directly via `python3 benchmarks/native/diagnose.py --rasterbar`. The two settings are confined to benchmark subprocesses. The Rust scan timer is compiled into a separate library using the `bench` Cargo feature. The normal library retains its original ABI.

## CPU during rate-limited downloads

The [measurements](limited-rx-m3-pro.json) use a 1,000 Mbit/s native receiver limit and the same original Rust seed throughout. Each run transfers a random v1 file plus a 17-byte tail with 256 KiB pieces via loopback TCP. Each trial shares a file across receivers. Every output is checked separately with SHA-256. Transfer CPU excludes seed preparation and the external check. Compare builds within each trial because the baseline varies across trials.

The `profile` trial used a temporary build with thread CPU clock readings around each operation. In two 256 MiB downloads, copying incoming blocks took 3.1–3.8% of receiver CPU, SHA-1 verification took 32.9–38.7% and positional writes took 28.5–34.0%. The measurements include clock overhead. In the JSON, `accept` includes `copy`, and `commit` includes `hash`, `write` and `mark`. The timing probes were removed for the comparisons below.

| Trial | Receiver | Mbit/s | CPU ms/MiB | One core |
| --- | --- | ---: | ---: | ---: |
| trial, 256 MiB | Original | 997.22 | 2.652 | 31.53% |
| | Verify and write on the network worker | 996.15 | 2.128 | 25.27% |
| | Group background jobs with an 8 ms collection target | 997.71 | 2.168 | 25.78% |
| wide, 256 MiB | Original | 997.50 | 2.735 | 32.53% |
| | Group jobs before a longer limiter wait | 995.75 | 2.377 | 28.11% |
| | Also set output length on the first write | 995.72 | 2.465 | 29.32% |
| compare, 512 MiB | Original | 995.99 | 2.919 | 34.78% |
| | Longer limiter wait | 998.26 | 2.531 | 30.12% |
| | Final | 997.47 | 2.520 | 30.01% |

These are medians of three rotating rounds after one warmup for each receiver. Inline writes could block other peers on a slow disk. The wider schedule used an 8 ms limiter quantum, 12 ms of catch-up and a 6 ms collection target. Setting the output length did not improve its median CPU cost. The final implementation keeps the original timer settings and groups verification jobs in the background. It checks whether the next block would wait, submits any completed pieces and resumes the same pending rate reservation. This preserves the session budget while overlapping file work with the wait.

## Native session receiver experiments

[Raw trials](native-rx-trials-m3-pro-1024.json) on the M3 Pro used the original native session seed throughout. Each row is a separate comparison with a warmup and three alternating measured runs per receiver. Each pair used a random 1 GiB plus 17 bytes, 256 KiB v1 pieces, one TCP loopback connection and SHA-256 verification. Compare within each row. Values are medians, CPU is the receiving process only.

| Change under test | Reference MiB/s | Trial MiB/s | Reference CPU ms/MiB | Trial CPU ms/MiB |
| --- | ---: | ---: | ---: | ---: |
| Set output length on first verified write | 3,359 | 2,726 | 0.888 | 0.882 |
| Parse already buffered frames before polling other events | 3,210 | 2,700 | 0.913 | 0.927 |
| Group ready pieces into verification jobs | 3,018 | 4,802 | 0.884 | 0.742 |
| Separate completion notifications from range reads, on top of batching | 4,818 | 4,829 | 0.740 | 0.711 |

The first three rows use the original receiver as the reference. Only the last two changes are enabled. The last row compares the batched receiver with and without separate notifications. With 256 KiB pieces, one job can verify and write four pieces. This cuts the number of blocking tasks and lets the peer send multiple HAVE messages in one write. Each piece still has its own reservation, integrity check and file write.

## Rust receiver experiments

The Rakshasa libTorrent 0.16.31 source separates receiving blocks from checking completed chunks. In `src/protocol/peer_connection_leech.cc`, `event_read` can read just the piece header when requests are outstanding. In `src/protocol/peer_connection_base.cc`, `down_chunk` reads into the chunk's writable range. In `src/data/hash_queue.cc`, `HashQueue::push_back` queues the completed chunk for `ThreadDisk`.

The previous Rust receiver copied blocks out of its frame buffer and verified each completed piece on the socket thread. We tested the two changes separately. The table uses one prepared Rust seed per transfer, a file-backed Rust receiver, 256 KiB v1 pieces, a 17-byte tail, rotating case order and one warmup. Timing starts at connect and excludes seed preparation. Each result includes the receiver's verification. CPU sums both processes.

| Receiver | [512 MiB, five runs](rust-workers-m3-pro-512.json) MiB/s | Pair CPU ms/MiB | [2 GiB, three runs](rust-workers-m3-pro-2048.json) MiB/s | Pair CPU ms/MiB |
| --- | ---: | ---: | ---: | ---: |
| Buffered, one worker (`async`) | 2,238 | 0.770 | — | — |
| Buffered, two workers (`two`) | 4,048 | 0.777 | 4,070 | 0.795 |
| Buffered, three workers (`triple`) | 5,022 | 0.766 | 5,070 | 0.776 |
| Buffered, four workers (`four`) | — | — | 4,558 | 0.821 |
| Direct, two workers (`direct2`) | 3,976 | 0.823 | — | — |
| Direct, three workers (`direct3`) | — | — | 4,067 | 0.860 |

Reading a header and then receiving the block directly into its destination avoided one copy but required more socket calls than the buffered reader. On 2 GiB with three workers it reduced throughput by 20% and increased CPU per MiB by 11%. Rust keeps buffered reads and limits parallel verification to three workers. The experimental labels identify local builds. See the [final comparison](README.md#parallel-download-verification) for the current client.

## Rasterbar 2.1.3

[Five runs per configuration](rasterbar-m3-pro-256.json), 256 MiB plus 17 bytes. The seed retains its default tick. Only the receiver's tick and the seed's minimum send buffer target vary. The throughput and CPU columns use the original transfer window, excluding seed preparation.

| Receiver tick | Seed low watermark | First payload, ms | Remaining time, ms | MiB/s | Pair CPU ms/MiB |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 500 ms | 10 KiB | 501.7 | 855.4 | 188.8 | 5.210 |
| 100 ms | 10 KiB | 101.2 | 352.8 | 563.7 | 3.062 |
| 500 ms | 256 KiB | 503.0 | 283.5 | 325.8 | 3.817 |
| 100 ms | 256 KiB | 101.0 | 246.8 | 736.9 | 3.179 |

- Rasterbar [initializes its once-per-second timer 900 ms in the past](https://github.com/arvidn/libtorrent/blob/v2.1.3/src/session_impl.cpp#L484). Its [timer callback](https://github.com/arvidn/libtorrent/blob/v2.1.3/src/session_impl.cpp#L3358-L3377) gates [new connection attempts](https://github.com/arvidn/libtorrent/blob/v2.1.3/src/session_impl.cpp#L3598). A fresh session with a direct peer queued immediately can reach that first opportunity at roughly 100 ms with a 100 ms tick, or 500 ms at the default. An established session has a different timing profile.
- The [upload path](https://github.com/arvidn/libtorrent/blob/v2.1.3/src/peer_connection.cpp#L4949-L4999) sizes its read-ahead target from recent upload volume and the configured bounds. Initially 10 KiB is less than a single 16 KiB block. A 256 KiB minimum allows roughly 16 blocks of pending reads and queued bytes. With the receiver tick held at 500 ms, time after first payload fell from 855 to 284 ms.
- The effects interact. Scheduling changes the transfer window relative to the seed's own periodic updates. These measurements do not isolate every source of the post-connection gain. More frequent ticks and larger per-peer buffers can cost CPU and memory in long-running swarms. See the [settings reference](https://libtorrent.org/reference-Settings.html).

## Rust and Rakshasa

[Seven runs per pair](phases-m3-pro-256.json), 256 MiB plus 17 bytes. Rust spent 116 ms of its 430 ms checking the seed after accepting the connection. Rakshasa checked its seed for 135 ms before the receiver started its timer. Accounting for both checks makes the difference much smaller.

| Pair | Original window, MiB/s | Including seed check, MiB/s | Pair CPU including check, ms/MiB |
| --- | ---: | ---: | ---: |
| Rust → Rust | 595.2 | 595.2 | 2.155 |
| Rakshasa → Rakshasa | 971.3 | 646.9 | 2.572 |
| Rust → Rakshasa | 690.5 | 690.5 | 2.113 |
| Rakshasa → Rust | 658.5 | 488.5 | 2.800 |

The Rust seed in this run rechecked data per connection. The Rust receiver also verified each completed piece on the receiving thread and copied blocks from its message buffer. Rakshasa can read directly into a chunk and dispatch checks to a disk thread. See the [subsequent Rust measurements](README.md#rust-transfer-optimizations) for the effect of batching, parallel verification and preparing a reusable seed.

## Same-session comparison at 512 MiB

[Five runs per pair](compare-m3-pro-512.json) with all four configurations in the rotation. The tuned Rasterbar receiver used 100 ms ticks and its seed used a 256 KiB low watermark. Rust used the least CPU per MiB including the initial check. The fastest two medians in the original window were close, with large run-to-run variation.

| Pair | Original window, MiB/s | Including seed check, MiB/s | Pair CPU including check, ms/MiB |
| --- | ---: | ---: | ---: |
| Rasterbar default | 368.0 | 298.8 | 4.325 |
| Rasterbar tuned | 1089.3 | 646.9 | 3.221 |
| Rust | 506.2 | 506.2 | 2.288 |
| Rakshasa | 1114.1 | 700.5 | 2.530 |

## Timing definitions

The diagnostic table prints times in milliseconds and the JSON stores seconds. `time` runs from the receiver's connect request through completion. `setup` covers the work each seed does before accepting a peer.

| Seed | Separately timed work |
| --- | --- |
| Node.js and WebTorrent | From `client.add` to the seed's `done` event after reading metainfo |
| Rakshasa | From `hash_check` to seed readiness |
| Rasterbar | From `add_torrent` to seed readiness |
| Prepared Rust | Loading and verifying the snapshot in `zt_seed_open` |
| Ordinary Rust and Blood | None. The seed checks the file after accepting the peer, inside `time`. |

`scan` measures ordinary Rust's piece verification loop inside the timed interval. `peer` and `data` are the first nonzero peer count and payload count observed by polling Rasterbar roughly every millisecond. `+setup` adds the separate seed preparation time before calculating speed. The CPU column includes both processes and any separately measured seed preparation. Summing phases per transfer before taking the median avoids double counting and preserves the actual pairings. Process startup, session construction and durable disk flushes are excluded.
