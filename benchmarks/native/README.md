# Native transfer benchmarks

> Historical results for the single-peer Rust ABI use the original binaries. Current `rust` and `rust-native` runs use native sessions. `rust-ram` uses a Python piece store. The `rust-prepared` and seed scan modes have been retired. Build Blood separately to include it.

See the [follow-up measurements](diagnostics.md) for seed verification costs and the effect of Rasterbar's scheduling and send buffer settings.

## Release comparison

The [landing page](../../apps/site/README.md) compares JS and Rust 0.5.0 on
[Apple M3 Pro with disk-backed files](release-0.5.0-m3-pro.json) and an
[Ubuntu VM with tmpfs](release-0.5.0-tmpfs-linux.json). Both use one warm-up
and five measured rounds per client, 512 MiB plus 17 bytes and 256 KiB pieces.
Use the [Mac command](#js-030-and-rust-020-on-apple-m3-pro) below for source builds.
The Linux run used the published Node and Native 0.5.0 packages, added
`--tmpfs /tmp`, omitted Rakshasa and used Rasterbar 2.0.12. We repeated the
full series after observing CPU contention on the VM. All 46 two-second
vmstat samples in the published run showed 0% steal time. Compare clients
within a run because hardware, storage and builds differ.

### Earlier release results

The tables show **medians** for older releases, with each configuration running at both ends. Higher MiB/s and lower combined CPU ms/MiB are better.

Each cell gives MiB/s followed by CPU ms/MiB.

### Linux VM with both files in memory

| Client | tmpfs 512 MiB | tmpfs 2 GiB |
| --- | ---: | ---: |
| Z-Torrent Rust via C | 1632.1 / 1.752 | 1627.7 / 1.799 |
| Z-Torrent Node + Rust | 1578.5 / 1.782 | 1585.9 / 1.825 |
| Z-Torrent Node JS | 496.9 / 5.531 | 564.3 / 4.885 |
| WebTorrent | 219.0 / 8.907 | 274.8 / 7.589 |
| Rakshasa libTorrent | 826.2 / 2.242 | 820.8 / 2.289 |
| Rasterbar default | 401.8 / 3.334 | 911.3 / 2.519 |
| Rasterbar tuned | 1126.8 / 2.227 | 1559.2 / 2.151 |

[512 MiB raw samples](release-0.2.0-linux-tmpfs-512.json) · [2 GiB raw samples](release-0.2.0-linux-tmpfs-2048.json)

The two tmpfs series used the same Linux VM, client versions and order as the disk tests below. Each client had one warm-up and seven measured rounds per size. All 112 transfers passed SHA-256 verification. The system swap-out counter stayed constant. Measured peers reported zero block writes across both sizes. They reported some block reads in 8 of 49 samples at 2 GiB and 1 of 49 at 512 MiB. These counters include startup and loading dependencies. Only the transfer files and metainfo are guaranteed to live in memory.

At 2 GiB, Node + Rust reached 1,585.9 MiB/s (range 1,509.5–1,629.3). Its tmpfs median was 2.81× JS throughput with 63% less CPU per MiB. The Rust C ABI, Node + Rust and tuned Rasterbar ranges overlap. Their small median differences do not establish a consistent lead. At 512 MiB the Node + Rust medians differed by less than 1% between storage modes.

An earlier tmpfs attempt with a 4,900 MiB container limit lost a peer to the OOM killer during WebTorrent and was discarded. We reran both sizes at 5,248 MiB without OOM events. The large run peaked at 4.98 GiB of container memory including tmpfs and cache.

### Disk-backed transfers

| Client | Linux 512 MiB | Mac 512 MiB |
| --- | ---: | ---: |
| Z-Torrent Rust via C | 1644.0 / 1.707 | 3374.6 / 1.063 |
| Z-Torrent Node + Rust | 1582.3 / 1.744 | 3261.4 / 1.069 |
| Z-Torrent Node JS | 464.5 / 5.715 | 885.6 / 3.651 |
| WebTorrent | 214.9 / 9.045 | 300.8 / 6.598 |
| Rakshasa libTorrent | 986.2 / 2.007 | 2317.3 / 1.059 |
| Rasterbar default | 386.4 / 3.526 | 362.7 / 2.776 |
| Rasterbar tuned | 1125.3 / 2.317 | 1403.1 / 1.582 |

#### How to read the disk results

On the Linux VM at 512 MiB, the Node.js Rust client delivered **3.41×** the throughput of the JS client while using **69% less process CPU per MiB** across both peers. On the Mac the ratio was **3.68×** and CPU cost fell **71%**. The JS client itself reached **2.16×** WebTorrent's median throughput on Linux and **2.94×** on macOS at this size.

On the M3 Pro, Rakshasa had the lowest median CPU cost per MiB. Its 1.059 ms/MiB was close to the 1.063 ms/MiB of the Rust C ABI. Differences this small should be treated as a tie. The direct Rust row uses a Python host calling the native session ABI. Both Rust rows load the same released shared library on each platform.

#### Method and limitations for disk runs

- [Linux 512 MiB](release-0.2.0-linux-512.json) ran on an Ubuntu 26.04.1 KVM guest, AMD Ryzen 7 7735HS, four vCPUs and 7.7 GiB RAM with swap disabled. The benchmark ran in a Debian Bookworm container with networking disabled except for loopback. A bind mount on the virtual disk held the data. The Linux client order started with Rust, Node + Rust, Rasterbar default, Rasterbar tuned, JS, WebTorrent and Rakshasa.
- [macOS 512 MiB](release-0.2.0-m3-pro.json) ran on an Apple M3 Pro with 18 GiB RAM and macOS 27.3. The swap-out count stayed constant throughout this series. We stopped a separate 2 GiB attempt during memory pressure. Its incomplete samples are excluded. The Mac order placed Rakshasa third and kept the other clients in the same relative order.
- Node.js 26.15.1, `@z-torrent/node` 0.2.0, `@z-torrent/native` 0.1.0, WebTorrent 3.0.21, Rakshasa libTorrent 0.16.31 and libtorrent-rasterbar 2.1.3. Rasterbar uses TCP with discovery and encryption disabled. The tuned profile also sets a 100 ms receiver tick and a 256 KiB seed send buffer low watermark. Startup delay has a larger effect on short transfers.
- One random v1 file per series, nominal size plus 17 bytes, 256 KiB pieces. Fresh peer processes and destination directory for each transfer. One warm-up per configuration, then seven rounds at 512 MiB. The starting client rotates each round. All 112 disk transfers including warm-ups passed independent SHA-256 verification.
- Single TCP loopback connection without discovery, speed caps or public peers. The timer for both Rust paths begins at torrent registration. Other receivers start at the peer connection request. Transfer figures exclude process startup, seed preparation, shutdown, durable flushes and the harness hash check. CPU is the sum of the two process CPU deltas per sample divided by the payload in MiB. Filesystem cache residency and other host activity were uncontrolled. These tests do not measure Internet throughput, WebRTC, multi-peer performance or durable storage speed.

### Transfers in RAM on Linux

The [runner](run.py) accepts `--tmpfs DIR`. Both peers use their normal file APIs, including the same piece verification, buffering, scheduling and TCP paths as the disk series. The seed, metainfo and each fresh receiver directory live on the specified memory filesystem. This isolates payload storage from physical disk performance while retaining kernel and filesystem overhead.

Follow the [release setup](#repeat-with-the-released-packages) below. Run the tests on a machine with swap disabled or in a container with swap disabled and an adequate memory limit. The default Docker shared memory mount is often too small. For the VM we used `--shm-size=4400m --memory=5248m --memory-swap=5248m` with host swap disabled. npm packages, compilers and JSON reports can remain on disk.

```sh
python3 benchmarks/native/release.py --tmpfs /dev/shm --mib 2048 --runs 7 --json ram-2048.json --checkpoint rounds.json
python3 benchmarks/native/release.py --tmpfs /dev/shm --mib 512 --runs 7 --json ram-512.json
```

The runner checks the actual filesystem and free space for both payload copies plus 16 MiB. It checks available RAM including the cgroup v2 limit when exposed, leaving a minimum of 1 GiB for other allocations. These checks are estimates. Allow extra room for other workloads. It aborts on a change to the system-wide Linux swap-out counter. Each measured sample records `block_in` and `block_out` from the child processes using `getrusage`. These counts cover peer startup through shutdown, including executable and dependency reads. They exclude the parent process, which generates the fixture, checks SHA-256 and writes the report.

The optional `--checkpoint` file is atomically replaced after each complete measured round. Its `completed_rounds` and `requested_rounds` distinguish an interrupted series from a full run. Use a separate output path for the final report.

### Repeat with the released packages

Install [Rakshasa and the Rasterbar Python bindings](#reproduce), Node 26.15.1 and Python 3.13. Set `RAK_PREFIX` to the Rakshasa installation and `INTEROP_PYTHON` to the Python interpreter with libtorrent installed. Use a disk-backed temporary directory with space for two copies of the payload and the npm install. From the repository root run

```sh
make -C native dist/rakshasa
python3 benchmarks/native/release.py --mib 512 --runs 7 --json /tmp/release-512.json
```

The [release runner](release.py) installs the pinned clients from npm in a temporary project and stages the packaged libraries beside the C ABI host. Transitive dependency versions can change. To match the Mac order, append `--engines rust-native node-rust rakshasa rasterbar rasterbar-tuned node webtorrent`. On Linux, Rakshasa was built from tag `v0.16.31` with `autoreconf -fi`, `./configure --disable-static CXXFLAGS=-O3` and the default assertions. The [adapter](rakshasa.cpp) cancels the progress timer after timing so the scheduler can shut down cleanly.

## Node binding and client overhead

Build the [native prerequisites](../../native/README.md#build) and use Python 3.11+ from the repository root.

```sh
pnpm exec turbo build --filter=@z-torrent/node
make -C native node
python3 benchmarks/native/binding.py --mib 8 64 --runs 9 --json /tmp/binding.json
```

The [polling baseline](binding-local.json), [event-driven results](binding-events.json) and [native entry comparison](binding-light.json) use a fresh process per peer, one TCP loopback connection and a fixed Rust peer. The C host (`direct`) loads the same native library as Node's `NativeSession` (`addon`). Both call `add` and `wait`. The `createClient` cases wait for `done`. The current runner loads `rust`, `rust-probe` and `addon` through the native entry point. The `rust-full` control and `js` use the main entry point, as did all Node cases in the first two runs. A separate `rust-probe` download also issues `wait` after `ready` to measure the notification delay. Probe results are excluded from the main comparison.

Each size uses one random v1 file with a 17-byte tail and 256 KiB pieces. One warm-up round precedes measured rounds with rotating order. All transfers are checked with SHA-256 after shutdown. Both throughput figures use the receiver's time from add to completion, including connection setup. Upload tests always use the C host as receiver. The direct pair supplies both baseline rows. CPU includes all process threads during the transfer. Peak RSS includes runtime startup and seed preparation. Each column reports the median. These short file-backed runs measure application completion latency with a warm filesystem cache.

## File-backed receiver storage

The [storage runner](storage.py) uses a separate benchmark build. Production sessions still use positional writes. Run from the repository root with the [native prerequisites](../../native/README.md#build) installed.

```sh
make -C native bench-storage BENCH_ARGS="--mib 512 --runs 4 --json /tmp/storage.json"
make -C native bench-storage BENCH_ARGS="--mib 2048 --runs 2 --modes pwrite mapped window"
make -C native bench-storage BENCH_ARGS="--mib 512 --runs 4 --download-mbps 0"
```

Each mode receives the same random v1 file plus a 17-byte tail with 256 KiB pieces. The seed and receiver run in separate processes on a single loopback TCP connection. The runner creates a private directory per receiver. It warms each mode once, rotates the order across measured rounds and checks SHA-256 after each transfer. The receiver's built-in limit defaults to 1,000 Mbit/s. Use `--download-mbps 0` to remove it.

- `pwrite` writes verified pieces at their file offsets as in the normal build.
- `reserved` reserves space for the whole output on the first verified write, then uses positional writes.
- `mapped` uses the same reservation and a writable shared mapping for the entire file.
- `window` reserves the same space but keeps only one 32 MiB mapping active at a time.

The [experimental writer](../../crates/engine/src/session/native/mapped.rs) only handles new single-file outputs. Resumed files use ordinary writes. The reserved, mapped and window modes serialize writes behind the same mutex. Every mode verifies each piece in the original buffer before writing. Mapped modes copy verified bytes into mapped pages. This tests the storage path only.

The transfer timer starts before adding the torrent and ends when all pieces are verified and written. The second CPU measurement includes closing the session, reopening the output and calling `fsync`. Both exclude seed preparation and the external digest check. Peak RSS is the receiver process high-water mark including resident file mappings. Filesystem cache outside the process is excluded, so RSS alone cannot measure total machine memory cost.

The M3 Pro results below show medians from [four 512 MiB rounds](storage-m3-pro-512.json) and [two 2 GiB rounds](storage-m3-pro-2048.json) at 1,000 Mbit/s. CPU is receiver process time in milliseconds per MiB. The last column is elapsed time including close and sync.

| File | Mode | Mbit/s | CPU | CPU with sync | Peak RSS MiB | Seconds with sync |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 512 MiB | pwrite | 998.7 | 2.827 | 2.832 | 27.6 | 4.303 |
| 512 MiB | reserved | 991.5 | 2.673 | 2.723 | 28.5 | 4.432 |
| 512 MiB | mapped | 993.0 | 2.284 | 2.426 | 540.7 | 4.440 |
| 512 MiB | window | 993.1 | 2.658 | 2.751 | 60.6 | 4.434 |
| 2 GiB | pwrite | 997.2 | 3.033 | 3.035 | 29.4 | 17.232 |
| 2 GiB | mapped | 988.2 | 2.847 | 2.944 | 1,968.7 | 17.714 |
| 2 GiB | window | 991.4 | 2.884 | 2.973 | 61.3 | 17.822 |

Mapping the entire file reduced receiver CPU per MiB including sync by 14.3% at 512 MiB and 3.0% at 2 GiB. The window saved 2.9% and 2.0% respectively. At 2 GiB both mapped modes took longer to finish and the smaller window still more than doubled peak RSS. The full mapping reached a peak RSS close to file size. The small number of rounds and the spread across runs limit confidence in small CPU differences.

In [four uncapped rounds at 512 MiB](storage-unlimited-m3-pro-512.json), ordinary writes led all four rounds. Reservation and write serialization also reduced throughput, so the gap from ordinary writes cannot be attributed entirely to mapping. Compared with the reserved control, full and windowed mappings were 10.4% and 9.3% slower respectively.

| Mode | Transfer MiB/s | CPU ms/MiB with sync | Seconds with sync |
| --- | ---: | ---: | ---: |
| pwrite | 4,614 | 0.852 | 0.224 |
| reserved | 3,423 | 0.837 | 0.242 |
| mapped | 3,068 | 0.909 | 0.268 |
| window | 3,106 | 0.894 | 0.266 |

All 49 transfers in the three series including warmups passed SHA-256 verification. The results favor keeping ordinary writes for general use. The benchmark reserves disk space on the first verified piece and assumes exclusive control of its temporary files. It does not test concurrent external truncation, network filesystems or I/O failures after mapping.

## Combining verified pieces with `pwritev`

The following two opt-in modes use the existing verification queue in the benchmark build. They group consecutive pieces from a single job in arrival order, with up to 1 MiB per group and no extra waiting. The receiver checks the hash of each piece in its original buffer. A bad piece stops the job, and only the verified prefix can be written. Readers are notified after a successful group write.

- `grouped` writes each piece separately with the same verification and notification timing as `pwritev`.
- `pwritev` passes the existing buffers to a single positional vectored write when at least two consecutive pieces fit in the same file. Single pieces and groups spanning files use ordinary writes.

The receiver counts calls to the Rust scalar write helper and each attempted `pwritev`, including retries. The counter excludes `fsync` and cannot see retries inside the scalar helper. These are application-level counts. The benchmark uses a fresh process for every receiver.

Run the two-way comparison or include the grouped control. The original four storage modes remain the default.

```sh
make -C native bench-storage BENCH_ARGS="--mib 2048 --runs 3 --modes pwrite pwritev"
make -C native bench-storage BENCH_ARGS="--mib 2048 --download-mbps 0 --runs 6 --modes pwrite grouped pwritev"
```

All 96 transfers including warmups passed SHA-256 verification on the M3 Pro. The [raw measurements](writev-m3-pro.json) separate the initial two-mode experiment from a second build with the grouped control. Each row gives medians within a series. CPU columns measure receiver milliseconds per MiB. System CPU is part of transfer CPU. The final two columns include close and `fsync`.

**Receiver limited to 1,000 Mbit/s**

| Series | MiB | Rounds | Mode | Mbit/s | Writes | CPU | System | CPU with sync | Seconds with sync |
| --- | ---: | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial | 512 | 4 | pwrite | 998.1 | 2,049 | 2.685 | 1.438 | 2.703 | 4.306 |
| Initial | 512 | 4 | pwritev | 997.9 | 844.5 | 1.979 | 1.141 | 1.982 | 4.305 |
| Initial | 2,048 | 3 | pwrite | 999.3 | 8,193 | 2.710 | 1.565 | 2.711 | 17.243 |
| Initial | 2,048 | 3 | pwritev | 998.7 | 3,313 | 2.934 | 1.626 | 2.936 | 17.205 |
| Control | 512 | 3 | pwrite | 996.7 | 2,049 | 2.516 | 1.410 | 2.521 | 4.311 |
| Control | 512 | 3 | grouped | 998.5 | 2,049 | 2.596 | 1.556 | 2.602 | 4.304 |
| Control | 512 | 3 | pwritev | 997.6 | 841 | 2.202 | 1.105 | 2.339 | 4.311 |

At 2 GiB the vector path reduced write calls by 59.6% but used more receiver CPU in all three pairs. Median system CPU rose by 3.9%. Peak RSS stayed close to 29 MiB. The lower median CPU at 512 MiB was sensitive to the sample. In the control series `pwritev` beat ordinary writes on transfer CPU in only one of three rounds.

**Uncapped loopback TCP**

| Series | MiB | Rounds | Mode | MiB/s | Writes | CPU | System | CPU with sync | Seconds with sync |
| --- | ---: | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial | 512 | 6 | pwrite | 4,234.9 | 2,049 | 0.758 | 0.269 | 0.895 | 0.211 |
| Initial | 512 | 6 | pwritev | 3,273.7 | 513 | 0.819 | 0.322 | 0.879 | 0.200 |
| Initial | 2,048 | 4 | pwrite | 3,546.2 | 8,193 | 0.768 | 0.289 | 0.846 | 1.121 |
| Initial | 2,048 | 4 | pwritev | 4,548.6 | 2,049 | 0.704 | 0.226 | 0.809 | 1.252 |
| Control | 512 | 6 | pwrite | 4,588.6 | 2,049 | 0.719 | 0.238 | 0.825 | 0.198 |
| Control | 512 | 6 | grouped | 3,908.3 | 2,049 | 0.778 | 0.300 | 0.855 | 0.198 |
| Control | 512 | 6 | pwritev | 3,783.5 | 513 | 0.764 | 0.288 | 0.813 | 0.200 |
| Control | 2,048 | 6 | pwrite | 4,141.4 | 8,193 | 0.756 | 0.271 | 0.860 | 1.032 |
| Control | 2,048 | 6 | grouped | 4,725.6 | 8,193 | 0.723 | 0.241 | 0.850 | 0.991 |
| Control | 2,048 | 6 | pwritev | 3,733.8 | 2,049 | 0.743 | 0.260 | 0.832 | 1.021 |

At 2 GiB the throughput advantage of `pwritev` over ordinary writes reversed between series. In the control, grouped scalar writes transferred faster than vectored writes in all six 2 GiB rounds and five of six 512 MiB rounds. Including sync, `pwritev` used 3.2% less CPU per MiB than ordinary writes at 2 GiB, with similar elapsed time. The large spread and subsecond transfer times limit the conclusions. Both new modes remain benchmark-only. These results cover a local filesystem and a single TCP peer on macOS.

## Grouping verification with ordinary writes

We repeated the comparison on the M3 Pro with the previous benchmark binary before adding timers. Each run transferred a fresh copy of the same single-file torrent over loopback TCP. Both modes used 256 KiB pieces and made exactly one positional write per piece, including the 17-byte tail. Each mode warmed up once. Measured pairs alternated order. CPU columns show median receiver milliseconds per MiB. The last two columns include session close and file sync.

| MiB | Mode | MiB/s | CPU | System | CPU with sync | Seconds with sync |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 512 | pwrite | 4,568.7 | 0.724 | 0.239 | 0.855 | 0.224 |
| 512 | grouped | 3,907.3 | 0.790 | 0.297 | 0.897 | 0.224 |
| 2,048 | pwrite | 3,441.3 | 0.789 | 0.295 | 0.881 | 1.150 |
| 2,048 | grouped | 4,271.4 | 0.736 | 0.250 | 0.861 | 1.057 |

At 2 GiB grouping won eight of ten pairs on transfer speed and eight on transfer CPU. The median throughput gain was 24.1%. Including sync, grouping won only five pairs on CPU. At 512 MiB grouping lost all eight pairs on transfer speed and seven on transfer CPU.

The instrumented build adds a third mode, `prehash`. It checks a run of adjacent pieces first, then writes and publishes each verified piece individually. The `grouped` mode uses the same hash order but takes the write guard once, updates progress under one lock and notifies range readers once per run. Both still send individual HAVE messages. Ordinary `pwrite` interleaves hashing, writing and publishing one piece at a time and releases its reservations earlier.

```sh
make -C native bench-storage BENCH_ARGS="--mib 2048 --download-mbps 0 --runs 6 --modes pwrite prehash grouped"
make -C native bench-storage BENCH_ARGS="--mib 512 --download-mbps 0 --runs 6 --modes pwrite prehash grouped"
make -C native bench-storage BENCH_ARGS="--mib 512 --download-mbps 1000 --runs 3 --modes pwrite prehash grouped"
make -C native bench-storage BENCH_ARGS="--mib 2048 --download-mbps 1000 --runs 2 --modes pwrite grouped"
```

The runner sums elapsed time across concurrent verification workers. Write time includes acquiring the write guard and writing the verified buffers. Progress time includes acquiring the progress lock, updating piece and file state and notifying readers. Both timers exclude hashing. Worker times can overlap and include scheduling delays. Compare modes within each series because the counters add work to each publication.

**Six uncapped rounds per size with worker timers**

| MiB | Mode | MiB/s | CPU | System | CPU with sync | Seconds with sync | Publications | Write ms | Progress ms |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 512 | pwrite | 4,606.9 | 0.732 | 0.246 | 0.900 | 0.240 | 2,049 | 66.2 | 0.31 |
| 512 | prehash | 3,837.5 | 0.770 | 0.296 | 0.892 | 0.240 | 2,049 | 119.7 | 0.24 |
| 512 | grouped | 4,121.3 | 0.742 | 0.270 | 0.842 | 0.211 | 513 | 100.7 | 0.08 |
| 2,048 | pwrite | 4,454.7 | 0.731 | 0.249 | 0.840 | 1.051 | 8,193 | 460.6 | 1.45 |
| 2,048 | prehash | 4,747.6 | 0.713 | 0.235 | 0.836 | 1.077 | 8,193 | 279.6 | 1.07 |
| 2,048 | grouped | 4,715.6 | 0.713 | 0.232 | 0.832 | 1.051 | 2,049 | 269.1 | 0.38 |

At 2 GiB the three slowest ordinary transfers each accumulated 655–723 ms in the write path. The other three accumulated 250–266 ms, close to the grouped median. Checking adjacent pieces before issuing writes captured most of the difference while retaining individual progress updates. Grouping those updates saved less than 1 ms relative to `prehash` and won three of six races against it. At 512 MiB the ordinary path spent less time writing and led on transfer speed in five of six pairs against `grouped`. The timers locate the variation in the write path but cannot distinguish filesystem contention, cache behavior and scheduling delays.

**Receiver limited to 1,000 Mbit/s with worker timers**

| MiB | Mode | Mbit/s | CPU | System | CPU with sync | Seconds with sync | Publications | Write ms | Progress ms |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 512 | pwrite | 997.7 | 2.325 | 1.287 | 2.399 | 4.343 | 2,049 | 457.2 | 0.86 |
| 512 | prehash | 998.9 | 2.635 | 1.477 | 2.638 | 4.305 | 2,049 | 509.9 | 0.70 |
| 512 | grouped | 995.8 | 2.337 | 1.407 | 2.339 | 4.314 | 849 | 564.4 | 0.53 |
| 2,048 | pwrite | 998.9 | 2.460 | 1.417 | 2.462 | 17.200 | 8,193 | 2,142.4 | 2.59 |
| 2,048 | grouped | 996.7 | 2.424 | 1.378 | 2.425 | 17.243 | 3,377.5 | 2,259.9 | 2.21 |

Grouping used 0.5% more CPU per MiB at 512 MiB over three rounds and 1.5% less at 2 GiB over two rounds. These small differences and the uncapped regression at 512 MiB favor retaining ordinary writes. Grouping also delays visibility of the first piece until the run is written. The benchmark has no active range readers and does not measure that latency.

All 100 transfers in this follow-up, including warmups, passed the external SHA-256 check. The [raw data](grouped-m3-pro.json) separates the earlier binary (`repeat`) from the timed build (`profile`). The results cover one local TCP peer on macOS and do not establish a portable file-size threshold.

## Adaptive prehash

The [selector](../../crates/engine/src/session/native/prehash.rs) tests whether the receiver can choose between ordinary verification and `prehash` while a download is in progress. Both paths verify every piece, use ordinary positional writes, and publish each verified piece separately. All tests below used one loopback TCP peer on an M3 Pro, fresh files with a 17-byte tail, 256 KiB pieces and an independent SHA-256 check. The tables show medians. Speed is MiB/s and CPU is receiver process time in ms/MiB through the last verified write.

**Initial comparison, four pairs per size**

| MiB | Ordinary speed | Prehash speed | Ordinary CPU | Prehash CPU |
| ---: | ---: | ---: | ---: | ---: |
| 64 | 3,455 | 2,858 | 0.784 | 0.822 |
| 128 | 3,761 | 3,178 | 0.807 | 0.799 |
| 256 | 4,130 | 3,503 | 0.775 | 0.853 |
| 512 | 3,880 | 3,967 | 0.793 | 0.798 |
| 1,024 | 3,995 | 3,646 | 0.793 | 0.828 |
| 2,048 | 3,604 | 3,949 | 0.808 | 0.772 |
| 4,096 | 1,094 | 1,213 | 1.437 | 1.295 |

Ordinary verification led on speed in 18 of 20 pairs through 1 GiB. Prehash led in six of eight at 2 and 4 GiB. This suggested a 2 GiB minimum torrent size for the experiment. The smaller files completed very quickly, and the large drop in throughput at 4 GiB affected both modes.

**Selection policy**

Only full 1 MiB jobs with at least two consecutive pieces qualify. Other jobs follow the ordinary path immediately. The selector shares one timer per torrent. It measures the interval between worker starts across 64 qualifying jobs. This measures the rate at which work reaches verification, including any network and scheduling delays.

1. Begin with ordinary verification. Reset to ordinary if the sample takes 64 ms or more, including after a pause.
2. On a fast stream, try prehash for the next 64 qualifying jobs. Keep it if that window takes at least 5% less time.
3. Use the chosen mode for six more windows, subject to the same timeout, then retest. No additional buffer or wait is needed to form a group.

The size gate came from the initial comparison. The sample length, timeout, 5% margin and hold period are experimental choices. The counters report the actual bytes checked in multi-piece runs and the number of trial jobs. Each trial job represents 1 MiB.

**Independent comparison**

We fixed the policy after the first sweep. The second sweep used newly generated fixtures, reversed the size order and compared all three modes in the same instrumented build. Each mode warmed up once per size and occupied each run-order position once over three measured rounds. For torrents below 2 GiB the adaptive path always uses ordinary verification. Differences between those two columns at smaller sizes illustrate the run-to-run variation.

| MiB | Ordinary speed | Prehash speed | Adaptive speed | Ordinary CPU | Prehash CPU | Adaptive CPU | Adaptive bytes prehashed |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 64 | 3,517 | 3,073 | 3,644 | 0.774 | 0.829 | 0.765 | 0.0% |
| 128 | 3,883 | 2,997 | 3,798 | 0.765 | 0.818 | 0.766 | 0.0% |
| 256 | 4,253 | 3,627 | 4,169 | 0.737 | 0.805 | 0.742 | 0.0% |
| 512 | 4,310 | 4,170 | 4,443 | 0.755 | 0.757 | 0.737 | 0.0% |
| 1,024 | 4,637 | 4,450 | 4,726 | 0.732 | 0.738 | 0.727 | 0.0% |
| 2,048 | 3,181 | 3,478 | 3,071 | 0.797 | 0.742 | 0.821 | 31.2% |
| 4,096 | 1,131 | 634 | 1,112 | 1.386 | 1.556 | 1.416 | 17.2% |

At 2 GiB forced prehash won all three pairs on speed. The selector spent 256 MiB on trials in each run, then chose prehash for an additional 0, 384 or 768 MiB. Its median speed fell 3.5% below ordinary verification and its CPU cost rose 3.0%. Including close and sync, median elapsed time fell 2.5% and CPU cost fell 1.1%.

At 4 GiB forced prehash lost its earlier advantage. The adaptive median was 1.7% slower than ordinary verification and used 2.2% more CPU per MiB. Including close and sync, elapsed time rose 2.7% and CPU cost rose 2.4%. Ordinary throughput alone ranged from 530 to 1,196 MiB/s. Three rounds and that much noise cannot establish a dependable crossover. Keep the selector in the benchmark build and ordinary verification in normal sessions.

In a separate 2 GiB check with a 1,000 Mbit/s download limit, the selector stayed on ordinary verification throughout. The measured transfer reached 998 Mbit/s and used 2.358 ms/MiB. This single run checks the slow-stream fallback only.

All 156 transfers including warmups passed SHA-256 verification. The [raw observations](adaptive-prehash-m3-pro.json) group measured runs by initial comparison, independent validation and limited check. The initial comparison used the earlier benchmark binary without prehash counters.

To repeat the comparison on the current benchmark binary, run from the repository root.

```sh
for size in 4096 2048 1024 512 256 128 64; do
  make -C native bench-storage BENCH_ARGS="--mib $size --download-mbps 0 --runs 3 --modes pwrite prehash adaptive --json /tmp/prehash-$size.json"
done
make -C native bench-storage BENCH_ARGS="--mib 2048 --download-mbps 1000 --runs 1 --modes adaptive"
```

## Serial writes on a dedicated thread

This experiment tests whether multiple workers writing the same file slow down the Rust receiver. The two new modes use the existing verification jobs and the same positional writes. They are only available in the benchmark build. Each completed piece becomes readable after its own successful write. Each mode stops at the first bad hash and writes only the verified prefix.

- `pwrite` checks and writes one piece at a time in each worker. Up to four jobs can write concurrently.
- `prehash` checks adjacent pieces together and still permits concurrent writes.
- `locked` verifies a batch and holds a per-torrent mutex while writing and publishing its pieces.
- `writer` verifies the same batch and moves its buffers to a [dedicated thread](../../crates/engine/src/session/native/writer.rs) for the torrent. Its FIFO holds two waiting jobs in addition to the active one. Each verifier waits for its buffers or an error before completing the job. The thread writes in submission order, which can differ from file-offset order. It never waits for a missing piece.

With 256 KiB pieces, each job holds at most 1 MiB. The existing limit of four in-flight jobs per connection includes queued jobs. The runner requires at least 8 MiB for the two serial modes because smaller transfers bypass the batch pipeline. The default storage modes and the public session ABI are unchanged.

```sh
make -C native bench-storage BENCH_ARGS="--mib 512 --runs 8 --download-mbps 0 --modes pwrite prehash locked writer"
make -C native bench-storage BENCH_ARGS="--mib 2048 --runs 8 --download-mbps 0 --modes pwrite prehash locked writer"
make -C native bench-storage BENCH_ARGS="--mib 512 --runs 4 --download-mbps 1000 --modes pwrite prehash locked writer"
```

All figures are medians. CPU columns measure receiver milliseconds per MiB. Seconds with sync include closing the receiver session and calling `fsync`. Write and wait columns sum elapsed milliseconds across workers. They can overlap. Wait measures time from completion of verification until the mutex is acquired or the writer starts the job. This includes queue submission, backpressure and scheduling. It excludes time waiting for the reply after the write starts. RSS is in MiB.

**Eight uncapped rounds per size**

| MiB | Mode | MiB/s | CPU | System | CPU with sync | Seconds with sync | RSS | Write ms | Wait ms |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 512 | pwrite | 4,524.5 | 0.746 | 0.258 | 0.880 | 0.259 | 30.4 | 73.1 | – |
| 512 | prehash | 3,837.1 | 0.784 | 0.300 | 0.875 | 0.274 | 30.4 | 100.3 | – |
| 512 | locked | 2,152.3 | 0.871 | 0.397 | 0.874 | 0.274 | 30.4 | 188.5 | 332.0 |
| 512 | writer | 2,062.6 | 0.866 | 0.398 | 0.867 | 0.250 | 30.5 | 204.7 | 383.2 |
| 2,048 | pwrite | 3,431.5 | 0.800 | 0.306 | 0.884 | 1.215 | 31.1 | 770.0 | – |
| 2,048 | prehash | 4,502.5 | 0.728 | 0.244 | 0.857 | 1.146 | 31.1 | 281.5 | – |
| 2,048 | locked | 3,498.5 | 0.792 | 0.302 | 0.882 | 1.057 | 31.0 | 374.8 | 270.8 |
| 2,048 | writer | 3,362.9 | 0.784 | 0.306 | 0.858 | 1.000 | 31.1 | 461.6 | 549.3 |

At 512 MiB both serial modes lost every round to ordinary writes on transfer speed. The dedicated writer cut the median time after transfer completion from 140.9 ms to 1.2 ms. Including sync it won four of eight pairs on elapsed time. At 2 GiB it won three of eight pairs on transfer speed and six of eight including sync. Median time after transfer completion fell from 625.3 ms to 344.2 ms. These are medians of individual time differences. The separate cost of `fsync` was not measured.

The mutex alone won all eight 2 GiB pairs against ordinary writes on elapsed time including sync. The dedicated thread had the lowest median elapsed time including sync but ranged from 0.755 to 2.980 seconds. Parallel `prehash` led on transfer speed and transfer CPU in seven of eight pairs against ordinary writes at 2 GiB. It lost seven of eight on speed at 512 MiB.

**Four rounds with the receiver limited to 1,000 Mbit/s**

| MiB | Mode | Mbit/s | CPU | System | CPU with sync | Seconds with sync | RSS | Write ms | Wait ms |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 512 | pwrite | 993.2 | 2.744 | 1.646 | 2.749 | 4.326 | 29.1 | 687.8 | – |
| 512 | prehash | 998.4 | 2.485 | 1.489 | 2.488 | 4.304 | 28.2 | 504.4 | – |
| 512 | locked | 997.0 | 2.575 | 1.593 | 2.578 | 4.309 | 28.9 | 527.0 | 87.2 |
| 512 | writer | 997.8 | 2.812 | 1.644 | 2.814 | 4.305 | 28.1 | 517.7 | 56.6 |

At the cap all modes came within 1% of the target. The dedicated writer used 2.5% more CPU per MiB than ordinary writes and won just one of four pairs on CPU. Keep ordinary writes as the default. Serializing writes can reduce the time spent finishing the file, but does not consistently improve streaming throughput or CPU efficiency.

The [raw results](writer-m3-pro.json) cover one loopback TCP connection and fresh files on the M3 Pro. Each mode warmed up once per series and rotated through all positions in the run order. All 92 transfers including warmups passed SHA-256 verification. The results describe this filesystem and workload. They do not measure random seeks, public swarms or sustained transfers across many torrents.

## Receiver CPU with a 1 Gbit/s download limit

The [native receiver](../../crates/engine/src/session/native/peer.rs) now groups completed pieces while download budget is available. If the next block must wait, the receiver starts verification and file writes before sleeping. Existing per-piece hashes, the 1 ms collection target and the rate limiter settings are unchanged.

On the M3 Pro the same original Rust seed served both versions over localhost TCP. Each test used 256 KiB v1 pieces, a 17-byte tail and fresh output files. The 512 MiB comparison rotated three builds for three rounds after a warmup. The 2 GiB check ran both receivers twice in opposite orders without a separate warmup. All values are medians. CPU measures the receiver process during transfer, with 100% representing one core.

| File | Build | Payload Mbit/s | Receiver CPU | CPU ms/MiB |
| --- | --- | ---: | ---: | ---: |
| 512 MiB | Original | 995.99 | 34.78% | 2.919 |
| 512 MiB | Batched | 997.47 | 30.01% | 2.520 |
| 2 GiB | Original | 994.21 | 35.20% | 2.970 |
| 2 GiB | Batched | 997.52 | 31.87% | 2.680 |

Receiver CPU time per MiB fell in all five pairs, by 13.6% at 512 MiB and 9.8% at 2 GiB. Most of the large-file savings came from system CPU time, which fell from 1.748 to 1.494 ms/MiB. All 43 transfers across the [profiling and implementation trials](diagnostics.md#cpu-during-rate-limited-downloads) passed an independent SHA-256 check. The [raw measurements](limited-rx-m3-pro.json) include per-process resource counters. This change targets the built-in download limiter. External link shaping and public swarm throughput were outside the comparison.

To run the current build on a large file with its own limit, use

```sh
make -C native rust-native
ZT_RUST_NATIVE_ONLY=1 python3 benchmarks/native/run.py --engines rust-native \
  --download-mbps 1000 --mib 2048 --piece-kib 256 --runs 2
```

## Native session rate limiter

[Raw samples](limiter-m3-pro.json) compare the previous Rust limiter with the [shared schedule](../../crates/engine/src/session/native/limit.rs) on the M3 Pro. Both ends used the same standalone build on a single loopback TCP connection. Only one direction was limited per run. Each pair transferred the same random file for that rate, with 256 KiB v1 pieces and a 17-byte tail. We alternated build order for four measured rounds after a warmup. All 60 transfers passed SHA-256 verification.

Values are medians, before → after. CPU time and timer completions refer to the limited endpoint. Each temporary instrumented build incremented one relaxed atomic counter after each completed limiter sleep. These counts exclude other runtime wakeups. The normal library has no counter.

| Limited side | Limit Mbit/s | File MiB | Payload Mbit/s | CPU ms/MiB | Limiter timers/s |
| --- | ---: | ---: | ---: | ---: | ---: |
| Receiver | 100 | 32 | 99.81 → 99.84 | 5.440 → 4.445 | 753 → 200 |
| Receiver | 500 | 64 | 261.59 → 497.28 | 3.033 → 2.606 | 998 → 198 |
| Receiver | 1,000 | 128 | 262.88 → 995.55 | 3.839 → 2.681 | 999 → 187 |
| Seed | 100 | 32 | 99.65 → 99.81 | 5.372 → 3.659 | 741 → 199 |
| Seed | 500 | 64 | 260.80 → 496.74 | 3.177 → 1.271 | 994 → 197 |
| Seed | 1,000 | 128 | 261.82 → 995.05 | 2.796 → 0.923 | 998 → 186 |

At 1,000 Mbit/s the receiver used 30% less CPU time per MiB and the seed used 67% less. The higher throughput raised average CPU usage during the transfer from 12.0% to 31.9% of one core on the limited receiver and from 8.7% to 10.9% on the limited seed. For a comparison with Rakshasa at matched throughput, see the external link test below.

In a [separate check of the uninstrumented build](limiter-large-m3-pro.json), each transfer used 2 GiB plus 17 bytes. With the download limit set to 1,000 Mbit/s, the receiver reached 997.09 Mbit/s in 17.23 s and averaged 35.65% of one core. With only the upload limit set to 1,000 Mbit/s, the seed reached 997.38 Mbit/s in 17.22 s and averaged 14.60% of one core. These are single transfers on localhost.

The [first uncapped comparison](limiter-uncapped-m3-pro.json) showed a possible slowdown from 4,887 to 3,887 MiB/s over four rounds. We then added an atomic rate check to skip locking and scheduling when a direction is unlimited. All measurements above predate that final change.

In the [six-round uncapped comparison](limiter-fast-m3-pro.json) the original build reached a median 2,984 MiB/s and the final build reached 3,142 MiB/s. The final build led in four rounds, with a range of 2,876–3,801 MiB/s. Pair CPU was 1.055 versus 1.067 ms/MiB. Both series used alternating order after a warmup. Speeds varied substantially even for the unchanged original build, so the results do not establish a consistent uncapped speedup.

The [final standalone build](limiter-fast-large-m3-pro.json) repeated the 2 GiB check without instrumentation. Limiting only the receiver to 1,000 Mbit/s yielded 993.61 Mbit/s with 37.17% receiver CPU. Limiting only the seed yielded 999.36 Mbit/s with 13.46% seed CPU. Both transfers completed in about 17.2 seconds. All 30 large-file transfers across the two checks and the uncapped comparisons passed SHA-256 verification.

To measure the current build without instrumentation, use one of `--download-mbps` or `--upload-mbps`. The latter requires a native Rust seed.

```sh
make -C native rust-native
for side in download upload; do
  for pair in 100:32 500:64 1000:128; do
    ZT_RUST_NATIVE_ONLY=1 python3 benchmarks/native/run.py --engines rust-native \
      "--$side-mbps" "${pair%:*}" --mib "${pair#*:}" --piece-kib 256 --runs 4
  done
done
```

## CPU at fixed link rates

The [runner](run.py) can pace the TCP stream between two clients with `--mbps`. A separate loopback relay limits the seed-to-receiver direction including protocol bytes. Requests travel back unrestricted. The relay uses writes of up to one millisecond of traffic and allows up to five milliseconds of catch-up after scheduling delays. Its CPU time is excluded. Packet loss, Internet latency and multiple peers are outside this test.

On the M3 Pro each engine ran on both ends in separate processes with discovery disabled. For each rate both used the same random v1 file with 256 KiB pieces, a 17-byte tail and a fresh destination per transfer. File size scaled with the rate to keep transfers near eight seconds. After a warmup per engine, four measured rounds alternated which engine went first. The Rakshasa adapter now uses its completion callback to avoid polling every millisecond during transfer.

CPU percentages are process CPU seconds divided by transfer seconds, with 100% representing one core. Pair CPU adds both processes within each run. Numbers are medians. Startup, seed preparation, shutdown and the external SHA-256 check are excluded. Rust timing includes adding the torrent on the receiver, Rakshasa timing starts at the peer connection request.

| Link Mbit/s (samples) | Client | Payload Mbit/s | Receiver CPU | Seed CPU | Pair CPU | Receiver ms/MiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| [100](link-100-m3-pro.json) | Rust native | 99.88 | 7.81% | 1.85% | 9.66% | 6.562 |
| 100 | Rakshasa | 99.85 | 9.40% | 1.96% | 11.36% | 7.901 |
| [500](link-500-m3-pro.json) | Rust native | 499.49 | 20.17% | 7.64% | 27.85% | 3.388 |
| 500 | Rakshasa | 498.61 | 22.18% | 7.48% | 29.65% | 3.729 |
| [1,000](link-1000-m3-pro.json) | Rust native | 996.77 | 28.89% | 10.67% | 39.58% | 2.436 |
| 1,000 | Rakshasa | 987.08 | 33.47% | 12.77% | 46.24% | 2.849 |

Rust used less receiver CPU time per MiB in 11 of the 12 paired rounds. The median savings were 16.9%, 9.1% and 14.5% respectively. At 1,000 Mbit/s the receiver CPU ranges overlapped (21.2–34.5% for Rust and 29.7–35.5% for Rakshasa). All 30 transfers in the three completed series including warmups passed SHA-256 verification.

The first 500 Mbit/s series stopped after both warmups when the Rakshasa receiver timed out after 60 seconds. The cause was not established. We added a 20-second progress check to the adapter and repeated the entire series. The check never fired during the successful eight-second transfers.

After [installing dependencies](#reproduce), run from the project root.

```sh
make -C native rust-native dist/rakshasa
for rate in 100 500 1000; do
  ZT_RUST_NATIVE_ONLY=1 python3 benchmarks/native/run.py --engines rust-native rakshasa \
    --mbps "$rate" --mib "$((96 * rate / 100))" --piece-kib 256 --runs 4 \
    --json "/tmp/link-$rate.json"
done
```

### Original receiver limits

The separate `--download-mbps` mode connects peers directly and sets the receiving session's own download limit in bytes per second. It measures how closely each implementation approaches a configured ceiling. Actual speeds differed substantially, so use the external link test above for CPU comparisons at matched rates. Each row uses a warmup and two measured transfers per engine, including connection startup.

| Limit Mbit/s (samples) | File MiB | Rust native Mbit/s | Rakshasa Mbit/s |
| --- | ---: | ---: | ---: |
| [100](cap-100-m3-pro.json) | 32 | 99.75 | 65.86 |
| [500](cap-500-m3-pro.json) | 32 | 259.87 | 153.32 |
| [1,000](cap-1000-m3-pro.json) | 32 | 261.85 | 152.30 |
| [1,000](cap-1000-large-m3-pro.json) | 256 | 262.74 | 616.43 |

Increasing the file size eightfold barely changed Rust throughput. Rakshasa reached a substantially higher average on the larger file. On that run the Rust receiver spent 4.401 CPU ms/MiB and Rakshasa spent 1.096. All 24 transfers including warmups passed SHA-256 verification.

Rust [charges each received block](../../crates/engine/src/session/native/peer.rs) against a [session deadline](../../crates/engine/src/session/native/limit.rs). At 1,000 Mbit/s a 16 KiB block corresponds to 131 microseconds. The original scheduler reset a past deadline to the current time, discarding credit for late wakeups. The observed ceiling was consistent with two blocks per millisecond. The commands below run the same cases with the installed build.

```sh
for rate in 100 500 1000; do
  ZT_RUST_NATIVE_ONLY=1 python3 benchmarks/native/run.py --engines rust-native rakshasa \
    --download-mbps "$rate" --mib 32 --piece-kib 256 --runs 2 --json "/tmp/cap-$rate.json"
done
ZT_RUST_NATIVE_ONLY=1 python3 benchmarks/native/run.py --engines rust-native rakshasa \
  --download-mbps 1000 --mib 256 --piece-kib 256 --runs 2 --json /tmp/cap-1000-large.json
```

## Native session download optimization

[Raw samples](native-rx-m3-pro-2048.json) compare the saved standalone Rust build before this change (`before`), the [batched receiver](diagnostics.md#native-session-receiver-experiments) (`rust-native`) and Rakshasa libTorrent 0.16.31. On an Apple M3 Pro with 18 GiB RAM each configuration ran on both ends of a TCP loopback connection with discovery disabled, separate processes and fresh output files. All used one random 2 GiB plus 17 bytes, 256 KiB v1 pieces, a warmup and six timed rounds with rotating order. All 21 outputs passed SHA-256 verification. The system swap-out counter stayed unchanged.

| Client | Median MiB/s | Range, MiB/s | Receiver CPU ms/MiB | Pair CPU ms/MiB | Pair cores | Setup + transfer, s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Rust native, batched | 4,674 | 3,801–5,139 | 0.732 | 0.928 | 4.34 | 1.350 |
| Rust native, original | 3,487 | 2,997–3,662 | 0.909 | 1.117 | 3.87 | 1.496 |
| Rakshasa | 2,439 | 2,368–2,492 | 0.746 | 0.983 | 2.40 | 1.724 |

Compared with the original build, throughput rose 34% and receiver CPU time per MiB fell 19.5%. The new build exceeded 3 GiB/s in every measured round. Its speed varied more than Rakshasa's. The receiver CPU advantage over Rakshasa was small and occurred in three of six rounds. The pair used less CPU time per MiB in all six rounds.

Pair cores measure summed CPU seconds divided by transfer seconds. A faster transfer can keep more cores busy while consuming less total CPU time. All columns except the ranges show medians of per-run values. Throughput and CPU exclude seed preparation. Including setup, the pair spent 1.371, 1.563 and 1.451 CPU ms/MiB respectively. Rust starts timing before adding the torrent on the receiver, Rakshasa at peer connection. Process startup, shutdown, durable flushes and the external digest check are excluded.

To compare the current receiver with Rakshasa after [installing dependencies](#reproduce), run

```sh
make -C native rust-native dist/rakshasa
ZT_RUST_NATIVE_ONLY=1 python3 benchmarks/native/run.py --engines rust-native rakshasa --mib 2048 --piece-kib 256 --runs 6
```

## Native session and other clients

[Raw samples](native-clients-m3-pro-2048.json) from an Apple M3 Pro with 18 GiB of RAM. This run used the standalone Z-Torrent Rust library built without the legacy engine, Rakshasa libTorrent 0.16.31, libtorrent-rasterbar 2.1.3, Node.js 26.15.1 and WebTorrent 3.0.21. Each configuration ran on both ends of a single loopback TCP connection in separate processes. All used the same random file of 2 GiB plus 17 bytes, 256 KiB v1 pieces and fresh download directories. All 42 downloads passed SHA-256 verification. The system swap-out counter did not change.

Each configuration warmed up once. Six measured rounds rotated the starting position so every configuration occupied every position once. The table shows medians except for the transfer range. CPU costs are process milliseconds per MiB. Pair CPU and combined times are summed per run before taking medians.

| Client | MiB/s | Range, MiB/s | Seed CPU | Receiver CPU | Pair CPU | Seed setup, s | Setup + transfer, s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Z-Torrent Rust native | 3,098 | 2,180–3,397 | 0.212 | 0.919 | 1.131 | 0.909 | 1.566 |
| Rakshasa | 2,442 | 2,381–2,464 | 0.230 | 0.742 | 0.973 | 0.900 | 1.745 |
| Rasterbar tuned | 1,871 | 1,795–1,936 | 0.533 | 1.030 | 1.567 | 0.930 | 2.010 |
| Rasterbar default | 1,323 | 849–1,330 | 0.504 | 1.111 | 1.618 | 0.928 | 2.478 |
| Z-Torrent Node.js | 1,095 | 1,071–1,108 | 1.279 | 1.630 | 2.913 | 0.988 | 2.858 |
| WebTorrent | 380 | 371–382 | 1.658 | 3.514 | 5.183 | 0.982 | 6.403 |

Rust led Rakshasa in five of six rounds. Its median throughput was 27% higher and transfer CPU cost was 16% higher. The extra CPU cost was on the receiver. Including seed setup, Rust saved 0.179 s and used 1.576 versus 1.447 CPU ms/MiB. The tuned Rasterbar configuration sets a 100 ms receiver tick and a 256 KiB seed send buffer low watermark. Median first payload time fell from 502 to 101 ms.

Transfer timing includes the Rust receiver's torrent registration and file opening. The other receivers start timing at the peer connection request after initial setup. Rates and CPU exclude seed preparation, process startup, shutdown, durable flushes and the harness integrity check. Peer discovery was disabled. Results describe local file-backed transfers with uncontrolled filesystem cache residency.

```sh
make -C native rust-native dist/rakshasa
ZT_RUST_NATIVE_ONLY=1 python3 benchmarks/native/run.py --engines rust-native rakshasa rasterbar rasterbar-tuned node webtorrent --mib 2048 --piece-kib 256 --runs 6
```

## Native session engine

The commands in the historical comparisons below that include `rust-session`, `rust-prepared`, `ZT_BENCH_SCAN` or `libztorrent_rust_bench` require the original checkout. To compare current Rust sessions, run

```sh
make -C native rust
python3 benchmarks/native/run.py --engines rust-native rust-ram --mib 64 --runs 3
```

The [native session](../../native/SESSION.md) and the compatibility engine ran through the same C API and [Python adapter](managed.py). Both downloaded to fresh files and verified an existing file before seeding. Each engine exchanged data with another instance of itself over a single TCP connection on an M3 Pro. Discovery was disabled. [Raw samples](native-session-m3-pro-2048.json) cover five rotating rounds after one warmup, with the same random 2 GiB plus 17 bytes and 256 KiB pieces. All 24 transfers passed a separate SHA-256 check.

| Engine | Median MiB/s | Range MiB/s | CPU ms/MiB, both peers | Seed setup, s | Setup + transfer, s |
| --- | ---: | ---: | ---: | ---: | ---: |
| Z-Torrent session (`rust-native`) | 3,108 | 2,964–3,378 | 1.127 | 0.902 | 1.561 |
| librqbit session (`rust-session`) | 582 | 569–584 | 3.651 | 0.859 | 4.391 |
| Direct (`rust`) | 2,875 | 2,652–2,997 | 1.245 | Included | 0.712 |
| Direct, prepared seed (`rust-prepared`) | 4,551 | 3,781–4,576 | 0.804 | 0.405 | 0.857 |

The native session transferred data 5.34 times as fast as the compatibility engine and used 69% less process CPU time per MiB. Including seed setup, the time ratio was 2.81. The last column is the median of each run's combined times. Transfer rates and CPU exclude separate seed setup, client startup, shutdown and the external file check. The ordinary direct seed verifies during transfer. Direct receivers map the output before timing. The prepared seed holds a verified copy in RAM.

These are localhost results with a warm filesystem cache. Public swarms, startup from a magnet, uTP and simultaneous downloads can have different bottlenecks.

```sh
make -C native rust
python3 benchmarks/native/run.py --engines rust-native rust-session rust-prepared rust --mib 2048 --piece-kib 256 --runs 5
```

## Managed Rust sessions

This earlier run uses the librqbit compatibility engine for the session row. [Raw samples](sessions-m3-pro-2048.json) compare each engine against itself on the M3 Pro. A single loopback TCP connection transferred the same random 2 GiB plus 17 bytes with 256 KiB pieces. Each pair had one warmup and three measured runs in rotating order. All 12 outputs passed SHA-256 verification.

| Rust mode | Median MiB/s | Range MiB/s | Total CPU ms/MiB | Seed preparation, seconds |
| --- | ---: | ---: | ---: | ---: |
| [Session](../../native/SESSION.md) | 576 | 569–577 | 3.704 | 0.842 |
| Direct | 2,987 | 2,874–2,998 | 1.232 | Included |
| Direct with prepared seed | 4,259 | 4,171–4,508 | 0.810 | 0.407 |

The session run uses an explicit peer with DHT and trackers disabled. The timer includes adding the torrent on the receiver, opening its files and waiting for completion. Direct receivers map the output before timing. Preparation, process startup, session startup and shutdown are outside transfer and CPU measurements. Direct mode with an ordinary seed checks its input during transfer. The session engine uses its own file I/O, scheduling and verification. These results measure the combined cost of those differences on a single connection.

```sh
make -C native rust
python3 benchmarks/native/run.py --engines rust-session rust-prepared rust --mib 2048 --piece-kib 256 --runs 3
```

## Adaptive download verification

[Raw samples and worker counts](rust-adaptive-m3-pro.json) on the M3 Pro compare the saved three-worker Rust receiver (`fixed`) with the [adaptive receiver](../../native/README.md#rust-download-verification). Each comparison used a shared random v1 payload with a 17-byte tail, 256 KiB pieces, a file-backed receiver, one warmup, alternating order and five measured runs per receiver. Columns show medians. CPU measures just the receiving process in ms per MiB. All 39 transfers including the variable-rate tests and warmups passed SHA-256 verification.

| TCP seed and payload | Fixed MiB/s | Adaptive MiB/s | Fixed receiver CPU | Adaptive receiver CPU |
| --- | ---: | ---: | ---: | ---: |
| Node.js, 12 MiB/s setting, 24 MiB | 12.43 | 12.42 | 3.887 | 3.239 |
| Node.js, 120 MiB/s setting, 128 MiB | 136.56 | 135.37 | 1.335 | 1.118 |
| Prepared Rust, unlimited, 2 GiB | 5,102 | 4,917 | 0.641 | 0.648 |

The Node.js limiter allows a startup burst, so the measured average can exceed its setting. These are localhost tests without simulated Internet latency or packet loss. At the lower setting verification stayed on the receiving thread. At the higher setting one worker started during the burst and retired in every run. Receiver CPU per MiB fell by 17% and 16% respectively. With the prepared Rust seed, all runs reached three workers. Median throughput was 3.6% lower with adaptation. The ranges overlapped at 4,733–5,226 MiB/s for fixed and 4,804–5,094 MiB/s for adaptive. Transfer timing excludes seed preparation.

For the variable-rate test, the Node.js seed switched between 32 MiB/s and unlimited every quarter of a 256 MiB transfer. Both measured runs went from zero to one to two workers, returned to zero, then grew to one and two again on the same connection. The JSON records each change as a pair of completed piece count and new worker count. The saved fixed build predates this controller.

To repeat the adaptive cases on macOS, build the workspace Node.js client and native dependencies as described [below](#reproduce). The instrumented library reports worker changes on stderr. The upload schedule applies only to the JS seed, with zero meaning unlimited.

```sh
make -C native dist/libztorrent_rust_bench.dylib
export ZT_BENCH_SCAN=1 ZT_BENCH_WORKERS=1
ZT_BENCH_UPLOAD_MIB=12 python3 benchmarks/native/run.py --seed node --engines rust --mib 24 --piece-kib 256 --runs 5
ZT_BENCH_UPLOAD_MIB=120 python3 benchmarks/native/run.py --seed node --engines rust --mib 128 --piece-kib 256 --runs 5
ZT_BENCH_UPLOAD_MIB=32,0,32,0 python3 benchmarks/native/run.py --seed node --engines rust --mib 256 --piece-kib 256 --runs 2
python3 benchmarks/native/run.py --seed rust-prepared --engines rust --mib 2048 --piece-kib 256 --runs 5
```

## Parallel download verification

[Five runs per pair](rust-download-m3-pro-2048.json) after one warmup, with rotating order on the M3 Pro. Each pair transferred the same random 2 GiB plus 17 bytes over a single localhost TCP connection between separate processes. Pieces were 256 KiB, v1. All 30 downloaded files matched the expected SHA-256. The receiver used a file mapping. `previous` identifies the saved release build that verified downloads on the receiving thread.

| Pair | Transfer MiB/s | Transfer seconds | Pair CPU ms/MiB | With setup MiB/s | Pair CPU with setup ms/MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Rust before | 1,371.5 | 1.493 | 1.176 | 1,371.5 | 1.176 |
| Rust after | 3,002.7 | 0.682 | 1.232 | 3,002.7 | 1.232 |
| Prepared Rust seed to previous receiver | 1,621.2 | 1.263 | 0.731 | 1,234.7 | 1.234 |
| Prepared Rust seed to updated receiver | 5,142.4 | 0.398 | 0.771 | 2,590.1 | 1.269 |
| Rakshasa 0.16.31 | 2,432.9 | 0.842 | 0.976 | 1,198.8 | 1.446 |

With the same prepared seed implementation, the updated receiver delivered 3.17 times the throughput at 5.6% higher pair CPU time per MiB. Average CPU usage during the transfer rose from 1.19 to 3.97 cores across both processes. For ordinary Rust the speedup was 2.19 times with 4.7% higher CPU per MiB. The ordinary seed still spends about 235 ms verifying the input inside the timer.

The prepared seed holds a private 2 GiB copy and took 395 ms to load and verify for the updated receiver. Rakshasa spent 866 ms preparing its seed. Columns with setup include those costs per sample. All columns show medians. Startup and durable disk flushes are excluded. Results apply to this loopback workload. See the [worker count and direct read experiments](diagnostics.md#rust-receiver-experiments) for the selection of three workers and buffered reads.

To compare the current builds after [installing dependencies](#reproduce), run the following from the project root.

```sh
make -C native rust dist/rakshasa dist/libztorrent_rust_bench.dylib
ZT_BENCH_SCAN=1 python3 benchmarks/native/run.py --engines rust rust-prepared rakshasa --mib 2048 --piece-kib 256 --runs 5 --json /tmp/downloads.json
```

## All clients before parallel download verification

[Raw samples](clients-m3-pro-2048.json) from an Apple M3 Pro with 18 GiB of RAM, Node.js 26.15.1, WebTorrent 3.0.21, Rust 1.95, Blood 0.0.20, libtorrent-rasterbar 2.1.3 and Rakshasa libTorrent 0.16.31. All eight configurations used the same random 2 GiB file plus 17 bytes, 256 KiB v1 pieces and a single TCP loopback connection between separate processes. Each ran once to warm up and five times for measurement, rotating the starting configuration each round. All 48 downloads passed SHA-256 verification. The system swap-out counter stayed unchanged between checks before and after the run. File cache residency was uncontrolled.

| Client on both ends | With setup MiB/s | With setup s | Pair CPU with setup ms/MiB | Transfer MiB/s | Transfer range MiB/s | Pair CPU during transfer ms/MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Z-Torrent Rust | 1,371.5 | 1.493 | 1.180 | 1,371.5 | 1,349–1,401 | 1.180 |
| Z-Torrent Rust with prepared seed | 1,242.8 | 1.648 | 1.237 | 1,630.5 | 1,575–1,650 | 0.737 |
| Rakshasa | 1,192.9 | 1.717 | 1.447 | 2,427.4 | 2,408–2,467 | 0.981 |
| Rasterbar tuned | 1,024.8 | 1.998 | 2.020 | 1,905.7 | 1,838–1,960 | 1.544 |
| Rasterbar default | 820.6 | 2.496 | 2.104 | 1,282.4 | 1,191–1,339 | 1.622 |
| Z-Torrent Blood | 789.2 | 2.595 | 1.640 | 789.2 | 714–804 | 1.640 |
| Z-Torrent Node.js | 708.6 | 2.890 | 3.920 | 1,080.1 | 1,054–1,099 | 2.905 |
| WebTorrent | 313.5 | 6.533 | 6.135 | 369.0 | 367–380 | 5.153 |

The transfer timer starts at the receiver's connection request. Ordinary Rust and Blood verify the seed inside this interval. The columns with setup include [separately timed seed preparation](diagnostics.md#timing-definitions) where applicable. CPU sums both processes. Each column gives the median of the per-run values except the transfer range. Startup, forced disk flushes and the harness SHA-256 check are excluded.

Ordinary Rust led with setup included, using 18% less CPU per MiB than Rakshasa. Rust spent 235 ms verifying the input during the transfer. Rakshasa spent 878 ms preparing the seed before the connection and led during the transfer. Prepared Rust had the lowest transfer CPU cost and required an extra payload-sized allocation. The tuned Rasterbar case used a 100 ms receiver tick and a 256 KiB seed send buffer low watermark. Median first payload time fell from 502 to 100 ms.

After [installing the dependencies](#reproduce), run from the project root.

```sh
make -C native all
make -C native diagnose BENCH_ARGS="--clients --mib 2048 --piece-kib 256 --runs 5 --json /tmp/clients.json"
```

## Rust transfer optimizations

The [2 GiB comparison](rust-m3-pro-2048.json) ran the previous Rust release build (`base`) and the updated build in the same session on the M3 Pro after freeing memory. Both used the benchmark feature to time seed verification. Each mode used two processes over TCP, 256 KiB v1 pieces, a 17-byte tail, one warmup, five timed transfers and rotating order. All received files passed SHA-256 verification. The earlier six-engine run below had different memory pressure.

| Rust mode | MiB/s | Seconds | Seed CPU ms/MiB | Receiver CPU ms/MiB | Pair CPU ms/MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Previous, mapped file | 761.1 | 2.691 | 0.854 | 0.817 | 1.682 |
| Updated, mapped file | 1,403.8 | 1.459 | 0.559 | 0.597 | 1.154 |
| Prepared snapshot, transfer only | 1,612.1 | 1.270 | 0.133 | 0.606 | 0.739 |

The ordinary Rust call improved median throughput by 84% and reduced combined CPU time per MiB by 31%. The sender checked the file in 235 ms instead of 999 ms using up to four threads. Median throughput after subtracting the check from each sample rose from 1,217 to 1,673 MiB/s. The wire reader processes multiple frames per read, the receiver refills a half-empty window of 64 requests, and the sender batches replies to requests already buffered. It flushes before waiting for more input. Average combined CPU usage during the shorter transfer rose from 1.28 to 1.62 cores.

`rust-prepared` uses the reusable Rust seed with a standard file-backed receiver. The snapshot takes a payload-sized allocation and a median 405 ms to load and verify. Including preparation for each sample gives 1,223.4 MiB/s and 1.247 CPU ms/MiB. For one transfer the ordinary call wins. Using the median times, the snapshot would save wall time from about the third sequential transfer. Each benchmark process prepares a fresh snapshot, so this crossover is an estimate.

In the separate [512 MiB memory comparison](rust-m3-pro-ram-512.json) the old and new Rust pairs reached 928.1 and 1,597.6 MiB/s with preloaded data, including the seed check. The Node.js TCP control with receiver-side piece verification reached 1,631.2 MiB/s. Its sender skips the initial piece check and BitTorrent messaging. Pair CPU was 1.353, 1.049 and 0.850 ms/MiB respectively.

To run the current modes on macOS, use the commands below. The storage report includes the snapshot preparation in the `+setup` columns. The `base` labels identify the saved pre-change library used for this comparison.

```sh
make -C native dist/libztorrent_rust_bench.dylib
python3 benchmarks/native/diagnose.py --storage --mib 2048 --piece-kib 256 --runs 5
ZT_BENCH_SCAN=1 python3 benchmarks/native/run.py --engines rust-ram tcp-sha1 --mib 512 --piece-kib 256 --runs 5
```

## What limits localhost transfers?

The default test uses two independent processes, one TCP connection and two files. The OS may cache their pages. The receiver still handles socket reads, tracks requests, assembles blocks, verifies pieces and updates storage. A 2 GiB v1 file with the 17-byte tail and 256 KiB pieces has 8,193 pieces and 131,073 standard block requests including the short last request.

### Earlier six-client run on 2 GiB before the Rust optimizations

[Raw measurements](six-m3-pro-2048.json) on an Apple M3 Pro with 18 GiB of RAM, Node.js 26.15.1, WebTorrent 3.0.21, libtorrent-rasterbar 2.1.3 and Rakshasa libTorrent 0.16.31. Each client ran against itself on loopback with default settings for the benchmark adapters. The seed file was shared across all engines. All 36 transfers passed SHA-256 verification. Each column shows the median of five runs after a warmup, except the throughput range. Pair CPU is summed per transfer before taking the median.

| Client | MiB/s | Min–max MiB/s | Seconds | Seed CPU ms/MiB | Receiver CPU ms/MiB | Pair CPU ms/MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Z-Torrent Node.js | 704.1 | 576.8–782.6 | 2.91 | 1.976 | 2.386 | 4.317 |
| Rasterbar | 477.8 | 458.1–488.4 | 4.29 | 0.918 | 1.344 | 2.255 |
| WebTorrent | 370.8 | 344.2–377.6 | 5.52 | 2.130 | 4.108 | 6.238 |
| Rakshasa | 278.0 | 251.0–328.7 | 7.37 | 0.683 | 1.214 | 1.887 |
| Z-Torrent Rust | 139.2 | 117.5–154.0 | 14.72 | 1.468 | 1.258 | 2.711 |
| Z-Torrent Blood | 118.3 | 107.7–148.2 | 17.31 | 1.714 | 1.316 | 3.067 |

Z-Torrent Node.js had the highest throughput in this run and used 31% less CPU per MiB than WebTorrent. Rakshasa used the least CPU per MiB. Median combined CPU seconds divided by elapsed seconds was 3.04 for Node.js and 0.39 for Rust. These are averages across both processes, including worker threads. CPU cost per MiB and speed rank different aspects of the transfer.

Seed preparation is asymmetric. Rust and Blood verify the whole file after accepting the connection. Other engines prepare the seed outside the transfer timer. Median excluded preparation was 1.07 s for Rasterbar and 5.52 s for Rakshasa. Rasterbar's first payload arrived after 0.50 s with default settings. There was system-wide swap activity during the series. File cache residency was uncontrolled. The results apply to this workload and machine.

### Diagnostic controls

The following modes are opt-in. The 512 MiB working set limits memory pressure while keeping the sender and receiver in separate processes. Allow room for both payloads, the filesystem cache and client overhead. Build the Node workspace and the native libraries as described below.

```sh
make -C native all dist/libztorrent_rust_bench.dylib
ZT_BENCH_SCAN=1 python3 benchmarks/native/run.py \
  --engines copy sha1 tcp tcp-sha1 node-ram node rust-ram rust blood-ram blood \
  --mib 512 --piece-kib 256 --runs 5 --json /tmp/zt-baselines.json
```

Use the `.so` target on Linux. Without `ZT_BENCH_SCAN=1`, Rust runs the normal library and omits the seed verification timer.

- `copy` measures one Node.js Buffer copy between prefilled buffers. It checks equality after timing. The reported rate counts payload bytes once.
- `sha1` verifies every v1 piece in memory on a single thread. Both local controls report CPU in the receiver column and zero seed CPU.
- `tcp` sends preloaded data in piece-sized writes with backpressure. The receiver copies incoming bytes to a preallocated buffer. `tcp-sha1` also verifies each complete piece on arrival. These two modes use a plain byte stream and cannot connect to a BitTorrent peer.
- `node-ram` uses the project's memory chunk store. `rust-ram` and `blood-ram` use preloaded anonymous mappings and touch the output pages before starting the timer. The native seed still verifies the full input after connecting.
- For RAM transfers the receiver exports the completed data to a file after timing so the same SHA-256 check covers every transfer. No mode forces a durable disk flush. RAM-backed data can still be paged out under memory pressure.

### Control measurements on 512 MiB

[Raw control measurements](baselines-m3-pro-512.json) use the same machine and 256 KiB pieces, one warmup and five timed runs per case. The smaller file keeps the combined working set closer to what fits in RAM. Compare rows within this series. The CPU column sums both processes for transfers and counts the single process for local operations.

| Operation | Median MiB/s | Min–max MiB/s | CPU ms/MiB |
| --- | ---: | ---: | ---: |
| Memory copy | 6,855.5 | 1,975.4–9,848.7 | 0.148 |
| Piece SHA-1 alone | 2,592.0 | 2,504.1–2,710.2 | 0.389 |
| Plain TCP in memory | 2,959.2 | 2,405.1–3,823.0 | 0.642 |
| TCP with piece verification | 1,509.7 | 1,029.7–1,549.9 | 0.911 |
| Z-Torrent Node.js, memory | 780.5 | 709.7–913.1 | 3.042 |
| Z-Torrent Node.js, file | 973.3 | 814.4–1,010.9 | 3.370 |
| Rust, memory | 834.1 | 580.8–841.5 | 1.549 |
| Rust, file | 779.0 | 730.6–784.0 | 1.641 |
| Blood, memory | 809.2 | 784.5–863.9 | 1.558 |
| Blood, file | 817.3 | 731.7–823.0 | 1.589 |

With the same TCP byte stream, adding piece verification reduced throughput by 49%. The full clients also exchange block requests, schedule responses, assemble pieces and maintain storage. These stages overlap and changing the store can change scheduling and copying behavior. The Rust RAM seed spent a median 221 ms on its initial verification inside a 614 ms transfer. Removing that time from each sample gives a median 1,256 MiB/s for the remaining work, an estimate for a prepared seed.

The Node.js RAM and file stores take different paths. The RAM store slices a Uint8Array for a subrange. The default file store can send a view into a cached piece. A [separate 512 MiB experiment](ram-views-m3-pro-512.json) enabled the existing TCP piece-view optimization for the memory store on the seed only, using a local build labelled `views-ram`. With the same memory receiver, seed CPU fell from 1.079 to 0.669 ms/MiB. Median throughput went from 977.1 to 942.7 MiB/s. The CPU saving did not translate into a speed gain. This experiment left the client defaults unchanged.

### Which side slowed down at 2 GiB?

The [Rust storage control](rust-storage-m3-pro-2048.json) changed only one endpoint at a time. Use the instrumented Rust build from the previous section and run the following command.

```sh
python3 benchmarks/native/diagnose.py --storage --mib 2048 --piece-kib 256 --runs 3 --json /tmp/zt-storage.json
```

| Rust seed | Rust receiver | Median MiB/s | Seed verification, s | Transfer including verification, s | Pair CPU ms/MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| File | File | 199.6 | 4.82 | 10.26 | 2.304 |
| Preloaded | File | 494.3 | 1.24 | 4.14 | 2.395 |
| File | RAM | 193.8 | 6.53 | 10.57 | 2.066 |

Preloading the seed made the timed transfer 2.48 times as fast. The preload itself is outside the timer. Moving only the receiver to RAM did not improve median throughput. The seed reads the entire input once to verify it and again to answer requests. Accessing the file mapping during both passes was expensive under these conditions. The measurements do not separate storage latency, page faults and other scheduling delays. The file-to-file baseline varied between sessions (139.2 MiB/s in the six-client test and 199.6 MiB/s here). Compare the three rows within this run. Blood follows a similar seed verification sequence, but this test only isolates the Rust endpoints.

## Large-file test

After installing the workspace dependencies, run the two JS clients on a 2 GiB file with a 17-byte tail. This target needs Python 3.11+ and the Node workspace build. It runs one warmup and five timed transfers per engine using 256 KiB pieces. Allow about 4 GiB of free space plus filesystem overhead in the temporary directory.

```sh
pnpm exec turbo build --filter=@z-torrent/node
make -C native bench-large BENCH_ARGS="--json /tmp/zt-large.json"
```

The runner creates one random seed file incrementally, hashes each piece and updates the reference SHA-256 as it writes. The seed remains on disk while each receiver writes a fresh copy. The harness verifies the entire file after the clients exit, outside the transfer timer. It reports the median and range of transfer speeds, and CPU milliseconds per MiB. The JSON retains each run's elapsed time and both CPU times in seconds.

To compare the native engines too, use `make -C native bench BENCH_ARGS="--mib 2048 --piece-kib 256 --runs 5"` after preparing the dependencies below. The CLI accepts 1–4096 MiB. Use the same piece size across file sizes to isolate the effect of increasing the payload. The earlier 256 MiB series used 32 KiB pieces.

To compare ordinary and sequential requests with one Node.js seed, run the following from the repository root.

```sh
python3 benchmarks/native/run.py --seed node --engines node node-stream --mib 2048 --piece-kib 256 --runs 5 --json /tmp/zt-stream.json
```

The `node-stream` receiver starts deselected and calls `selectStreamPieces` for the whole file before connecting. It exercises the streaming request order with the same storage and verification as `node`. Both modes measure time to complete the download. Playback, decoding and reading the downloaded file from an application are outside the timer.

The optional `node-fragmented` receiver splits incoming buffers into chunks of at most 1 KiB before passing them to the wire parser. This isolates repeated frame assembly while retaining the TCP transfer, piece checks and file writes. The split happens inside the receiver process and does not change the network MTU.

```sh
python3 benchmarks/native/run.py --seed node --engines node-fragmented --mib 2048 --piece-kib 256 --runs 3
```

The [wire protocol](../../packages/core/src/protocol/index.ts) indexes pending outbound requests by piece, checking block offset and length inside that piece. The public request array still supports cancellation and reordering. The parser also joins split frames without copying subsequent complete messages from the same socket read. These changes apply to the shared Node.js and browser protocol.

### Results on Apple M3 Pro

[Raw 2 GiB measurements](large-m3-pro-2048.json) from Node.js 26.15.1 on macOS 27.3. All four cases took turns on the same random v1 file with 256 KiB pieces. The old and intermediate builds are local snapshots of the protocol package, identified in the JSON as `node-scan` and `node-index`. Both retain the earlier scheduler optimization. The CLI runs the current build under `node`. The two JS clients used the same TCP settings and their default file stores.

| Same engine on both ends | Median MiB/s | Min–max MiB/s | Median seconds | Pair CPU ms/MiB |
| --- | ---: | ---: | ---: | ---: |
| Z-Torrent before the wire changes | 550.4 | 480.3–589.2 | 3.72 | 5.302 |
| Z-Torrent with request index | 661.9 | 569.2–840.6 | 3.09 | 5.025 |
| Z-Torrent with index and split-frame parsing | 771.2 | 452.5–884.6 | 2.66 | 4.418 |
| WebTorrent 3.0.21 | 355.9 | 295.3–375.3 | 5.76 | 6.214 |

Compared with the first row, the full change raised median throughput by 40% and reduced pair CPU per MiB by 17%. It won four of five rounds. A large file still showed substantial variability on loopback. The seed had already verified its file before the timer started, and no durable disk flush was required. The CPU metric sums both processes before taking the median.

### Node.js TCP upload on the same machine

The [next 2 GiB series](upload-m3-pro-2048.json) compares four local builds of the core package. Each includes the request index and split-frame parser above. Both peers used the same build in each transfer. We rotated the builds on a new random file, with one warmup and five timed transfers per build. Compare against `base` within this series because loopback speeds vary between sessions.

| Core build | Median MiB/s | Min–max MiB/s | Seed CPU ms/MiB | Receiver CPU ms/MiB | Pair CPU ms/MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Previous build (`base`) | 733.3 | 677.5–783.8 | 2.022 | 2.577 | 4.599 |
| Cached piece views (`cache`) | 681.9 | 496.8–862.1 | 1.743 | 2.346 | 4.090 |
| TCP write batching (`cork`) | 688.9 | 606.3–786.9 | 2.032 | 2.583 | 4.615 |
| Both changes (`node`) | 810.8 | 639.6–967.8 | 1.653 | 2.398 | 4.051 |

The [seed](../../packages/core/src/lib/torrent.ts) sends views into cached file pieces for TCP blocks of at least 1/32 of a piece. Smaller requests keep range reads to limit how much memory a queued write retains. The [peer](../../packages/core/src/lib/peer.ts) batches writes after the rate limiter, letting Node.js send headers and payloads together. This also batches outbound requests on the receiver.

The combined build improved median throughput by 10.6% and won three of five rounds on speed. It used less pair CPU in all five rounds, reducing median seed CPU by 18.3% and pair CPU by 11.9%. Batching alone showed no CPU benefit in this series. All 24 transfers including warmups passed SHA-256 verification.

An [initial index experiment](queue-m3-pro-2048.json) used an earlier prototype before adding support for extensions that edit the public request array. Its `node` row represents that prototype. Compare rows within a single run.

### Node.js download on Apple M3 Pro

The [receiver experiment](download-m3-pro-2048.json) kept the seed on the previous build. The `queue` prototype included a 1024-request TCP limit and the scheduler changes below. The `node` prototype also used Web Crypto for large pieces. In five 2 GiB transfers each, median receiver CPU was 2.153 ms/MiB for the baseline, 2.200 for `queue` and 2.337 for `node`. Neither prototype improved median speed. We dropped the fixed limit and kept the existing piece hash implementation.

The final receiver schedules one update for a burst of blocks, starts asynchronous verification only when a piece is complete, and reuses the incoming view for single blocks. File completion and idle checks remember the first missing piece of each range. This avoids scanning a growing prefix of verified pieces on each streaming request.

The [2 GiB download measurements](stream-m3-pro-2048.json) compare receiver snapshots with a fixed seed running the previous build. All four variants rotated on the same random v1 file with 256 KiB pieces. The table shows medians of five transfers per variant after one warmup. All 24 transfers passed SHA-256 verification.

| Receiver | MiB/s | Min–max MiB/s | Receiver CPU ms/MiB | Pair CPU ms/MiB |
| --- | ---: | ---: | ---: | ---: |
| Ordinary, previous (`base`) | 811.5 | 671.9–943.3 | 2.229 | 3.989 |
| Ordinary, updated (`final`) | 778.7 | 619.4–851.1 | 2.244 | 4.098 |
| Sequential, previous (`base-stream`) | 709.6 | 691.7–758.3 | 2.535 | 4.274 |
| Sequential, updated (`final-stream`) | 863.3 | 853.8–934.1 | 2.160 | 3.950 |

Sequential throughput improved by 21.7% and receiver CPU per MiB fell by 14.8%. The updated receiver was faster in every sequential round. A separate instrumented 128 MiB sequential transfer counted 2,327,039 local bitfield lookups before and 22,547 after the change. Instrumentation was disabled for the timed 2 GiB comparisons.

Ordinary downloads were less consistent. The first series showed a 4.0% decline in median speed. A [second series](download-repeat-m3-pro-2048.json) with only the two ordinary receivers, a fresh file and alternating order showed a 19.8% gain (704.0 to 843.4 MiB/s). Across all ten ordinary rounds the updated receiver won seven on speed and seven on CPU. The pooled medians were 725.9 vs 821.8 MiB/s and 2.325 vs 2.215 receiver CPU ms/MiB. The direction varied between series, so the pooled result is less reliable than the sequential improvement.

### Receiving split frames on Apple M3 Pro

The [wire parser](../../packages/core/src/protocol/index.ts) now appends fragments to a reusable buffer for the current frame. The first allocation can hold a standard block and its header. Larger frames grow with the data received. Any complete frames after a split message still reference the socket input.

For these 2 GiB comparisons, `base` is the updated receiver from the preceding section. The seed stayed on that build. The new parser is labelled `frame`. Each series rotated the builds after one warmup per case. Each row reports the median of the measured transfers.

| Receiver workload | Runs per build | Before MiB/s | After MiB/s | Before receiver CPU ms/MiB | After receiver CPU ms/MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Ordinary TCP](tcp-m3-pro-2048.json) | 5 | 831.2 | 902.5 | 2.352 | 2.235 |
| [Sequential TCP](tcp-stream-m3-pro-2048.json) | 3 | 921.5 | 921.5 | 2.105 | 1.984 |
| [Forced 1 KiB fragments](tcp-fragments-m3-pro-2048.json) | 3 | 449.7 | 823.3 | 4.776 | 2.409 |

With forced fragments the receiver used 49.6% less CPU per MiB. This stress test exaggerates the cost of fragmented reads. On ordinary TCP the updated parser won three of five rounds on speed. Sequential throughput held steady while receiver CPU fell by 5.8%. All 34 transfers including warmups passed SHA-256 verification.

Batching outgoing request messages as well (`packed`) reached 906.7 MiB/s and 2.226 receiver CPU ms/MiB. The small additional change in these medians did not justify delaying requests, so the final build keeps the original send behavior.

## Earlier scheduler measurements on Node.js

The measurements below, including mixed pairs and the in-memory comparison, predate the wire protocol changes. Only the large-file section measures the new request index.

Both use the same [client options](clients.mjs), Node.js 26.15.1, the default file store, and a single direct TCP peer. WebTorrent 3.0.21 comes from the Node workspace's existing development dependencies. To run just these clients after installing the workspace dependencies, use the commands below. The native toolchains are optional for this subset.

```sh
pnpm exec turbo build --filter=@z-torrent/node
python3 benchmarks/native/run.py --engines node webtorrent --mib 256 --runs 5
python3 benchmarks/native/run.py --seed webtorrent --engines node --mib 64 --runs 3
python3 benchmarks/native/run.py --receiver webtorrent --engines node --mib 64 --runs 3
```

[Five measurements per build](node-m3-pro-256.json) with 256 MiB plus 17 bytes and 32 KiB pieces. The same runner rotated the builds after a warmup. The two intermediate names in the JSON identify local snapshots of the core during development. They are not CLI engine names.

| Build | MiB/s | Seed CPU | Receiver CPU | Total CPU |
| --- | ---: | ---: | ---: | ---: |
| Z-Torrent before changes (`node-before`, b93fc25b) | 229.2 | 4.843 | 6.456 | 11.311 |
| Skip completed torrent scans and duplicate completion check (`node-seed`) | 218.7 | 4.313 | 6.378 | 10.741 |
| Also remember request position per selection (`node`) | 483.0 | 3.331 | 3.650 | 6.905 |
| WebTorrent | 115.8 | 3.759 | 9.913 | 14.013 |

A Node CPU profile showed repeated selection scans on the receiver and interest checks on the seed. [The shared scheduler](../../packages/core/src/lib/torrent.ts) now skips contiguous runs of verified or fully reserved pieces. A missing piece on one peer remains eligible on another. Cancellation or failed verification resets the search. Hash checks, storage and request window settings are unchanged. In these runs the full change increased median throughput by 2.11× and reduced CPU per MiB by 39%. The seed-only change by itself did not improve median throughput.

Mixed pairs also passed the full-file check at 64 MiB plus 17 bytes. Three runs gave [465.9 MiB/s from WebTorrent to Z-Torrent](webtorrent-upload-64.json) and [258.7 MiB/s in the reverse direction](webtorrent-download-64.json).

## Reproduce

Build the [native libraries](../../native/README.md) and workspace clients first. The harness uses Python 3.11+ and a C++20 compiler. The two libtorrent projects require separate adapters.

- [libtorrent-rasterbar](https://libtorrent.org/python_binding.html) uses the same Python environment as the Node interop tests. Set `INTEROP_PYTHON` to override its interpreter.
- [Rakshasa libTorrent](https://github.com/rakshasa/libtorrent) uses a small C++ host linked directly to the library. It targets the 0.16.31 API. Set `RAK_PREFIX` to the installation with `include/torrent` and `lib`. Set `RAK_CACHELINE` to match the library's configured `LT_SMP_CACHE_BYTES` if needed. The default is 128 on arm64 and 64 elsewhere.

Example from the repository root on macOS with Homebrew's `libtorrent-rakshasa` installed

```sh
pnpm exec turbo build --filter=@z-torrent/node
python3.13 -m venv node_modules/.interop-venv
node_modules/.interop-venv/bin/python -m pip install --only-binary=:all: -r packages/node/test/interop/requirements.txt
make -C native bench RAK_PREFIX="$(brew --prefix libtorrent-rakshasa)" BENCH_ARGS="--mib 256 --runs 5"
```

For a subset, build only the required engines and invoke the harness directly. The JSON file stores times in seconds. The default is three measured runs at 64 MiB with 32 KiB pieces.

```sh
make -C native rust blood
python3 benchmarks/native/run.py --engines rust blood node --mib 64 --runs 5 --json /tmp/zt.json
python3 benchmarks/native/run.py --seed rust --engines blood node rasterbar rakshasa --mib 256
python3 benchmarks/native/run.py --receiver rust --engines blood node rasterbar rakshasa --mib 256
make -C native bench-memory
```

## File-backed TCP

[Six-engine run](six-m3-pro-256.json) on an Apple M3 Pro running macOS 27.3. The clients were Z-Torrent and WebTorrent 3.0.21 on Node.js 26.15.1, Blood 0.0.20, Rust 1.95 (release, RustCrypto 0.11), Rasterbar 2.1.3 with default scheduling and buffer settings, and Rakshasa 0.16.31. Both native Z-Torrent engines used the same C++ socket adapter. Loopback speeds varied between runs. Use the paired measurements above to assess the change in the scheduler. The original [64 MiB](m3-pro-64.json) and [256 MiB](m3-pro-256.json) measurements predate the change.

| Engine on both ends | 256 MiB, MiB/s | Seed CPU | Receiver CPU | Total CPU |
| --- | ---: | ---: | ---: | ---: |
| Rakshasa | 1523.0 | 0.502 | 1.009 | 1.544 |
| Blood | 676.6 | 0.957 | 0.965 | 1.965 |
| Rust | 634.0 | 1.011 | 1.039 | 2.051 |
| Z-Torrent Node.js | 591.8 | 2.956 | 3.256 | 6.190 |
| Rasterbar | 185.7 | 2.127 | 2.995 | 5.132 |
| WebTorrent | 115.4 | 3.472 | 10.560 | 13.992 |

CPU columns are process CPU milliseconds per transferred MiB for the 256 MiB case. Lower is better. Each column is a median of five runs after one warmup. Total CPU is calculated per transfer before taking the median. It can differ from the sum of column medians.

- Each run launches a fresh seed and receiver on localhost. One random single-file v1 torrent per size is shared across engines, with an extra 17 bytes to exercise the final short block. The starting engine rotates each round. The harness checks the entire downloaded file against its SHA-256 after both processes exit.
- Time starts when the receiver requests the peer and ends at local completion. It includes connection scheduling, handshake, transfer and verification. The seed CPU clock starts when it advertises readiness and stops at disconnect or the harness stop signal. Rasterbar and Rakshasa check completion at roughly 1 ms intervals. Initial peer scheduling has a large effect on short transfers, especially with Rasterbar.
- Blood and Rust use file mappings and verify the whole seed after accepting the connection. Other engines prepare their seed before timing. The OS can cache file data, with no forced sync. The numbers include storage and scheduling differences.
- Only a single direct, unencrypted TCP connection is used, with discovery disabled. These measurements do not establish maximum sustained throughput, physical disk speed, multi-peer scalability or Internet performance. The native prototypes implement a smaller feature set than the other clients.

## Mixed TCP pairs

This earlier run used the original Node.js scheduler and predates the WebTorrent adapter. Each cell shows the median of three measured 256 MiB transfers after a warmup. See the [Rust seed](m3-pro-upload.json) and [Rust receiver](m3-pro-download.json) samples. All files matched.

| Other engine | Rust uploads, MiB/s | Rust downloads, MiB/s |
| --- | ---: | ---: |
| Rakshasa | 957.9 | 714.9 |
| Blood | 513.8 | 610.8 |
| Node.js | 196.0 | 413.6 |
| Rasterbar | 312.7 | 498.6 |

## In-memory TCP and WebRTC

`make -C native bench-memory` measures both peers in one process, using 64 MiB plus 17 bytes, 32 KiB pieces, one warmup and three measured runs. Native timers start after TCP connect or SDP exchange and include worker startup, seed verification and disconnect. Both Node.js clients start at `addPeer` with preloaded data and stop at `done`. Payload generation and final byte comparison are excluded. Both WebRTC peers use libdatachannel 0.24.2 with local candidates.

| Engine | TCP MiB/s | TCP CPU ms/MiB | WebRTC MiB/s | WebRTC CPU ms/MiB |
| --- | ---: | ---: | ---: | ---: |
| Blood | 680.4 | 1.897 | 49.9 | 58.416 |
| Rust | 639.5 | 2.060 | 48.7 | 59.466 |
| Z-Torrent Node.js | 363.5 | 5.137 | — | — |
| WebTorrent | 248.7 | 6.333 | — | — |

## Native receiver under concurrent load

Run from the repository root with Python 3.11+ on macOS (use the corresponding .so target on Linux).

```sh
make -C native dist/libztorrent_rust_native.dylib
python3 benchmarks/native/swarm.py --seeds 1 4 16 --runs 9 --json /tmp/swarm.json
```

[Measured samples on Apple M3 Pro](swarm-m3-pro.json). Each transfer uses a fresh receiver and a rotating number of persistent local TCP seeds. The file is 512 MiB plus 17 bytes with 256 KiB pieces. One warmup per group precedes nine measured runs. Timing starts at add and ends when wait returns. SHA-256 verification and seed counter queries run outside the timer. Every selected seed uploaded data in every measured round. Connections can close before the final status snapshot.

| Seeds | Median MiB/s (range) | Receiver CPU ms/MiB | Median peak active piece buffers |
| ---: | ---: | ---: | ---: |
| 1 | 2097 (622–3388) | 0.839 | 4 MiB |
| 4 | 2211 (721–3249) | 1.000 | 11 MiB |
| 16 | 1877 (752–3384) | 1.148 | 36 MiB |

No pool reservation failed and no receiver reported excess payload. Throughput ranges overlap widely. Receiver CPU excludes the seeds, which still compete for the same machine. These samples do not establish an optimum peer count.

For separate stack captures, run with a single seed count and use `sample PID 5 1 -file /tmp/receiver.txt` on the printed receiver PID after warmup. The five-second snapshots include setup, verification and teardown between transfers. Stack counts include blocked threads and cannot measure CPU percentages or individual lock acquisitions.

| Receiver stack | 1 seed | 16 seeds |
| --- | ---: | ---: |
| parking_lot RawMutex slow path | 2 | 675 |
| Pipeline::accept calling platform memmove | 64 | 120 |
| SHA-1 compression | 1167 | 1940 |
| pwrite | 730 | 1088 |

With 16 seeds, 526 of the 675 slow-path samples came from two calls on the same progress mutex in [torrent.rs](../../crates/engine/src/session/native/torrent.rs). The release disassembly showed 240 at the claim before writing and 286 at publication after writing. The disk write itself runs outside that mutex. Profile the time spent holding it during progress updates and HAVE notifications before changing the locking protocol. Preserve duplicate-claim protection and publish only successful writes.

### HAVE fan-out experiment

[Paired M3 Pro results](have-m3-pro.json) compare the original receiver with publication after releasing the progress mutex and suppression of intermediate notifications for complete Fast peers without backup requests. Both receivers used the same updated seeds. A local harness loaded both release libraries into the receiver process and alternated their order each round using the swarm runner above. One warmup per variant and peer count was excluded. All 116 measured transfers passed SHA-256 verification, every selected seed contributed, and there were no excess payload bytes or pool waits.

Each cell reports the median of per-pair percentage changes, calculated as 100 × (after / before − 1). Negative receiver CPU means less CPU time per MiB.

| Size | Seeds | Pairs | Throughput | Receiver CPU |
| --- | ---: | ---: | ---: | ---: |
| 512 MiB | 1 | 8 | +19.0% | −4.0% |
| 512 MiB | 4 | 8 | −5.4% | −6.4% |
| 512 MiB | 16 | 8 | +1.6% | −6.1% |
| 1 GiB | 1 | 6 | +21.5% | −2.6% |
| 1 GiB | 4 | 6 | −16.8% | −7.6% |
| 1 GiB | 16 | 6 | +4.1% | −2.9% |
| 512 MiB, four seed processes only | 4 | 16 | −0.8% | −1.9% |

The one-seed path already skipped broadcasts, so its large speed swings suggest considerable measurement noise. The mixed runs showed lower throughput with four seeds. In the isolated retest each version won eight pairs. The CPU results favor the change, but a throughput regression under contention remains possible. These runs cover local full seeds only.

### Linux HAVE comparison

[Paired Linux samples](have-linux.json) use the same alternating receiver order and percentage calculation as the M3 Pro experiment. The Ubuntu VM had four Ryzen 7 7735HS vCPUs and 7.7 GiB of RAM. Both release builds used Rust 1.100.1, the engine lockfile and default features (TCP without WebRTC). The container had a 4 GiB memory limit and only loopback networking. All seed processes read the same verified file in tmpfs. Each receiver used a fresh output directory. Both variants had one warmup per group.

| Size | Seeds | Pairs | Throughput | Receiver CPU per MiB |
| --- | ---: | ---: | ---: | ---: |
| 512 MiB | 1 | 8 | +2.1% | −0.9% |
| 512 MiB | 4 | 8 | +0.3% | −1.2% |
| 512 MiB | 16 | 8 | +2.6% | +1.3% |
| 1 GiB | 1 | 6 | −1.0% | +0.6% |
| 1 GiB | 4 | 6 | −0.5% | +0.1% |
| 1 GiB | 16 | 6 | +1.3% | −1.2% |
| 512 MiB, four seed processes only | 4 | 16 | +0.2% | −0.3% |

All 116 measured transfers passed SHA-256 verification. All selected seeds contributed, with no excess payload. The baseline recorded one pool wait at 16 seeds. In the isolated retest the updated receiver was faster in 9 of 16 pairs. The four-seed slowdown seen in the mixed macOS series did not recur here. CPU changes varied in sign, so these results do not establish a general CPU saving.

## Queue snapshots

Run `cargo run --locked --release -p z-torrent-server --example queue_cost` from the repository root on macOS or Linux. The [runner](../../apps/server/examples/queue_cost.rs) creates a temporary SQLite session with paused single-file jobs on loopback. The process needs enough file descriptors for 1,000 payload files. Setup and shutdown are outside the measurement.

Each CPU value is the median of seven batches divided by the number of iterations per batch. The allocator counts allocations and reallocations, including the full requested size of each reallocation. CPU time includes the counter overhead. Requested bytes are cumulative per iteration and do not measure peak memory.

Desktop models row construction, newest-first ordering, category counts, shared slice creation and statistics. Server runs the queue response builder and JSON serialization with an empty sidebar. Neither measurement includes rendering, HTTP transport, a selected inspector, active peers or payload transfer.

Local macOS release comparison against the previous Desktop map and Server JSON implementation. Each pair shows before → after.

| Jobs | Desktop CPU, µs | Desktop allocations | Server CPU, µs | Server allocations |
| ---: | ---: | ---: | ---: | ---: |
| 100 | 18.35 → 10.29 | 219 → 203 | 216.61 → 38.99 | 4,525 → 311 |
| 500 | 88.90 → 55.90 | 1,059 → 1,003 | 1,068.75 → 192.20 | 22,529 → 1,513 |
| 1,000 | 171.80 → 111.50 | 2,105 → 2,003 | 2,143.40 → 366.30 | 45,031 → 3,014 |

## Peer memory

Build the native library with `make -C native`, then run
`python3 benchmarks/native/peer_memory.py --cycles 3` on macOS or Linux.
Allow at least 2,100 open files per process for the default 1,000 jobs.
Use `--jobs 10 50 100` for a smaller run.

The receiver starts active single-file torrents without discovery. A separate
process completes one TCP handshake per torrent, advertises one 16 KiB block
on each connection, then waits for the receiver to reserve all blocks before
replying. The benchmark verifies every file, removes the jobs and repeats
without restarting the session. Each JSON line records a stage, the receiver
process RSS (including Python), allocator usage and the engine's piece pool
and cache counters. On macOS the allocator metric is the in-use byte count
from malloc zones. On Linux with glibc it is the sum of arena usage and
mmap allocations from `mallinfo2` (`uordblks + hblkhd`). Other platforms
report null for that metric. Compare changes within each platform. Stage samples are not peak measurements.
RSS can stay elevated after free because allocators retain pages for reuse.

The macOS release comparison below uses one piece per torrent, which shows
the maximum savings from sizing the HAVE notification queue to the piece
count. For 1,024 pieces and above that queue is unchanged. Peer input and
output buffers now grow on demand. A peer serving long transfers can grow
its buffers beyond the initial capacity. Large bitfields, many files per
torrent and kernel socket memory require separate measurements.

First cycle, MiB. The peer stages use 1,000 active torrents.

| Stage | Live malloc before | Live malloc after | RSS before | RSS after |
| --- | ---: | ---: | ---: | ---: |
| Empty session | 4.3 | 4.3 | 26.1 | 25.8 |
| 100 jobs, no peers | 10.1 | 5.4 | 32.1 | 27.5 |
| 500 jobs, no peers | 33.2 | 9.7 | 55.6 | 32.2 |
| 1,000 jobs, no peers | 61.6 | 14.8 | 84.5 | 37.6 |
| 100 peers, choked | 99.8 | 15.8 | 87.1 | 38.8 |
| 500 peers, choked | 252.5 | 20.1 | 96.7 | 43.2 |
| 1,000 peers, choked | 443.4 | 25.4 | 108.8 | 48.6 |
| All blocks requested | 460.1 | 42.2 | 141.2 | 65.5 |
| Verified, peers gone | 65.5 | 18.6 | 157.1 | 65.8 |
| Removed | 6.8 | 6.8 | 157.7 | 66.2 |

After removal in the third cycle RSS was 190.7 → 66.5 MiB. Live malloc
was 6.9 MiB in both builds, including 2 MiB of idle piece buffers. Active
piece buffers and cached pages returned to zero.

The final throughput check used 12 alternating pairs for each seed count,
512 MiB plus 17 bytes per receiver, 256 KiB pieces and a common source file
for the loopback seeds. Both endpoints used the corresponding release build.
Median paired speed changes were +2.2% (one seed), +3.1% (four) and +0.4%
(sixteen). All 72 payload hashes matched with no excess bytes. One baseline
run reached the 64 MiB piece budget. Earlier runs with separate seed files
had wide variance. Treat this as a regression check, not a speedup claim.

### Linux peer memory

[Linux samples](peer-memory-linux.json) were collected on an Ubuntu VM with
four Ryzen 7 7735HS vCPUs, 7.7 GiB RAM and glibc 2.43. Both release builds
used Rust 1.100.1, the engine lockfile and default features (TCP without
WebRTC). The baseline restores the old fixed buffer sizes and 1,024-entry
HAVE channel. Source trees otherwise match. The Python receiver and peer
simulator ran as separate processes, using loopback and tmpfs.

| Stage, first cycle unless specified | glibc before, MiB | glibc after, MiB | RSS before, MiB | RSS after, MiB |
| --- | ---: | ---: | ---: | ---: |
| Empty session | 4.1 | 4.1 | 25.6 | 25.6 |
| 100 jobs | 8.6 | 4.7 | 30.3 | 26.3 |
| 500 jobs | 26.7 | 7.2 | 48.4 | 28.8 |
| 1,000 jobs | 48.8 | 9.8 | 70.5 | 31.5 |
| 1,000 jobs and 1,000 choked peers | 433.7 | 19.7 | 84.5 | 41.5 |
| All blocks requested | 450.5 | 36.5 | 93.5 | 50.4 |
| Removed, cycle 1 | 6.8 | 6.8 | 113.4 | 58.8 |
| Removed, cycle 2 | 6.8 | 6.8 | 143.3 | 57.5 |
| Removed, cycle 3 | 6.9 | 6.9 | 164.7 | 58.1 |

The single-piece fixture maximizes the benefit of the smaller HAVE queue.
The change from 1,000 jobs without peers to 1,000 choked connections isolates
the additional cost of peers. That increase fell from 384.9 to 9.9 MiB in
glibc's accounting, and from 14.0 to 10.0 MiB in RSS. Allocation size alone
overstates how much physical memory a quiet connection consumes.

The throughput check alternated both endpoints between builds, using
12 measured pairs per seed count after warmup. All seeds read the same
512 MiB + 17 byte file with 256 KiB pieces. All 72 transfers passed SHA-256
verification with every seed contributing, zero extra payload bytes and
zero buffer waits. The table shows medians of pairwise changes. Small changes
are compatible with run-to-run variation.

| Seeds | Throughput | Receiver CPU time per MiB |
| ---: | ---: | ---: |
| 1 | +1.8% | +0.6% |
| 4 | +0.4% | +0.2% |
| 16 | +1.7% | −0.1% |

## Large piece verification

The native receiver used to verify and write pieces larger than 2 MiB on
the peer task. For transfers of at least 8 MiB these pieces now use the same
blocking worker path as 2 MiB pieces. Only one large verification job can run
per peer while the next piece arrives. The shared piece budget is unchanged.

[Paired macOS samples](large-pieces-macos.json) use arm64 release builds,
TCP loopback, a shared file of 512 MiB plus 17 bytes, 1, 4 or 16 available
seeds, and a fresh destination per transfer. Both endpoints used the same
version in each trial. After warmup, the first build alternated between
rounds. Each percentage is the median of pairwise changes. CPU measures
receiver process time per MiB. Timing ends at verified completion, before
the external hash check and without a durable flush.

| Piece | Seeds | Before MiB/s | After MiB/s | Speed change | CPU per MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| 256 KiB | 1 | 3398 | 3330 | −3.6% | +0.9% |
| 256 KiB | 4 | 4666 | 5166 | +5.8% | +1.0% |
| 256 KiB | 16 | 4784 | 4730 | −2.7% | +2.7% |
| 4 MiB | 1 | 948 | 1541 | +61.2% | +1.9% |
| 4 MiB | 4 | 2361 | 4973 | +107.9% | +22.7% |
| 4 MiB | 16 | 2554 | 4578 | +86.6% | +24.7% |
| 8 MiB | 1 | 962 | 1489 | +61.1% | +0.8% |
| 8 MiB | 4 | 1912 | 3266 | +55.1% | +15.4% |
| 8 MiB | 16 | 1976 | 3371 | +58.0% | +16.4% |
| 16 MiB | 1 | 1006 | 1544 | +44.2% | +1.3% |
| 16 MiB | 4 | 1983 | 3221 | +44.6% | +4.9% |
| 16 MiB | 16 | 2327 | 3057 | +40.6% | +7.8% |

All 132 measured downloads passed SHA-256 with zero extra payload bytes.
The new build was faster in 45 of 48 large-piece pairs. The 256 KiB control
used the same verification path in both builds and showed mixed results.
There were six pairs per seed count at 256 KiB and 4 MiB, five at 8 and
16 MiB. At 4 MiB with four seeds the median peak piece allocation rose from
16 to 32 MiB. With sixteen seeds both builds reached the 64 MiB pool limit.
Some peers waited for buffers, and with 8 or 16 MiB pieces some transfers
finished before every available seed contributed. Results describe local
throughput with warm source data. Real transfers may be network limited.

To measure a single build, run the following after building the native library.

```sh
python3 benchmarks/native/swarm.py --shared-source --piece-kib 4096 --mib 512 --runs 6
```

## Mac to Linux over a remote connection

[wan.py](wan.py) runs a single native seed on the sender and a fresh Linux
receiver for each sample. By default it uses one persistent OpenSSH connection with
compression off and temporary loopback reverse forwards. The receiver opens
the peer connection. The payload travels from the Mac to Linux. DHT,
trackers, PEX, local discovery and port mapping are disabled. The TCP control
uses the same tunnel and writes the same random bytes to disk. SSH splits the
transport into local TCP legs and a shared encrypted stream. This measures
application performance across the tunnel, not direct peer TCP or uTP.

| Mode | 8 MiB median Mbit/s | First byte, ms | 24 MiB single run Mbit/s | First byte, ms |
| --- | ---: | ---: | ---: | ---: |
| TCP over SSH | 56.12 | 100 | 72.37 | 85 |
| Native, 256 KiB pieces | 58.89 | 220 | 73.01 | 222 |
| Native, 4 MiB pieces | 40.71 | 1070 | 47.19 | 855 |

[Three rotated rounds](wan-mac-linux.json) and [one longer check](wan-long-mac-linux.json)
used 17 extra tail bytes per transfer. Median application echo RTT was
45.7 ms in the main run. All twelve SHA-256 checks passed with no excess
torrent payload bytes or piece pool waits. The small TCP versus 256 KiB
difference is within the observed variation. A 4 MiB piece has to finish
verification before even its first byte is available. These samples do not
isolate the cause of the throughput gap.

Timing starts on Linux before connecting or adding the torrent. First byte
means first socket data for the control and the first verified byte returned
by the read API for the engine. Total time includes payload writes, without
fsync. SSH setup, seed preparation, metainfo transfer, session creation,
shutdown and the external digest check are excluded.

### Direct TCP through a private route

With `--direct-ip` the Mac seed initiates a TCP connection to the Linux
receiver. Only commands, metainfo, readiness signals and results use SSH.
Echo, TCP control and torrent transfers share one private port in sequence.
Each listener closes after its sample. Restrict access to a trusted sender
before starting the test. The raw TCP control has no authentication.

The Linux timer starts just before signalling readiness over SSH. This
includes one control message and the new connection handshake in each
sample. The torrent has already been registered. Echo measures ten direct
round trips on a connected socket. The window sample counts 16 KiB block
requests at the first verified read. It is a target, not a byte counter.

The [direct Mac to Linux run](wan-direct-mac-linux.json) used a Headscale
subnet route, one peer and three rotated rounds with 20 MiB plus 17 bytes
per sample. Median echo RTT was 44.6 ms. These are elapsed rates, including
startup and the short final piece. Larger pieces delay the first verified
read even when sustained throughput is similar.

| Piece size | Median Mbit/s | Range Mbit/s | Median first byte, ms |
| --- | ---: | ---: | ---: |
| TCP control | 71.25 | 43.03–72.97 | 91 |
| 256 KiB | 66.38 | 41.92–66.58 | 374 |
| 512 KiB | 65.79 | 56.21–68.39 | 425 |
| 1 MiB | 48.93 | 43.60–68.24 | 485 |
| 2 MiB | 47.40 | 44.08–67.89 | 633 |
| 4 MiB | 39.85 | 15.51–55.82 | 1066 |
| 8 MiB | 62.07 | 58.57–64.32 | 1339 |
| 16 MiB | 60.44 | 50.34–61.52 | 2388 |

The [receiver experiments](wan-direct-experiments.json) used the same
sender. The baseline capped each peer at one outstanding large piece.
Allowing two unconditionally raised the median for 2 MiB from 44.55 to
62.78 Mbit/s in the initial comparison. It also raised peak active memory
on Mac loopback from 8 to 12 MiB with one seed and 4 MiB pieces.

The bounded version allows overlap after a piece has reported progress
(at least 100 ms), once all its blocks have been requested and while no
verification job occupies the second buffer. The existing adaptive target
of 4–128 requests and the session memory budget still apply. In local
checks with one and four seeds, 2, 4 and 16 MiB pieces had the same median
peak allocations as the baseline. Local throughput varied in both directions.
The controlled scheduler test withholds the last block and delivers the
next piece first, then checks the downloaded bytes.

The final four entries in the experiments file repeat the 2 and 4 MiB tests
in baseline, bounded, bounded, baseline order. At 4 MiB the two baseline
samples were 48.54 and 54.56 Mbit/s, versus 57.62 and 59.79 with overlap.
At 2 MiB the bounded receiver won one pair and lost one. TCP controls in
this shorter comparison ranged from 69.08 to 73.31 Mbit/s. These few
samples do not establish a general speedup. All 84 direct transfers passed
SHA-256 with no extra torrent payload bytes or piece pool waits.

### Reproduce

Use Python 3.11+ on both hosts and OpenSSH with multiplexing. Only the
default mode needs remote forwarding. Build the sender with `make -C native`. Use a trusted
Linux checkout with matching sources or stage the engine, binding and script
in a private temporary directory. With Docker available on the receiver,
the following commands reproduce the Linux build from the repository root.
The source archive includes unpublished engine changes.

```sh
host=lab-cm
dest=$(ssh "$host" 'mktemp -d /var/tmp/zt-wan.XXXXXXXX')
test -n "$dest" || exit 1
COPYFILE_DISABLE=1 tar -czf - crates/engine/src crates/engine/Cargo.toml \
  crates/engine/Cargo.lock crates/engine/README.md \
  bindings/python/session.py benchmarks/native/wan.py benchmarks/native/wan_receivers.py \
  benchmarks/native/netem.sh benchmarks/native/netem-suite.sh benchmarks/native/netem-swarm.sh |
  ssh "$host" "cd '$dest' && tar -xzf -"
ssh "$host" "cd '$dest' && sh -s" <<'BUILD'
set -eu
mkdir -p native/dist
docker run --rm --user "$(id -u):$(id -g)" --memory 4g \
  -e CARGO_HOME=/work/cargo -e CARGO_TARGET_DIR=/work/target \
  -v "$PWD":/work -w /work rust:1.100.1-slim-bookworm \
  cargo build --locked --release --manifest-path crates/engine/Cargo.toml -j3
cp target/release/libztorrent_rust.so native/dist/libztorrent_rust_native.so
BUILD
python3 benchmarks/native/wan.py --host "$host" --remote-dir "$dest" \
  --mib 8 --runs 3 --piece-kib 256 4096 --json /tmp/wan.json
```

The default run sends about 72 MiB of payload. For a smoke test use
`--mib 1 --runs 1 --piece-kib 256`. The runner removes payloads and closes
the forwards automatically. Remove the staged directory on Linux after
the last run if it is no longer needed.

For the direct sweep set `receiver_ip` to the VM's reachable private IPv4
address. Run this in place of the last Python command above. It sends about
480 MiB including the TCP controls.

```sh
python3 benchmarks/native/wan.py --host "$host" --remote-dir "$dest" \
  --direct-ip "$receiver_ip" --port 51419 --mib 20 --runs 3 \
  --piece-kib 256 512 1024 2048 4096 8192 16384 --json /tmp/wan-direct.json
```

### Comparing receivers and startup latency

The [three-client run](wan-clients-mac-linux.json) used one native Mac seed
and a private TCP route to Linux. Each receiver downloaded the same 12 MiB
plus 17 random bytes in three rounds. Receiver order rotated for each piece
size. Echo RTT was 44 ms. Raw TCP samples varied from 47.6 to 67.0 Mbit/s.
Samples are sequential and subject to changes in available bandwidth.

| Linux receiver | 256 KiB Mbit/s | First piece, ms | 4 MiB Mbit/s | First piece, ms |
| --- | ---: | ---: | ---: | ---: |
| Z-Torrent | 58.34 | 370 | 58.71 | 852 |
| libtorrent-rasterbar 2.0.12 | 53.40 | 452 | 55.84 | 933 |
| Transmission 4.1.1 | 7.83 | 10696 | 8.06 | 11738 |

With an [independent libtorrent 2.1.3 seed on the Mac](wan-independent-mac-linux.json),
the same 256 KiB comparison gave 47.64 Mbit/s and 812 ms for Z-Torrent,
47.16 Mbit/s and 824 ms for libtorrent and 8.07 Mbit/s and 10695 ms for
Transmission. Repeat with `--seed rasterbar --piece-kib 256`. The two
leading receivers were close, and changing the sender substantially
changed startup. Three runs do not establish an overall winner.

Rates include connection and startup time. Native waits for a verified
one-byte read. The other engines run in sequential mode and report piece
zero via libtorrent's have_piece or Transmission's RPC bitfield. Both are
polled every 5 ms, plus API time. Completion uses native wait, libtorrent's
seeding state or Transmission's leftUntilDone. SHA-256 is checked on disk
after shutdown, outside the timer. These metrics measure availability for
reading, not decoded video playback or sustained bulk transfer rate.

Each Transmission sample starts a new daemon with a private configuration
and loopback RPC. It reported interest around 10.1 seconds after readiness,
well after the initial connection. This also happened with a libtorrent seed.
A separate Linux loopback probe using a full bitfield instead of HAVE_ALL
showed the same delay. These short cold-start tests cannot predict speeds
with a long-running daemon, outgoing connections or multiple peers.

The [Linux loopback comparison](wan-clients-linux-loopback.json) used a
native seed and four rounds of 192 MiB plus 17 bytes. Median rates at
256 KiB were 11.83 Gbit/s native and 7.62 Gbit/s libtorrent. At 4 MiB they
were 8.64 and 7.31 Gbit/s. These are local process and page-cache results.
The polling interval is significant for short local transfers.

The [small-piece sweep](wan-startup-mac-linux.json) used three rounds of
8 MiB plus 17 bytes on the remote route with native endpoints. Median
first reads were 247, 324, 337 and 381 ms for 32, 64, 128 and 256 KiB
pieces. The 32 and 256 KiB rates were 51.61 and 52.32 Mbit/s. Smaller
pieces trade faster verification of the first bytes for more piece hashes,
availability messages and storage work. Piece size is fixed when creating a torrent.

Single-peer runs cannot exercise the new early backup policy. In a separate
test two controlled Mac peers connected to the same Linux receiver. The
first peer advertised one 256 KiB piece and withheld every block. After
seeing the first request, the Mac unchoked the second peer and measured
time to its first request. With no pending read the three samples were
716.9, 751.8 and 685.9 ms. With a one-byte read waiting at offset zero
they were 252.4, 286.2 and 297.6 ms. These intervals include network
timing and exclude delivery of the backup payload. All six SHA-256 checks
passed. The local regression lives in [scheduler.py](../../tests/native/scheduler.py).
The one-peer Linux comparisons used the release build preceding this change.

For comparison runs install the Python libtorrent binding on the host
using rasterbar and make transmission-daemon 4.1 available on the Linux
receiver's PATH. Use `--remote-python` to select an interpreter or wrapper
on the receiver. The native library is required on both hosts. Stage both
Python benchmark files as above.

```sh
python3 benchmarks/native/wan.py --host "$host" --remote-dir "$dest" \
  --direct-ip "$receiver_ip" --mib 12 --runs 3 --piece-kib 256 4096 \
  --receivers native rasterbar transmission --json /tmp/wan-clients.json

python3 benchmarks/native/wan.py --loopback --mib 192 --runs 4 \
  --piece-kib 256 4096 --receivers native rasterbar --json /tmp/local-clients.json
```

### Linux network test stand

[netem.sh](netem.sh) takes a per-direction Mbit/s ceiling, round-trip delay
in milliseconds, independent packet loss percentage per direction and
then wan.py options. The runner needs Linux, iproute2 with flower and
netem, ethtool, util-linux and noninteractive sudo for unshare. Run it as
a regular user on a dedicated test machine. Each invocation creates a
fresh network namespace, sets loopback MTU to 1500, disables segmentation
and receive offloads and shapes TCP port 51419 in each direction. The
Transmission RPC socket and the control pipes stay outside the shaped
queues. The benchmark drops privileges before starting either endpoint.
No host interface, forwarding rule or persistent service is needed.

Build the native library as above. Make the libtorrent Python binding and
Transmission 4.1 daemon available for the three-engine suite. PYTHON can
point to an absolute interpreter or wrapper that sets the library paths
after the environment reset. The suite needs a new output directory.

```sh
bash benchmarks/native/netem.sh 50 44 0 --mib 16 --runs 3 --piece-kib 256 \
  --receivers native rasterbar transmission --json /tmp/medium.json
bash benchmarks/native/netem-suite.sh /tmp/zt-network-results
```

[The suite](netem-suite.sh) also covers a seek to 80% after the first
byte, rate-limited seeds, removing the first seed, a near-stalled seed,
100 offered seeds and 5% loss with 300 ms RTT. Each seed has its own
native session. Caps repeat in order. Check seed_bytes for the number
that actually contributed. In the 100-seed sample 36 sent data. The
four-seed read at 80% returned after 379 ms. This is a one-byte seek
probe. It does not measure video decoding or playback stalls.

**Metrics.** mbps includes startup. active_mbps counts the bytes still
unverified when piece zero becomes available, divided by remaining time
to completion. All three engines use their own verified progress counters
or piece maps. The runner keeps first_ms, first_verified_bytes and
remaining_seconds. It never subtracts a constant. Active rates are omitted
for seeks, a missing checkpoint, less than 100 ms remaining or more than
half the file already verified. With several peers partially received
pieces can finish together and make this rate exceed the link ceiling.
Use full elapsed time for capacity tests. Older runs lack the progress
checkpoint and cannot be corrected exactly. Transmission's first-run
queue.json and loopback source-address warnings did not prevent incoming
TCP transfers. The daemon starts fresh per sample with loopback-only RPC.

[Recorded profiles](netem-linux.json) used 256 KiB pieces. The table shows
active Mbit/s. The 50 Mbit/s row is a median of three rounds. The other
rows are single checks. Random loss and host scheduling vary across runs.

| Ceiling Mbit/s | RTT ms | Loss % | Native | libtorrent | Transmission |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 5 | 150 | 0 | 4.78 | 4.78 | 4.72 |
| 50 | 44 | 0 | 47.72 | 46.68 | 42.48 |
| 1000 | 2 | 0 | 958.57 | 946.64 | 118.24 |
| 10000 | 1 | 0 | 3415.80 | 3901.64 | — |

The 10 Gbit/s profile reached 4.30 Gbit/s in the raw TCP control.
On the [real Mac to Linux route](wan-active-mac-linux.json), one 16 MiB
plus 17 byte sample per client gave 62.69, 77.20 and 59.20 Mbit/s active
respectively. Transmission took 10.67 s to expose piece zero and averaged
10.40 Mbit/s including startup. These short sequential checks do not
establish an overall ranking.

### One 100 Mbit/s receiver with many slower seeds

Run `bash benchmarks/native/netem-swarm.sh /tmp/zt-mixed-seeds` on the
Linux stand. Use a new directory. Each group of ten full native seeds
has one upload cap per integer rate from 1 through 10 Mbit/s. The order
is fixed and repeated. All share a single 100 Mbit/s bottleneck in each
direction with 44 ms RTT and zero configured loss. The seeds connect
at the start and share the same source file. This isolates differences
in upload capacity with no churn, discovery delay or partial availability.

The receiver checks SHA-256 after each transfer. Total throughput uses
the original file size and elapsed time to verified completion. For
multi-seed native runs the receiver starts sampling after the first read.
It records the first observations at or above 10% and 80% of the file
size in received payload bytes, polling every 25 ms. The middle rate
uses the actual byte and time differences, including duplicate data.
It is omitted for intervals shorter than 100 ms. The tail starts at
the second observation, which can precede 80% verified completion.
Seed contributions are counted from positive per-session upload deltas.

[Recorded runs](netem-swarm-linux.json) used 256 KiB pieces. The short
rows are medians of three transfers and the long row is a single check.
Each file includes an extra 17 bytes. Excess is received torrent payload
above file length. All 13 native and 13 TCP transfers passed SHA-256.

| MiB | Seeds | Contributed | First byte ms | Middle Mbit/s | Total Mbit/s | Tail s | Excess MiB |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 32 | 10 | 10 | 653 | 55.02 | 42.51 | 2.26 | 0.00 |
| 32 | 20 | 20 | 406 | 95.42 | 63.53 | 1.77 | 1.22 |
| 32 | 40 | 36 | 759 | 95.25 | 62.56 | 1.86 | 3.66 |
| 32 | 80 | 36 | 643 | 95.18 | 50.29 | 2.90 | 3.86 |
| 128 | 40 | 40 | 1305 | 95.56 | 85.13 | 3.43 | 0.25 |

The 20-seed group already saturated the shared link during the middle
interval. More seeds increased excess payload on the short file. This
does not establish an optimal peer limit for larger files or live swarms.

### Comparing receivers with many slow seeds

Run `bash benchmarks/native/netem-swarm.sh /tmp/zt-mixed-clients --compare`
with nftables, the Python libtorrent binding and Transmission 4.1 on the
Linux stand. Comparison mode assigns distinct loopback source addresses to
incoming connections inside each temporary namespace. This avoids treating
all sources as one IP. Each profile rotates receiver order over three rounds
except the single 128 MiB check. Native sessions seed identical files within
a profile. The [recorded runs](netem-swarm-clients-linux.json) ran profiles
concurrently in separate namespaces sharing the VM's CPU and storage.
The script runs profiles sequentially. The 39 client and 13 TCP transfers
all passed SHA-256.

Each cell lists Z-Torrent, libtorrent 2.0.12 and Transmission 4.1.1 in order.
Short rows are medians. Middle rates exclude connection and initial waiting
time. Total rates include the cold start. Tail times run from the 80% payload
checkpoint to verified completion.

| MiB | Seeds | Middle Mbit/s | Total Mbit/s | Tail seconds | Contributing seeds |
| ---: | ---: | --- | --- | --- | --- |
| 32 | 10 | 55.0 / 45.4 / 50.6 | 42.5 / 37.0 / 16.3 | 2.25 / 2.41 / 1.77 | 10 / 10 / 10 |
| 32 | 20 | 95.4 / 87.2 / 95.5 | 63.6 / 62.5 / 17.8 | 1.77 / 1.52 / 2.30 | 20 / 20 / 20 |
| 32 | 40 | 95.1 / 95.4 / 95.5 | 62.7 / 86.8 / 17.3 | 1.83 / 0.61 / 2.77 | 36 / 40 / 40 |
| 32 | 80 | 95.3 / 95.4 / 94.3 | 46.7 / 86.9 / 18.0 | 3.31 / 0.63 / 2.17 | 38 / 68 / 50 |
| 128 | 40 | 95.5 / 93.9 / 95.7 | 92.7 / 77.3 / 49.4 | 2.42 / 4.53 / 2.23 | 40 / 40 / 40 |

The middle interval uses each client's received payload counter. The
native sampler begins after the first read, while other clients poll from
readiness. Actual checkpoint bytes and times are in the JSON. Counters
can differ in how they account for duplicate data. For overhead comparisons
use the sum of seed_bytes minus file length across all receivers. At 80
seeds the median sender excess was 3.94, 1.44 and 0 MiB respectively.
Transmission reported the first piece around 11 seconds after readiness.
The larger-file result is a single sample and should be repeated before
changing scheduler defaults.

### Native request window A/B on Linux

[Raw samples](netem-request-window-linux.json) compare the 64-block initial
window with a 16-block start that grows with replies. Both builds used
the same default 48-peer limit, 32 MiB plus 17 bytes, 256 KiB pieces,
distinct source addresses and three rounds per profile. All completed
samples passed SHA-256. Run each build with ZT_DISTINCT_IPS=1 and
`bash benchmarks/native/netem.sh 100 44 0 --seeds 80 --seed-mbps 6 2 9 4 1 8 3 10 5 7 --mib 32 --runs 3 --piece-kib 256`.
Repeat with 40 seeds. For one uncapped seed use `1000 2 0` and omit both
seed options.

Each cell gives the baseline median followed by the new median.

| Seeds offered | Total Mbit/s | First byte ms | Tail s | Excess MiB |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 903.07 / 901.88 | 21 / 20 | — | — |
| 40 | 62.61 / 63.58 | 629 / 781 | 1.84 / 1.79 | 3.34 / 0.00 |
| 80 | 50.25 / 87.79 | 647 / 1195 | 2.90 / 0.61 | 4.61 / 1.19 |

Tail starts at the 80% received payload checkpoint including duplicates.
Excess counts sender payload above file length. First-byte times increased
in both mixed profiles. The 80-seed run had 48 contributing peers after
the change. The VM also ran build or control work during parts of the
experiment. These small samples do not establish startup latency or
throughput on other file sizes, partial swarms or real networks.

### Block backups and first verified byte

[Linux samples](netem-block-backup-linux.json) use the request window A/B
commands above with three rounds per profile, the same 48-connection limit
and SHA-256 verification. The baseline already includes slow start. The
first variant copies completed blocks once when a wire backup starts and
lets a reader race its first piece after 250 ms even with progress. Two
further variants also allow a backup after 750 ms from reservation when
four or one pieces remain in flight and all wanted pieces are reserved.
The engine uses the one-piece variant. HTTP mirrors keep whole-piece requests.

| Variant | 40 seeds Mbit/s | 80 seeds Mbit/s | 40 seeds first ms | 80 seeds first ms |
| --- | ---: | ---: | ---: | ---: |
| Baseline | 63.57 | 88.39 | 683 | 1193 |
| Partial backup | 63.56 | 87.83 | 793 | 938 |
| Last four | 74.33 | 76.03 | 952 | 927 |
| Last one | 63.56 | 88.42 | 621 | 910 |

Each value is a median. First byte measures a completed read at offset zero
including piece verification. At 40 and 80 seeds the baseline and last-one
median tails were 1.79 and 0.60 seconds for both builds. Median sender excess
increased from 0 to 0.094 MiB and from 0.844 to 0.875 MiB respectively.
Single-seed gigabit throughput went from 904.07 to 899.93 Mbit/s. At 80
seeds one of the three last-one runs reached only 63.54 Mbit/s. Profiles
ran in sequence and the VM also built the next variant during part of
the baseline. These samples do not establish a consistent latency gain.

### Choosing a backup by estimated delivery time

[Linux samples](netem-backup-eta-linux.json) compare the last-one baseline
above with ETA selection. Once all wanted pieces are reserved and more
than two peers are connected, eligible idle wire peers compete for a backup
during a 4 ms interval starting up to 4 ms before the retry deadline.
The estimate uses the first response and the smoothed active time per
block, including the cost of outstanding requests. Busy peers can take
work at refill but cannot hold a reservation while waiting for replies.
If the preferred peer disappears the others can take over after 12 ms.
HTTP mirrors and the initial assignment of free pieces are unchanged.

The controlled loopback test uses three peers and three 16 KiB pieces.
The first peer withholds its only block. The other peers each serve one
block and can both rescue the first one. One waits 210 ms before each
reply. Run this from the repository root with each native build.

```bash
ZT_RUST_NATIVE_ONLY=1 PYTHONPATH=tests/native python3 - <<'PY'
from pathlib import Path
import tempfile, time
from scheduler import backup_trial

with tempfile.TemporaryDirectory() as root:
    for i in range(12):
        start = time.monotonic()
        fast = backup_trial(Path(root) / str(i), slow_first=i % 2 == 1)
        print(fast, time.monotonic() - start)
PY
```

Even indices free the fast peer first. Odd indices delay the fast peer's
unchoke until the slow peer has replied. The baseline chose the fast
peer in 6/12 trials and ETA in 12/12. The median duration including
session setup and teardown went from 858 to 754 ms. Both builds took
about 754 ms when the fast peer was already free first.

The netem profiles repeat the request window A/B commands above with
32 MiB plus 17 bytes, 256 KiB pieces and three rounds per build. Each cell
shows baseline and ETA medians. All transfers passed SHA-256 verification.

| Seeds offered | Total Mbit/s | First byte ms | Tail s | Excess MiB |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 904.27 / 901.35 | 21 / 21 | — | — |
| 40 | 63.59 / 63.58 | 650 / 706 | 1.780 / 1.786 | 0.125 / 0.109 |
| 80 | 84.04 / 88.70 | 1104 / 918 | 0.765 / 0.594 | 1.250 / 0.719 |

The 80-seed profile admits at most 48 connections. Tail starts at 80%
of received payload including duplicates. The VM also compiled the ETA
build during part of the baseline. The three rounds show variability,
especially in first-byte time. These runs cannot establish a general
speedup or a change in startup latency.

### Playback deadlines

[Linux playback samples](netem-playback-linux.json) exercise the native
read API with a simulated constant-rate player. Run the current 10-second priority and 60-second read-ahead windows with

```bash
ZT_DISTINCT_IPS=1 bash benchmarks/native/netem.sh 100 44 0 \
  --seeds 10 --seed-mbps 6 2 9 4 1 8 3 10 5 7 --mib 192 --runs 3 \
  --piece-kib 256 --seek-percent 15 --playback-mbps 20 --deadlines \
  --json /tmp/playback-10.json
```

Omit `--deadlines` for adaptive read-ahead with a 16 MiB limit. Repeat with
40 seeds. The deadline case uses the engine's rate-based default. At
20 Mbit/s (2,500,000 bytes per second) the minute covers 150 MB. The
192 MiB file and 15% seek leave room for that window in both segments.
The recorded samples below predate these horizons. They used 32 MiB,
a 70% seek and a 16 MiB limit for both cases.

The first verified chunk starts playback. The player reads the next chunk
while consuming the current one. Chunks are at most 256 KiB. After one
second of media the player seeks to the specified offset and consumes another
two seconds. Startup runs from receiver readiness to the first chunk.
Seek runs from the new read to its first chunk. Each later chunk arriving
after the previous one runs out counts as one stall. Total waiting sums
startup, seek and all stalls **within each trial** before taking the median.
A concurrent waiter measures download completion independently of playback.
The runner checks the completed file with SHA-256. These measurements omit
decoding, rendering and actual player buffering.

The first series compares the preceding engine with the deadline build.
Each cell gives the two medians over three runs per build.

| Seeds | Start ms | Seek ms | Stalls | Stalled ms | Total waiting ms | Total Mbit/s |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 10 | 482 / 485 | 812 / 702 | 4 / 3 | 1487 / 623 | 2781 / 1767 | 47.27 / 48.26 |
| 40 | 665 / 1209 | 1 / 413 | 2 / 1 | 873 / 355 | 2065 / 1716 | 63.58 / 63.55 |

The one-seed 1000 Mbit/s, 2 ms RTT control used ordinary downloads
without a playback simulation on either build. Median throughput was
900.37 and 903.15 Mbit/s. These small samples cannot establish a change
in maximum throughput.

The `same_build` series isolates the option on the final binary with 40
seeds. It uses six separate one-round invocations in the order on, off,
off, on, on, off. With deadlines off and on respectively, median startup
was 805 / 690 ms, seek 548 / 564 ms, stall count 1 / 1, total stalled
time 229 / 396 ms, total waiting 1728 / 1690 ms and throughput 63.50 /
63.50 Mbit/s. This check did not reproduce the reduction in stall time
from the first series. The default remains adaptive read-ahead.

### Two-minute playback against libtorrent time-critical mode

Run on Linux with the same native library, Python libtorrent binding,
nftables and namespace tools as the swarm comparison. The suite creates
eight independent loopback networks. Profiles run serially by default.
Append `--parallel` after the duration to share host CPU, memory and disk. Use a new directory on a volume with at least 25 GiB free for the
120-second suite. It creates temporary video-sized synthetic files there
and retains only JSON and logs on normal exit.

```bash
bash benchmarks/native/netem-player.sh ./player-results 120
python3 benchmarks/native/test_player.py
```

The optional duration accepts 4–180 seconds. To isolate one profile or
reverse client order, run for example

```bash
bash benchmarks/native/netem.sh 100 44 0 --player --profile seek \
  --seconds 120 --reverse --json ./seek.json
```

Each profile runs the two receivers sequentially in fresh sessions with
empty download directories. The suite alternates which client runs first.
Native senders have distinct loopback addresses and individual caps of
6, 2, 9, 4, 1, 8, 3, 10, 5 and 7 decimal Mbit/s, repeated for 20 senders.
The receiver link is 100 Mbit/s with 44 ms RTT and no added loss unless
specified below. The private test network has no external discovery.

| Profile | Stream Mbit/s | Sources | Conditions |
| --- | ---: | ---: | --- |
| hd | 8 | 10 | Continuous playback |
| uhd | 40 | 20 | Continuous playback |
| remux | 80 | 20 | Continuous playback near link capacity |
| deficit | 20 | 5 | 1 through 5 Mbit/s, 15 Mbit/s aggregate |
| churn | 20 | 10 | Remove and re-add every other source at 10-second wall-clock intervals |
| seek | 20 | 10 | Jump to 65%, 20% and 80% after successive quarters of media time |
| partial | 20 | 20 | Half have even pieces, half have odd pieces |
| loss | 20 | 10 | 150 ms RTT and independent 1% packet loss per direction |

Native uses `playback_bps` with its 10-second near window and 60-second
horizon. Rasterbar uses `set_piece_deadline` on a rolling 60-second range,
clears deadlines on seek, and rebases them after the first piece or a
stall over 100 ms. Its current piece is due immediately with
`alert_when_available`. The client consumes the actual `read_piece_alert`
buffer. Both engines can fetch data outside the deadline range.

The clock starts just before connecting the sources, after session setup
and source verification. Playback starts on the first verified 256 KiB
piece. While consuming that piece, the simulated player requests the next.
Every late read counts as a stall, including small scheduling delays.
Startup, all seek waits and all stalls sum to total waiting. The player
checks every consumed piece byte for byte against its deterministic
index-based contents. It stops after the target media time rounded up to
a whole piece. Download completion, hashing the unplayed remainder, video
decoding, keyframe search and rendering are outside this metric.

The suite validates and merges the individual JSON files into
`comparison.json`. To regenerate the summary after re-running a profile,
use `python3 benchmarks/native/player_report.py ./player-results`.

#### Linux comparison

[Recorded profiles](netem-player-linux.json) used 120 seconds of playback,
libtorrent 2.0.12.0 and the native release build on lab-cm. Each cell shows
Z-Torrent / libtorrent. Times are seconds. Waiting includes startup, the
three seek waits where applicable and stalls. These are individual runs.
Profiles ran in parallel on a four-vCPU VM, so fixture preparation, CPU
and storage contention can affect the measurements.

| Profile | Start | Stalls | Time stalled | Total waiting |
| --- | ---: | ---: | ---: | ---: |
| 8 Mbit/s | 2.11 / 3.49 | 2 / 1 | 8.71 / 0.52 | 10.81 / 4.01 |
| 40 Mbit/s | 0.92 / 1.47 | 3 / 13 | 0.81 / 4.92 | 1.73 / 6.39 |
| 80 Mbit/s | 0.92 / 1.26 | 4 / 14 | 0.89 / 6.23 | 1.81 / 7.49 |
| 15 Mbit/s supply | 1.38 / 3.49 | 152 / 381 | 58.28 / 38.54 | 59.67 / 42.04 |
| Churn | 0.78 / 1.30 | 2 / 12 | 0.14 / 6.06 | 0.93 / 7.36 |
| Seek | 1.05 / 3.49 | 3 / 10 | 0.27 / 4.18 | 2.05 / 11.54 |
| Partial | 0.90 / 3.64 | 2 / 1 | 0.51 / 1.12 | 1.41 / 4.76 |
| Loss | 1.15 / 5.89 | 187 / 244 | 78.06 / 73.13 | 79.21 / 79.02 |

The first jump to 65% took 722 / 3872 ms. Each subsequent jump took
under 2 ms on both clients. Those two jumps offer little evidence about
uncached seek performance.

In the deficit profile both sets of sources averaged about 15 Mbit/s.
The player consumed 300.16 MB. Sources reported sending 336.77 / 303.63 MB.
At 15 Mbit/s the 33.14 MB difference costs about 17.7 seconds, close to
the observed gap in waiting. Source counters include future pieces and
redundant blocks. Separating them requires additional instrumentation.

[An isolated 120-second HD repeat](netem-player-hd-isolated-linux.json)
ran after all parallel profiles finished, with libtorrent first. Startup
was 0.38 / 1.04 s, stalls lasted 0.62 / 4.15 s and total waiting was
1.00 / 5.18 s. The ranking reversed. Both host load and order changed.
A single pair per configuration cannot distinguish those effects from
run-to-run variation.

#### Measuring redundant uploads

Build the sender library with tracing support on Linux and run a paired trial.

```bash
cargo build --manifest-path crates/engine/Cargo.toml --release --locked --features bench
mkdir -p native/dist
cp crates/engine/target/release/libztorrent_rust.so native/dist/libztorrent_rust_native.so
bash benchmarks/native/netem.sh 100 44 0 --player --profile deficit \
  --seconds 120 --trace --json ./deficit.json
```

Use `--client native` or `--client rasterbar` for a single receiver. With
`--trace`, the bench build keeps one offset and length per sent block in
memory until the session closes. The runner merges overlapping intervals
across seeds. Every byte of sent BitTorrent payload falls into one group.

- `played_bytes` counts unique bytes in pieces read by the player.
- `ahead_bytes` counts unique bytes outside those pieces, including
  abandoned prefetch after a seek.
- `duplicate_bytes` counts additional sends of already covered byte ranges.

These are sender snapshots after successful socket writes. They include
in-flight data and exclude TCP retransmissions, headers and control frames.

[Deficit follow-up on lab-cm](netem-player-deficit-linux.json) used five
senders capped at 1 through 5 Mbit/s, 20 Mbit/s media, 100 Mbit/s link,
44 ms RTT and zero injected loss. Trials had separate network namespaces
and shared the same VM, with overlapping execution. Every deficit run
verified 300,154,880 bytes. At a sustained 15 Mbit/s the ideal minimum
wait is approximately 40.02 seconds. Values below are observed ranges.

| Receiver | Runs | Start (s) | Pauses | Total wait (s) | Duplicate MB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Native baseline | 1 | 0.56 | 160 | 59.25 | 34.44 |
| Native fresh first | 2 | 0.56–0.65 | 78 | 41.98 | 0.03–0.08 |
| Native adaptive | 2 | 0.82–1.38 | 76–78 | 41.76–41.87 | 0.08–0.21 |
| libtorrent 2.0.12.0 | 4 | 3.48–3.62 | 298–376 | 41.74–42.14 | 1.11–1.28 |

The initial experiment (run c) suppressed early backups even on peers
without fresh data. Fresh first keeps those peers available for rescue.
Adaptive also assigns slower peers later pieces within the near window.
Most of the gain comes from reducing duplicates. The total waiting ranges
overlap. Native had fewer, generally longer pauses and spent more time
stalled after startup. The two additional UHD samples cover only 30 seconds
of playback each (1.58 s baseline, 1.49 s adaptive).

#### Adaptive playback refill

The native receiver accepts `--rebuffer-ms` for the optional
[session setting](../../native/SESSION.md#piece-selection-and-read-ahead).
The default is zero. The playback clock charges the entire wait, including
refill. Deadlines, sender limits, byte verification and playback speed stay
the same. Use the tracing build above and compare separate runs.

```bash
for budget in 0 2000 5000; do
  bash benchmarks/native/netem.sh 100 44 0 --player --profile deficit \
    --client native --seconds 120 --trace --rebuffer-ms "$budget" \
    --json "./refill-$budget.json"
done
```

[Recorded trials](netem-player-refill-linux.json) on lab-cm used separate
network namespaces sharing one VM with overlapping execution. Each row is
one run. Baseline is the previous scheduler. Adaptive includes one second
of measurement after startup or seek and exits early on rate recovery.
The JSON also includes exploratory runs marked initial, before those guards.

| Profile | Budget | Startup (s) | Pauses | Median pause (s) | Longest pause (s) | Total wait (s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Deficit, baseline | off | 0.65 | 77 | 0.52 | 1.37 | 41.98 |
| Deficit, adaptive | 2 s | 1.39 | 26 | 1.69 | 1.90 | 42.43 |
| Deficit, adaptive | 5 s | 1.15 | 19 | 2.24 | 2.79 | 44.14 |
| UHD, adaptive build | off | 0.81 | 2 | 0.15 | 0.24 | 1.12 |
| UHD, adaptive build | 5 s | 0.96 | 1 | 0.31 | 0.31 | 1.27 |

For 120 s of 20 Mbit/s playback at 15 Mbit/s supply, 2 s reduced
interruptions by 66% with 0.45 s more total waiting. The 5 s run ended
with 7.34 MB of unplayed data versus 3.39 MB at baseline. The test stops
mid-file, so some buffer remains useful for continued playback. The UHD
control covers only 30 s at 40 Mbit/s. These samples do not establish a
consistent effect on startup or throughput.

#### Request window under packet loss

[Linux trials](netem-loss-window-linux.json) compare the previous scheduler
(baseline) and asymmetric smoothing (smooth). A single delayed sample
reduces the pending request target by a quarter of the gap to the new
estimate. Growth still closes three quarters of the gap. A slower block
sample contributes at most four times the prior estimate before averaging.
The experimental grace variant also delayed backup requests for constrained
readers by up to 750 ms. It gave mixed results and was dropped.

Run each build with the same tracing setup as the deficit benchmark.
`--skip-tcp` omits the separate single-socket speed test, which can take
longer than the whole swarm comparison under loss. The torrent transfers
still use TCP and check the downloaded SHA-256 digest.

```bash
bash benchmarks/native/netem.sh 100 150 1 --player --profile loss \
  --seconds 120 --trace --json ./loss.json
ZT_DISTINCT_IPS=1 bash benchmarks/native/netem.sh 100 150 1 --skip-tcp \
  --seeds 10 --seed-mbps 6 2 9 4 1 8 3 10 5 7 --mib 32 --runs 3 \
  --piece-kib 256 --json ./swarm.json
ZT_DISTINCT_IPS=1 bash benchmarks/native/netem.sh 1000 2 0 \
  --mib 32 --runs 3 --piece-kib 256 --json ./fast.json
```

The Linux tests used separate network namespaces on lab-cm, with
overlapping runs sharing CPU and disk. Packet losses were independently
randomized. The two test builds applied each policy to all sessions.
The final engine uses smoothing only when `playback_bps` is absent.

| Download profile | Runs per build | Baseline median | Smooth median |
| --- | ---: | ---: | ---: |
| 10 seeds, 150 ms RTT, 1% loss | 11 | 15.72 Mbit/s | 16.50 Mbit/s |
| 10 seeds, 150 ms RTT, no loss | 3 | 42.65 Mbit/s | 42.74 Mbit/s |
| 1 seed, 2 ms RTT, 1 Gbit/s, no loss | 3 | 902.48 Mbit/s | 903.94 Mbit/s |

Each download transferred 32 MiB plus 17 bytes. To repeat the loss series,
run the three-round swarm command above and two additional four-round
batches per build. For the ten-seed control change loss from 1 to 0.
Under loss the mean increased from 15.97 to 16.52 Mbit/s. Median time to
first byte rose from 1284 to 1328 ms. Individual rates overlap substantially.

| Playback at 20 Mbit/s, 150 ms RTT, 1% loss | Runs per build | Baseline wait | Smooth wait |
| --- | ---: | ---: | ---: |
| 60 seconds | 2 | 34.83–35.87 s | 27.89–30.83 s |
| 60 seconds with 2000 ms refill | 1 | 34.69 s | 30.34 s |
| 120 seconds | 3 | 62.27 s median | 66.12 s median |

The three longer runs ranged from 57.80 to 63.23 s at baseline and
58.74 to 71.27 s with smoothing. The longer playback runs motivated
retaining the original policy for rate-aware playback. The libtorrent
2.0.12.0 reference had 74.85 s of waiting in one 120-second run.
The sample size and random losses preclude a general ranking.

#### Outbound selection with more candidates than slots

[Linux samples](netem-rotation-linux.json) compare outbound peer selection
on lab-cm. The Python harness offers 200 or 500 TCP endpoints on distinct
loopback addresses. The native receiver initiates connections to at most
48 peers. Each simulated seed speaks the BitTorrent handshake, advertises
a complete bitfield and paces 16 KiB replies at its assigned rate. The original trials did not simulate choking, churn, partial availability
or cancellation of queued replies. The comparison below handles CANCEL. The receiver verifies torrent hashes and the harness
compares the entire file against the original bytes.

Run from the root with a release library in native/dist, the Python binding,
tests/native/metainfo.py, Python 3 and the netem.sh prerequisites. Allow
at least 1024 open files. The generator repeats the same permutations for
each build. Use a separate result path per build.

```bash
bash benchmarks/native/netem.sh 100 44 0 --rotation --profile late \
  --peers 500 --mib 128 --runs 3 --json late.json
bash benchmarks/native/netem.sh 200 44 0 --rotation --profile mixed \
  --peers 200 --mib 256 --runs 3 --json mixed.json
bash benchmarks/native/netem.sh 200 44 0 --rotation --profile uniform \
  --peers 200 --mib 128 --runs 1 --json uniform.json
```

Mixed has 75% of seeds at 1 Mbit/s and equal shares at 2, 4, 6, 8 and
10 Mbit/s. Late fixes the first 48 seeds at 1 Mbit/s and shuffles the
remaining addresses. Uniform gives every seed 1 Mbit/s. The profile uses
44 ms RTT and zero added loss. Times include handshake and verification.
Runs shared the VM in separate network namespaces. Each row gives medians
in Mbit/s except the single uniform control.

| Sources | Receiver cap | MiB | Runs per build | Baseline | Rotation |
| --- | ---: | ---: | ---: | ---: | ---: |
| 500 late | 100 | 128 | 3 | 46.17 | 55.78 |
| 500 late | 200 | 128 | 3 | 46.18 | 55.95 |
| 200 mixed | 200 | 128 | 3 | 100.78 | 100.81 |
| 200 mixed | 200 | 256 | 3 | 112.59 | 124.43 |
| 200 uniform | 200 | 128 | 1 | 46.17 | 45.88 |

In the 100 Mbit/s late profile, rotation tried 60–66 distinct addresses.
The baseline stayed on its initial 48. On the longer mixed download,
two permutations improved and one slowed from 126.75 to 125.54 Mbit/s.
The short mixed downloads retained all initial connections. The single
uniform run still spent 14 additional connections exploring a pool with
no faster seeds. A separate single-seed wan.py control used 32 MiB plus
17 bytes, 256 KiB pieces, 1000 Mbit/s at 2 ms RTT, no loss, five transfers
per build and verified SHA-256. Medians were 902.09 and 901.00 Mbit/s.

JSON names containing base and final identify the two builds. The earlier
v1, v2 and v3 experiments respectively tested periodic rotation, earlier
sampling and reduced probing of uniform groups. Each rotation sample is
[elapsed seconds, live peers, sum of their configured Mbit/s, verified bytes].

#### Outbound limits across clients

[Linux comparison](netem-rotation-comparison-linux.json) uses the same
synthetic seeds, with an isolated HTTP tracker returning the full address
list in one compact response. The network namespace routes 10.77.0.0/16
to loopback. Install the Python libtorrent binding and transmission-daemon
and build the native library as above. Run from the repository root.

```bash
for client in native rasterbar transmission; do
  for setting in late stock wide; do
    flags=(--peer-limit 48)
    if [[ $setting == stock ]]; then flags=(--defaults); fi
    if [[ $setting == wide ]]; then flags=(--peer-limit 200); fi
    bash benchmarks/native/netem.sh 100 44 0 --rotation --profile late \
      --peers 500 --mib 128 --runs 3 --client "$client" "${flags[@]}" \
      --json "$setting-$client.json"
  done
  bash benchmarks/native/netem.sh 200 44 0 --rotation --profile mixed \
    --peers 200 --mib 256 --runs 3 --client "$client" --peer-limit 48 \
    --json "mixed-$client.json"
done
for limit in 64 80 96 128; do
  bash benchmarks/native/netem.sh 100 44 0 --rotation --profile late \
    --peers 500 --mib 128 --runs 3 --client native --peer-limit "$limit" \
    --json "limit$limit-native.json"
done
```

With `--client`, late assigns the first 48 distinct seeds to receive
a block request 1 Mbit/s each. The rest draw rates in seeded order.
This keeps the initial bottleneck independent of dial order. Higher
limits can immediately access faster seeds. Mixed assigns rates by
address, so clients can choose different initial groups. Each transfer
has one torrent and a fresh session. Clients use TCP, local discovery
is disabled, and Transmission uses the existing sequential WAN preset.
`--defaults` refers only to the per-torrent peer limit. Both third-party
sessions have a global budget of 200. The libtorrent per-torrent value
of -1 leaves the global budget in effect.

Each cell shows median Mbit/s over three runs on lab-cm, total / active.
The timer starts before session creation. Active timing starts at the
first payload write by a seed. Both stop when the client reports completion,
polled at 50 ms intervals. Byte-for-byte validation follows each download.
Multiple namespaces shared the host. The short trials measure startup and
early selection. They do not cover five-minute turnover or long-term churn.

| Profile and limit | Z-Torrent | libtorrent 2.0.12 | Transmission 4.1.1 |
| --- | ---: | ---: | ---: |
| Late, 48 | 55.80 / 56.52 | 41.94 / 42.38 | 31.11 / 45.02 |
| Late, original defaults (native 48) | 55.76 / 56.49 | 74.35 / 75.67 | 32.49 / 47.99 |
| Late, 200 | 88.91 / 89.98 | 75.11 / 76.49 | 48.73 / 93.53 |
| Mixed, 48 | 124.42 / 125.36 | 84.85 / 85.37 | 68.07 / 102.27 |

For native, caps 64, 80, 96 and 128 gave 82.50, 83.60, 90.15 and
91.91 Mbit/s total on late. No production settings were changed.
Transmission took 10.5–10.7 seconds to first payload in these medians.
Its daemon logged source-address detection errors in the isolated
namespace. All transfers ran locally and completed successfully.

`peak_peers` is the maximum reported by the downloader during polling.
`peak_wire` counts overlapping server handlers after receipt of a handshake,
including connections the client may close immediately. RPC reported a
peak of 48 for Transmission at limit 48, while seeds observed up to 57.
At limit 200 these values were 200 and 216. The wire count can include
teardown and pending admission. `unique` counts distinct addresses over
the run and `contributors` counts seeds that sent payload.

### Adaptive peer limits

[Linux samples](netem-adaptive-linux.json) use the same lab-cm setup and
validation as the rotation comparison. Each row gives median total / active
Mbit/s over three downloads per setting. The three settings shared the host
in separate network namespaces. RTT was 44 ms with zero added loss.

| Profile | Fixed 48 | Adaptive | Fixed 128 |
| --- | ---: | ---: | ---: |
| Late, 500 candidates, 100 Mbit/s, 128 MiB | 55.78 / 56.49 | 84.44 / 86.14 | 92.13 / 93.22 |
| Mixed, 200 candidates, 200 Mbit/s, 256 MiB | 124.61 / 125.56 | 158.24 / 159.76 | 181.80 / 183.92 |

Use the preceding rotation commands with `--client native` and each of
`--peer-limit 48`, `--defaults` and `--peer-limit 128` on both profiles.
Native `--defaults` now enables adaptive limits. Each `peer_history` entry
records seconds since add, grant, live peers and download bytes/s at the
first poll or a grant change. Mixed always ended at 96 after trying 128.
Fixed 128 was fastest in both short workloads. These runs include time
spent probing and do not measure long-term savings or multi-torrent fairness.

The single-seed control used the previous and adaptive builds in turn.
Median total throughput across five transfers each was 926.45 and 927.00
Mbit/s, respectively. Active throughput was 957.94 and 957.99 Mbit/s.

```bash
ZT_DISTINCT_IPS=1 bash benchmarks/native/netem.sh 1000 2 0 --skip-tcp \
  --mib 64 --runs 5 --piece-kib 256 --json fast.json
```

### Fast start for large swarms

[Linux samples](netem-fast-start-linux.json) compare the previous adaptive
controller (`base`) and fast start (`final`) on lab-cm. Numbers are median
total / active Mbit/s. Both builds ran the same five rate seeds in separate
namespaces. All six rotation jobs shared the host. Fixed 128 is a reference
from a separate three-run batch on this host.

| Profile | Previous adaptive | Fast start | Fixed 128 |
| --- | ---: | ---: | ---: |
| Late, 100 Mbit/s | 83.39 / 85.20 | 87.45 / 89.22 | 92.10 / 93.21 |
| Mixed, 200 Mbit/s | 157.11 / 158.63 | 175.01 / 176.88 | 181.02 / 183.12 |
| Uniform, 40 Mbit/s | 35.67 / 36.26 | 36.03 / 36.70 | — |

All ten late and mixed downloads on the new build moved from 48 to 128
at about 500 ms, then to 96 around two seconds. All uniform downloads
followed the original 48 → 64 → 96 → 64 sequence. The uniform profile
uses 1 Mbit/s per seed. The test measures short transfers on emulated
links. It does not measure internet discovery or sustained peer churn.

```bash
for profile in 'late 100 500 128' 'mixed 200 200 256' 'uniform 40 200 64'; do
  read -r name rate peers mib <<< "$profile"
  bash benchmarks/native/netem.sh "$rate" 44 0 --rotation --profile "$name" \
    --peers "$peers" --mib "$mib" --runs 5 --client native --defaults --json "$name.json"
done
```

The same 64 MiB gigabit single-seed control as above gave 843.87 versus
864.84 Mbit/s total in successive five-run batches. Alternating builds
for five more pairs gave 817.11 versus 867.32 Mbit/s. This control cannot
trigger fast start. The wide spread (654–891 Mbit/s) makes it unsuitable
for attributing a speed gain to the change.

### Download completion and selective backups

[Linux samples](netem-completion-linux.json) use the fast-start rotation
commands above on lab-cm with five trials per profile per build. Run
`python3 benchmarks/native/rotation_report.py benchmarks/native/netem-completion-linux.json`
to compute medians. A single native rotation report works too. The three
profiles ran concurrently in isolated namespaces, first on the previous
build (`base`), then with selective backups (`rescue`). Every file passed
byte-for-byte comparison.

Native client trials now poll every 10 ms and record elapsed time, verified
progress and received payload at 10, 50, 80, 90, 95 and 99% verified. Other
clients retain 50 ms polling. Start includes session creation. The middle
rate uses payload received between the 10% and 80% checkpoints, including
partial pieces and duplicates. Extra time compares observed duration with
the time to receive the same payload at that middle rate, separately before
10% and after 90%. It estimates slowdowns and excludes the cost of duplicate
bytes at the reference rate. Sender excess counts all bytes sent over file
size, including data in flight when cancellation arrives.

Each pair below shows previous / selective. Tail durations run from the
first poll reaching the corresponding verified percentage to completion.

| Profile | Total Mbit/s | Last 10% ms | Last 5% ms | Last 1% ms | Sender excess MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Late, 100 Mbit/s | 84.04 / 89.24 | 1348 / 500 | 1082 / 286 | 1041 / 214 | 0.72 / 0.55 |
| Mixed, 200 Mbit/s | 177.70 / 178.20 | 990 / 951 | 573 / 511 | 143 / 72 | 0.66 / 0.72 |
| Uniform, 40 Mbit/s | 36.09 / 35.86 | 481 / 582 | 143 / 307 | 20 / 82 | 3.83 / 3.61 |

On late, estimated extra time at the start was 550 / 542 ms, compared
with 999 / 193 ms after 90%. On mixed, start was 394 / 394 ms and the
last 10% added 408 / 337 ms. Progress thresholds follow whole verified
pieces and can cross in bursts. The last 1% alone is noisy on small files.

A separate uniform repeat ran both builds concurrently in independent
namespaces for five more trials each (`repeatbase`, `repeatrescue`).
Medians were 35.57 / 35.65 Mbit/s, 664 / 664 ms for the last 10% and
122 / 215 ms for the last 1%. Both sent 3.72 MiB above file size.
The last 1% took longer in both uniform batches. Overall throughput
differences were small and changed sign on repeat.

### Excess payload during peer limit changes and completion

[Linux samples](netem-excess-linux.json) use the same three rotation profiles
and commands as fast start. Run
`python3 benchmarks/native/rotation_report.py benchmarks/native/netem-excess-linux.json`
to compute medians. The paired comparison ran both builds and all three
profiles concurrently on lab-cm in separate namespaces. Five trials per
build used the same file and rate seeds. Each file was verified byte for
byte. The gigabit single-seed checks ran in succession on the same host.

Pairs give previous (`control`) / updated (`final`) medians. Excess counts
payload the simulated seeds wrote beyond the file length. It excludes
packet headers and TCP retransmissions. Received excess counts payload
accepted by the client above the file length. Late replies and data in
flight at disconnect can make the two measurements differ.

| Profile | Sender excess MiB | Received excess MiB | Total Mbit/s | Last 10% ms |
| --- | ---: | ---: | ---: | ---: |
| Uniform, 64 MiB, 40 Mbit/s | 3.84 / 0.00 | 1.84 / 0.00 | 35.82 / 36.80 | 697 / 441 |
| Late, 128 MiB, 100 Mbit/s | 0.72 / 0.41 | 0.72 / 0.39 | 88.96 / 89.95 | 696 / 502 |
| Mixed, 256 MiB, 200 Mbit/s | 0.88 / 1.31 | 0.88 / 1.31 | 176.74 / 177.90 | 1101 / 950 |

Uniform sender excess over five transfers fell from 19.17 MiB to 32 KiB.
Four of five updated trials had zero excess. Late fell from 3.88 to
1.97 MiB. Mixed totaled 5.78 MiB for each version even though the median
increased. Single-seed throughput was 926.42 / 925.73 Mbit/s. These short
emulated runs do not establish savings on live swarms.

`repeated_pieces` records each piece requested from a second seed. For
each such piece, `age_ms` is the elapsed time between the first requests
to two distinct seeds, `sent_before` is the payload already sent when the
second seed receives its request, and `excess` is the final bytes sent
above one piece. A repeat can finish without excess if the peers send
disjoint blocks. The counters also include assignments after disconnects.

Earlier exploratory batches ran the profiles together for each build
separately. On uniform, median excess was 3.83 MiB for `base`, 1.62 MiB
when waiting for pending first replies (`drain`), 2.70 MiB when skipping
the initial rate window (`steady`), and 0.39 MiB with both changes and
a variable backup delay (`combined`). The final version limits first-reply
grace to local target reductions and uses a fixed extra 750 ms only for
slow backups on background downloads. The 500 ms fast start is unchanged.

### Transient network changes and loss of fast seeds

[Linux samples](netem-stress-linux.json) measure the native TCP downloader
on lab-cm using 200 mixed seeds, automatic peer limits, 256 MiB files and
the same three rate seeds per event. All five scenarios ran concurrently
in separate network namespaces. All 15 transfers passed byte comparison.
The tests used the same engine build as the final excess-payload run.

```bash
for event in control loss latency bandwidth disconnect; do
  bash benchmarks/native/netem.sh 100 44 0 --stress --client native \
    --profile mixed --defaults --mib 256 --peers 200 --runs 3 \
    --event "$event" --json "$event.json"
done
python3 benchmarks/native/stress_report.py control.json loss.json latency.json bandwidth.json disconnect.json
```

The supervisor changes both netem directions on the isolated loopback.
The unprivileged receiver requests a change four seconds after starting
and waits for acknowledgement. After four more seconds it restores the
initial settings. The disconnect case instead aborts connected seed sockets
rated at least 6 Mbit/s at four seconds and refuses those addresses for
the remainder. Other fast seeds can still be discovered. The control marks
the same intervals without applying changes.

Medians over three downloads. Total is file size divided by session time
in Mbit/s. Before, during and after are raw received payload Mbit/s over
the two seconds preceding the event, its four seconds, and the next four
seconds. Excess is seed payload above file size, excluding TCP overhead.

| Event | Before | During | After | Total | Seconds | Excess MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Control | 97.69 | 96.08 | 95.35 | 92.16 | 23.30 | 2.34 |
| Random loss 1% each direction | 98.80 | 93.98 | 96.85 | 92.10 | 23.32 | 2.27 |
| RTT 44 → 240 → 44 ms | 97.70 | 96.02 | 95.45 | 90.91 | 23.62 | 2.42 |
| Rate 100 → 25 → 100 Mbit/s | 97.29 | 33.21 | 59.04 | 77.87 | 27.58 | 1.98 |
| Disconnect 21–24 fast seeds | 97.43 | 95.93 | 95.59 | 91.48 | 23.48 | 4.17 |

Each sample stores elapsed seconds, live peers, received bytes and verified
bytes. The report uses nearest samples at roughly 100 ms resolution.
`onset_s` locates the first of two consecutive one-second windows each
reaching 90% of the pre-event rate. `recovery_s` includes both windows.
Both start at restoration, or at removal for disconnects. Missing recoveries
are excluded from time medians and counted separately via `recovered`.
`gap_ms` is the longest observed interval between received-byte increases
after the event starts, sampled by the 10 ms status poll.

The bandwidth case took 1.91–2.01 seconds after restoration to start those
windows and 3.96–4.06 seconds to confirm them. Changing a live queue leaves
packets in flight. Payload can temporarily exceed the new limit or lag its
restoration. These results include Linux queueing and TCP behavior, and do
not isolate engine latency or establish live playback performance.

### JavaScript peer selection and playback

The Node receiver uses the shared JS core and a file store. Build core and node first.
For WAN and playback also build the native seed with `make -C native rust-native`.
The Node process must be available on PATH inside the network namespace. The
rotation runner measures cold process startup through verified completion.
`--defaults` enables adaptive peer selection. Use `--peer-limit 55` to hold
the connection cap fixed while keeping the new scheduler.

[Three trials per profile](netem-js-rotation-linux.json) on lab-cm, 44 ms RTT,
no injected loss, 256 KiB pieces. The baseline uses the previous JS core with
55 peers. First payload is measured at the seed. Per-piece owner logs are
omitted because JS can split one piece between several peers.

| Candidates and link | Size | Before Mbit/s | After Mbit/s | First payload ms before / after |
| --- | ---: | ---: | ---: | ---: |
| 200 mixed, 200 Mbit/s | 256 MiB | 88.94 | 166.47 | 5622 / 549 |
| 500, first 48 slow, 100 Mbit/s | 128 MiB | 54.79 | 81.22 | 5731 / 667 |
| 200 at 1 Mbit/s, 40 Mbit/s | 64 MiB | 20.20 | 36.30 | 10923 / 650 |

[Transient events](netem-js-stress-linux.json) include three 128 MiB runs
per event. [Playback](netem-js-player-linux.json) covers one eight-second
sample per profile with the consumption rate passed as `playbackBps` in
bytes per second. The first ten seconds take priority within a rolling
minute. These are scheduling windows. The player starts on the first piece.
Its clock includes Node-to-Python IPC and base64 decoding. Each piece is
checked against the expected bytes after each seek.

With [20 native seeds at 1–10 Mbit/s](netem-js-swarm-linux.json), median
total throughput was 86.23 Mbit/s for JS and 83.92 for Rust, with middle
rates of 95.14 and 95.34. [One fast seed](netem-js-fast-linux.json) gave
868.85 and 927.70 Mbit/s respectively. These use three alternating trials
per receiver with the listening socket ready before timing and a final
SHA-256 check. The Linux tests used a TCP-only bundle on Node 22.22.1,
below the supported workspace version. Concurrent namespaces shared CPU
and disk. Use these samples for diagnosis, especially for small differences.

```bash
bash benchmarks/native/netem.sh 200 44 0 --rotation --client node --defaults --profile mixed --peers 200 --mib 256 --runs 3 --json mixed.json
bash benchmarks/native/netem.sh 100 44 0 --stress --client node --defaults --profile mixed --event disconnect --mib 128 --runs 3 --json drop.json
bash benchmarks/native/netem.sh 100 150 1 --player --client node --profile loss --seconds 8 --json loss.json
ZT_DISTINCT_IPS=1 bash benchmarks/native/netem.sh 100 44 0 --receivers node native --piece-kib 256 --mib 32 --runs 3 --seeds 20 --seed-mbps 6 2 9 4 1 8 3 10 5 7 --skip-tcp --json swarm.json
bash benchmarks/native/netem.sh 1000 2 0 --receivers node native --piece-kib 256 --mib 64 --runs 3 --skip-tcp --json fast.json
```

### Browser streaming from a magnet

[The streaming runner](streaming.mjs) measures cold playback and a seek through
the public `streamTo()` API, Service Worker range requests and IndexedDB.
Each trial starts a fresh Rust WebRTC seed and a fresh Chromium context on
the same machine. Only the local WebSocket tracker announces the v2 magnet.
No external ICE servers, public discovery or Web Seeds are used.

Build from the repository root with Python 3, FFmpeg with libopus and libvpx,
and Playwright Chromium installed. Allow about 1.1 GB of temporary storage
for the largest fixture, plus browser storage.

```sh
pnpm exec turbo build --filter=@z-torrent/browser --filter=@z-torrent/node
make -C native rust-rtc
ZT_STREAM_NETWORK=lte node benchmarks/native/streaming.mjs 3 audio,1080p,4k > streaming.jsonl
```

Without `ZT_STREAM_NETWORK` the original per-fixture upload caps apply.
The 320 kbit/s audio cap is a separate stress test.

| Profile | Generated media | Duration | Approx. size | Piece | Seed upload cap |
| --- | --- | ---: | ---: | ---: | ---: |
| audio | Ogg Opus, 160 kbit/s test tone | 60 s | 1.2 MB | 64 KiB | 0.32 Mbit/s |
| 1080p | VP8 WebM, 1920 × 1080 | 90 s | 68 MB | 128 KiB | 12 Mbit/s |
| 4k | VP8 WebM, 3840 × 2160 | 180 s | 1.03 GB | 256 KiB | 96 Mbit/s |

[The seed helper](stream-seed.py) generates each profile once per invocation.
Videos repeat a three-second silent 30 fps test pattern with front-loaded cues.
The client uses `deselect: true` and sets `playbackBps` from size and duration.
Use `ZT_STREAM_MBPS` to override the cap (0 for unlimited) or `ZT_RTC_HOST`
to select a local IPv4 interface. To compare two browser builds, save
`packages/browser/dist/z-torrent.min.js` before rebuilding and pass its path
in `ZT_RTC_BASELINE_JS`. The two clients alternate order each round and use
the same worker script and media.

Each JSON line records elapsed milliseconds from adding the magnet through
the first peer, metadata, readiness, first verified piece and playback.
`start_ms` ends at the first video frame callback or the audio `playing` event.
Browser launch, worker installation and seed preparation precede the timer.
After two seconds of playback the player seeks to 75% and plays two more
seconds. `seek_ms` measures time to the target frame or resumed audio.
`seek_buffered` records whether the player already had the target buffered.
`stalls` and `stalled_ms` cover waiting after playback starts outside the seek.
The run checks media identity by torrent version and size, requires verified
data before playback and checks decoder progress. It does not download and
hash the complete file. This short test isolates startup and seeking.
The upload cap alone does not simulate cellular latency, jitter or loss.

#### LTE emulation

These are synthetic test conditions. The [loopback UDP relay](lte.py)
shapes both directions without changing host networking or requiring root.
The jitter column gives the maximum deviation from half the RTT in each
direction. Loss is independent per datagram in each direction.

| ZT_STREAM_NETWORK |      Down |       Up |    RTT | Jitter | Loss |
| ----------------- | --------: | -------: | -----: | -----: | ---: |
| `lte`             | 20 Mbit/s | 5 Mbit/s |  60 ms |  ±8 ms | 0.2% |
| `lte-weak`        |  5 Mbit/s | 1 Mbit/s | 110 ms | ±20 ms | 0.8% |

```sh
ZT_STREAM_NETWORK=lte-weak node benchmarks/native/streaming.mjs 3 audio,1080p
ZT_STREAM_NETWORK=lte python3 benchmarks/native/stream-seed.py opus-read 3 0 32
ZT_STREAM_NETWORK=lte python3 benchmarks/native/stream-seed.py opus-http 3 0 32
ZT_STREAM_NETWORK=lte python3 benchmarks/native/stream-seed.py opus-decode 3 0 32
python3 benchmarks/native/test_lte.py
```

In the browser runner, LTE replaces the fixture cap. Set `ZT_STREAM_MBPS`
only to add a separate seed limit. The tracker redirects WebRTC candidates
through the relay. Signaling and local media delivery stay on loopback.
In the Rust Opus runners the third numeric argument after the mode is the
piece size in KiB. Pass 0 for the preceding seed cap. LTE uses µTP instead
of the default TCP so that packet loss reaches the transport. Account for
this transport change when comparing to earlier TCP runs.

The relay paces UDP payload bytes, samples a new one-way delay every 100 ms
of activity and preserves packet order. It drops excess packets above 250 ms
of queued traffic. Each round seeds separate random streams per direction
for loss and jitter. Paired builds share the seed. OS scheduling and packet
counts can still vary. JSON lines include `network` with the profile,
seed, packet counts, simulated drops, queue overflows and bytes delivered.
The browser reports `status: "timeout"` with partial metrics after 60 s and
continues the series. Count timeouts separately from completed trials.
The 48 Mbit/s 4K fixture exceeds both downlink rates.

[macOS arm64 samples](streaming-lte-macos.json) include one Chromium
WebRTC run per row. The two profiles ran concurrently. Treat these as
smoke tests. The 2 ms audio seek landed in buffered data. All other seeks
needed data from the peer. The 4K row includes only the first 60 seconds.

| Network  | Media | Start ms | Seek ms | Stalls | Stalled ms | Status  |
| -------- | ----- | -------: | ------: | -----: | ---------: | ------- |
| lte      | audio |     1926 |       2 |      0 |          0 | ok      |
| lte      | 1080p |     1374 |    2334 |      3 |        379 | ok      |
| lte      | 4K    |     1730 |   10386 |     15 |      43224 | timeout |
| lte-weak | audio |     2966 |    3035 |      0 |          0 | ok      |
| lte-weak | 1080p |     2240 |   10629 |     13 |      19019 | ok      |

With known metainfo and a single µTP peer, the Rust receiver fed libopusfile
32 KiB reads from 32 KiB pieces. Median time to the first 100 ms of decoded
audio across three runs was 932 ms for `lte` and 1706 ms for `lte-weak`.

#### Rust µTP startup breakdown

Run with libopusfile installed or set `OPUSFILE_LIBRARY` to its shared library.
The `loopback` profile keeps the same µTP relay with all shaping disabled.

```sh
for profile in loopback lte lte-weak; do
  ZT_STREAM_NETWORK=$profile python3 benchmarks/native/stream-seed.py opus-decode 7 0 32 32
done
```

[macOS arm64 samples](streaming-utp-macos.json) use a known peer, v2 metainfo,
32 KiB pieces and 32 KiB reads. Each column shows cumulative median milliseconds
from `add` across seven runs. The relay timestamps the first 512 forwarded
datagrams and reconstructs the plaintext exchange after decoding. Missing
wire milestones stay absent from `startup_ms` if the capture ends early.

| Milestone                        | Loopback |  LTE | Weak LTE |
| -------------------------------- | -------: | ---: | -------: |
| µTP SYN acknowledged             |        2 |   71 |      124 |
| BitTorrent handshake received    |        2 |  142 |      236 |
| Unchoke received                 |        2 |  207 |      362 |
| First request at seed            |        3 |  244 |      414 |
| First payload at receiver        |        3 |  277 |      470 |
| First 16 KiB block complete      |      130 |  755 |     1297 |
| First 32 KiB piece on the wire   |      223 | 1018 |     1792 |
| First verified read returned     |      224 | 1019 |     1796 |
| First 100 ms of stereo PCM ready |      225 | 1020 |     1796 |

On LTE the median per-run interval from first payload to complete piece
was 728 ms (72% of startup). The remaining work including verification,
storage, the Python callback and decoding took a median 1.92 ms. These
intervals use paired timestamps within each run.

In `librqbit-utp` 0.7.0 the IPv4 sender starts with 528-byte payloads.
The dispatcher pauses segmentation during MTU probes until acknowledgment
or expiry. A delayed ACK can add up to 40 ms to a round trip.

The following experiments used a temporary build of the same engine and
µTP dependency. These controls are local source edits. The shipped API
does not expose them. Each row compares medians within one series, seven
paired trials per profile with the same relay seeds and alternating order.

| Change                             | LTE ms    | Weak LTE ms |
| ---------------------------------- | --------- | ----------- |
| Receiver ACK delay from 40 to 5 ms | 994 → 889 | 1794 → 1551 |
| Defer MTU probing at both ends     | 956 → 642 | 1803 → 1153 |

Shorter ACKs won all 14 pairs with unchanged median packet counts in both
directions. Deferring the first probe increased median downstream packets
from 31 to 95 on LTE and 31 to 112 on weak LTE. Counts include queued
traffic and read-ahead at the time of the report. The slowest weak LTE
trial still took 2221 ms with deferred probing.

With jitter and loss disabled at 60 ms RTT, changing only the seed's probe
timing reduced startup from 984 to 626 ms. Changing only the receiver's
probe timing took 1003 ms. Shortening only the receiver's ACK delay took
842 ms (four trials each).

In the samples, `release` uses the regular library and `stock` uses default
settings in the experimental build. `later` sets the initial
`SegmentSizes::cooldown_remaining_packets` to 128 instead of 1. `ack5` arms
the delayed ACK timer for 5 ms. `both` combines these edits and `nagle-off`
sets `SocketOpts::disable_nagle`. Each array is in trial order. `ms` measures
time to PCM, `up` and `down` count UDP packets and `drops` sums simulated
losses. Fixed profiles disable jitter and loss.

#### µTP fast start

These results predate [padded MTU probes](../../crates/utp/README.md).
The local transport uses the available send window to schedule
the probe and limits the 5 ms delayed ACK timer to the first 64 KiB received
per connection. Set `ZT_STREAM_UTP_FAST_START` to `off` (default), `receiver`,
`seed` or `both` for the Rust benchmark.

```sh
export ZT_STREAM_NETWORK=lte
for side in off receiver seed both; do
  ZT_STREAM_UTP_FAST_START=$side python3 benchmarks/native/stream-seed.py opus-decode 5 0 32 32
done
for side in off both; do
  for video in utp-1080p utp-4k; do
    ZT_STREAM_UTP_FAST_START=$side python3 benchmarks/native/stream-seed.py "$video" 3 0
  done
done
```

[macOS arm64 samples](streaming-utp-fast-start-macos.json) use the same
relay seeds across configurations. Opus medians cover five runs to the
first 100 ms of stereo PCM, in milliseconds.

| Network  |  Off | Receiver | Seed | Both |
| -------- | ---: | -------: | ---: | ---: |
| LTE      | 1048 |      960 |  856 |  773 |
| Weak LTE | 1936 |     1763 | 1623 | 1482 |

With both endpoints enabled the median downstream packet count at audio
startup rose from 31 to 40 on LTE and from 32 to 49 on weak LTE. The
counts include read-ahead. Timings are local simulations with a known peer.

The video runs compare the first verified read (128 KiB for 1080p, 256 KiB
for 4K) and the first 16 MiB including startup. Each read is compared to the
source bytes. These runs measure transport and storage only. Playback,
decoding and browser behavior are outside this test.

| LTE median, 3 runs | First read off | First read both | 16 MiB off | 16 MiB both |
| ------------------ | -------------: | --------------: | ---------: | ----------: |
| 1080p              |        1386 ms |         1008 ms |    27.11 s |     26.26 s |
| 4K                 |        1643 ms |         1172 ms |    32.05 s |     25.93 s |

The first read was faster in all six pairs. The 16 MiB interval improved
in three pairs and regressed in three. The sample is too small to conclude
that sustained throughput changed. Some runs overlapped builds or other
benchmarks. These series preceded the failed-probe queue accounting fix.

#### Adaptive µTP startup

[macOS arm64 samples](streaming-utp-adaptive-macos.json) compare two local
builds with fast start enabled at both ends. The baseline already used
5 ms early ACKs and MTU probes at the end of a flight. The candidate starts
CUBIC at ten segments, slows growth when RTT rises, finishes MTU discovery
earlier and includes the loss recovery fixes. These runs precede the FIN
window fix. The comparison measures all changes together.

For a new comparison, build the same example against each transport revision
and save the executables under distinct names. Pass just one path to measure
the current version. The runner rotates binary order for each relay seed.

```sh
cargo build --locked -p z-torrent-utp --example transfer
python3 benchmarks/native/utp.py 3 lte-mtu,lte-step,lte-outage,lte-loss,lte-weak,lte target/debug/examples/transfer
python3 benchmarks/native/test_lte.py
```

The example connects two local UDP sockets through the Python relay, sends
a one-byte request and verifies the entire response. Times are cumulative
from connect, including the request. Each cell gives baseline → candidate
medians in milliseconds over three runs with debug binaries.

| Profile    |     32 KiB |     256 KiB |       1 MiB |
| ---------- | ---------: | ----------: | ----------: |
| lte        |  640 → 296 |  1313 → 608 | 1765 → 1003 |
| lte-weak   | 1043 → 533 | 2013 → 1319 | 4822 → 2949 |
| lte-mtu    | 1419 → 289 |  2607 → 956 | 4464 → 1353 |
| lte-loss   |  631 → 286 |  1299 → 694 | 3347 → 1724 |
| lte-step   |  892 → 274 | 1939 → 1170 | 3730 → 2970 |
| lte-outage | 1382 → 282 | 2468 → 2189 | 4647 → 4373 |

The last four profiles derive from LTE. They respectively drop IPv4 packets
above 1280 bytes including headers, raise random loss to 1%, add 140 ms
of nominal RTT, or drop all arriving packets. The last two events apply
from 450 ms until 800 ms after the first packet. A fast 32 KiB read can
finish before the event. On the MTU profile median downstream drops fell
from 14 to 4. The worst weak LTE candidate run took 10.145 s for 1 MiB.
Three samples cannot establish tail latency or sustained video throughput.

The separate release build trial uses a known v2 peer, a 32 KiB piece and
a 32 KiB read. Each result measures time to 100 ms of stereo PCM, including
the BitTorrent handshake and piece verification. Both builds used relay
seeds 1–7. The baseline ran first. Some runs overlapped other local work.

```sh
for profile in lte lte-weak lte-loss; do
  ZT_STREAM_NETWORK=$profile ZT_STREAM_UTP_FAST_START=both python3 benchmarks/native/stream-seed.py opus-decode 7 0 32 32
done
```

| Opus median | Baseline | Candidate |
| ----------- | -------: | --------: |
| LTE         |   783 ms |    477 ms |
| Weak LTE    |  1404 ms |    861 ms |
| LTE 1% loss |   855 ms |    466 ms |

With the FIN window fix included, repeating the four endpoint configurations
above on the same release build gave these medians over five runs each.
Only the selected endpoints enabled `utp_fast_start`.

| Opus median |     Off | Receiver only | Seed only |   Both |
| ----------- | ------: | ------------: | --------: | -----: |
| LTE         | 1043 ms |        966 ms |    538 ms | 471 ms |
| Weak LTE    | 2044 ms |       1785 ms |   1032 ms | 878 ms |

Most of the gain came from the seed. With both ends enabled, the median
downstream packet count by first PCM rose from 31 to 38 on LTE and from
32 to 38 on weak LTE. This includes read-ahead. For a third-party seed,
the receiver-only column is the closer comparison.

A single LTE run per video profile on the same build with both ends enabled
verified the first 16 MiB byte for byte. The first 128 KiB of 1080p took
772 ms and the first 256 KiB of 4K took 779 ms. The full reads took 20.475 s
and 21.672 s respectively. These checks cover data delivery only. The 4K
fixture targets 48 Mbit/s, above the 20 Mbit/s relay limit.

Run `make -C native test-v2-rasterbar test-node` for two-way interoperability.
The µTP cases disable TCP on the Rust side. Node runs them when the optional
`utp-native` module is available.

#### µTP loss recovery

The `lte-early` profile uses weak LTE timing and bandwidth, disables random
loss and drops exactly the fifth downstream datagram. In the 1 MiB transport
example this removes a packet from the first flight. The same packet number
can hit a different phase in a BitTorrent session.

Build the example as above and save each executable under a distinct name.
The runner alternates the order for each seed. The `retry_ms` array reports
the intervals between successive transmissions of each repeated downstream
µTP DATA sequence number, observed before the relay drops packets. Its length
counts retries, including MTU retries. A single 1 MiB transfer fits within the
sequence space. The reported intervals include the time to detect loss.

```sh
python3 benchmarks/native/utp.py 3 lte-early /path/to/before /path/to/early
python3 benchmarks/native/utp.py 10 lte-weak /path/to/before /path/to/early
```

[Local macOS arm64 samples](streaming-utp-recovery-macos.json) use fast start
on both peers. The baseline includes the adaptive startup and FIN window fix.
All candidates use the last full segment of recovery credit for the next
lost packet. With low delay they also use acknowledged bytes to rebuild
the congestion window after a loss.

- `keep_after_timeout` kept the additive increase even after a timeout.
- `stop_at_timeout` disabled it on the first retransmission timeout.
- `early_recovery` also disabled it on a loss that left at least ten segments
  in the window. This limits the change to connections that lost data while
  the congestion window was still small.

The screening runs shared relay seeds, with some overlap between builds and
benchmarks. In the follow-up comparison the baseline and `early_recovery`
alternated on the same seeds. All times include setup and the one-byte
request, in milliseconds. Each cell gives baseline → candidate.

| Profile   | Pairs | Median 32 KiB |  Median 256 KiB |  Median 1 MiB | Slowest 1 MiB | Total retries |
| --------- | ----: | ------------: | --------------: | ------------: | ------------: | ------------: |
| lte-early |     3 |     881 → 892 |     2899 → 2838 |   6220 → 5738 |   6311 → 6013 |         3 → 3 |
| lte-weak  |    10 |     577 → 576 | 1424.5 → 1459.5 | 5311.5 → 4842 |  10252 → 9858 |       58 → 58 |

The single early loss cost one retry per transfer. All three 1 MiB
transfers finished sooner. With random losses, seven of ten pairs finished
sooner in the alternating comparison. Results varied across runs.
In the screening runs the weak LTE median for 1 MiB
increased from 4184.5 to 5031.5 ms. The two sets of trials used the same
seeds. Some ran alongside builds or tests. The slowest observed run in
these small samples does not estimate a percentile.

A separate `opus-decode 7 0 32 32` release trial with fast start at both
endpoints measured time to 100 ms of stereo PCM. Median LTE startup moved
from 465 to 478 ms and weak LTE from 836 to 854 ms. These results show
no startup gain for Opus from the recovery change.

#### µTP congestion controllers

[Individual transfers and binary hashes](streaming-utp-controllers.json)
compare the [Rust controllers](../../crates/utp/README.md) with fast start at
both ends. Each debug run opens a fresh connection, sends a one-byte request
and checks a 1 MiB response byte for byte. Times start before connect.
These are transport measurements. They exclude torrent metadata, piece
verification and media decoding.

```sh
cargo build --locked -p z-torrent-utp --example transfer
python3 benchmarks/native/utp.py 3 lte,lte-rate,lte-weak,lte-loss target/debug/examples/transfer --controllers cubic paced bbr ledbat
# Linux only, as an unprivileged user with passwordless sudo for unshare
bash benchmarks/native/utp-tcp.sh target/debug/examples/transfer 3 cubic paced bbr ledbat
```

The macOS arm64 relay rotates the controller order across seeds 1–3.
`lte-rate` starts with the `lte` profile and changes downstream capacity
from 20 to 2 Mbit/s at 350 ms and to 10 Mbit/s at 1150 ms after the first
datagram. Each cell below contains median **32 KiB / 1 MiB** times in ms.

| Profile  |      CUBIC | Paced CUBIC |  BBR model |      LEDBAT |
| -------- | ---------: | ----------: | ---------: | ----------: |
| lte      |  264 / 945 |   302 / 928 | 329 / 1070 |  400 / 3153 |
| lte-rate | 263 / 2854 |  306 / 1976 | 384 / 2601 |  427 / 3367 |
| lte-weak | 469 / 5486 |  625 / 3198 | 687 / 3150 | 839 / 10392 |
| lte-loss | 265 / 1652 |  300 / 2245 | 359 / 1480 |  391 / 6032 |

Queue p95 and p99 use nearest ranks of packet waiting times before
downstream serialization, excluding propagation and packets rejected on
overflow. On `lte-rate`, median per-run p95 / p99 fell from 225 / 245 ms
with CUBIC to 141 / 148 ms with pacing, 47 / 87 ms with BBR and 11 / 17 ms
with LEDBAT. Median downstream overflow fell from 16 packets to zero for
all three alternatives. On `lte-weak` the BBR model traded a higher p95
queue time (81 vs 12 ms) for shorter transfers (3082–3273 vs 5186–9292 ms).
Three trials are insufficient to estimate startup percentiles.

The Linux x86_64 test runs one simultaneous TCP download. The script creates
an isolated network namespace, shapes loopback with `tc netem` (20/5 Mbit/s,
30 ms per direction, 256 packets per queue), then drops privileges before
running Python and Rust. It requires `ip`, `ethtool`, `tc` and `setpriv`.
TCP throughput covers the duration of the competing run, including setup.
The relay has no visibility into kernel queue delay.

| Controller  | Median 32 KiB, ms |      Median 1 MiB, ms | Median competing TCP, Mbit/s |
| ----------- | ----------------: | --------------------: | ---------------------------: |
| CUBIC       |               269 |                  2645 |                        14.73 |
| Paced CUBIC |               357 |                  4037 |                        16.25 |
| BBR model   |               450 |                  2169 |                        13.81 |
| LEDBAT      |                 — | 3/3 timed out at 30 s |                        18.86 |

The table uses the three complete rounds. A preliminary round stopped
at the first LEDBAT timeout before the runner could record timeouts.
Its BBR transfer took 5236 ms versus 1952–2295 ms in the complete series,
so the ranking under competition needs more trials. CUBIC delivered
the first 32 KiB fastest by median in every profile and remains the default.

#### Hybrid µTP sender

[Six rounds per controller](streaming-utp-hybrid.json) use the same
transfer and queue measurements as above. The seed and receiver both use
fast start. Each trial starts a fresh stream. The hybrid sender uses
CUBIC until it has at least 64 KiB of acknowledged payload, an estimated
delivery rate and a loss or persistent RTT increase. It then uses the
[experimental BBR model](../../crates/utp/README.md) for the rest of the
connection. Enabling this on a receiver cannot change a remote seed's
congestion control.

```sh
cargo build --locked -p z-torrent-utp --example transfer
python3 benchmarks/native/utp.py 6 lte-weak,lte-rate,lte-loss,lte target/debug/examples/transfer --controllers cubic hybrid bbr
# On Linux
bash benchmarks/native/utp-tcp.sh target/debug/examples/transfer 6 cubic hybrid bbr
```

Each cell reports the median time in ms to **32 KiB / 256 KiB / 1 MiB**.
The Linux test runs a real TCP flow in the same shaped queue. All other
rows use the macOS relay.

| Profile  |                 CUBIC |                 Hybrid |              BBR model |
| -------- | --------------------: | ---------------------: | ---------------------: |
| lte-weak |   589 / 1945.5 / 5781 |      550 / 1408 / 2994 |    750 / 1528 / 3206.5 |
| lte-rate | 289 / 1359.5 / 2335.5 |  292.5 / 1229 / 2591.5 |    352 / 1289.5 / 2513 |
| lte-loss |      297 / 663 / 2503 | 301.5 / 663.5 / 1599.5 | 360.5 / 769.5 / 1717.5 |
| lte      |   290 / 555.5 / 975.5 |  292.5 / 555.5 / 946.5 |   356 / 711.5 / 1124.5 |
| tcp      |  269 / 716.5 / 2645.5 |     268.5 / 722 / 1654 |      446 / 1085 / 2618 |

Hybrid finished 1 MiB sooner in five of six weak LTE pairs and all six
1% loss pairs. It also raised median per-run p95 queue time on weak LTE
from 15 to 99 ms. When capacity dropped and recovered, the first 256 KiB
arrived sooner by median, but the full transfer took 11% longer. The first
32 KiB precede the switch, so small differences there reflect run variation.

With hybrid the competing TCP flow received a median 12.12 Mbit/s versus
14.73 with CUBIC and 14.66 with BBR. The last Linux CUBIC run took 8316 ms
with one retry. Its other five runs took 2643–2651 ms. The table retains
all six observations. These small samples do not establish fairness or
tail latency. CUBIC remains the default.

For media trials, `ZT_STREAM_UTP_HYBRID=1` enables `utp_hybrid` only on the
Rust seed, independently of `ZT_STREAM_UTP_FAST_START`. The receiver uses
the default controller. Run with ffmpeg and libopusfile available.

```sh
make -C native rust-native
export ZT_RUST_NATIVE_ONLY=1 ZT_STREAM_UTP_FAST_START=both
for profile in lte lte-weak; do
  for enabled in 0 1; do
    ZT_STREAM_NETWORK=$profile ZT_STREAM_UTP_HYBRID=$enabled python3 benchmarks/native/stream-seed.py opus-decode 6 0 32 32
  done
done
for video in utp-1080p utp-4k; do
  ZT_STREAM_NETWORK=lte ZT_STREAM_UTP_HYBRID=1 python3 benchmarks/native/stream-seed.py "$video" 1 0
done
```

With the release build and 32 KiB pieces, median time to the first 100 ms
of decoded Opus changed from 429 to 431 ms on LTE and from 880 to 868 ms on
weak LTE (six trials per mode and profile). The decoder consumed 32 KiB in
every run, before the controller could switch. This provides no evidence of
faster audio startup. A separate hybrid-only read verified the first 16 MiB
of each 1080p and 4K fixture byte for byte. Those two runs check integrity
only and do not measure video playback or sustained 4K capacity.

#### Adaptive pacing after the hybrid switch

[Paired relay samples and Linux trials](streaming-utp-queue.json) compare
the previous hybrid sender with the new [RTT-based pacing ceiling](../../crates/utp/README.md).
The ceiling only affects fresh data after the switch to BBR. The previous
build used BBR's pacing rate directly. The default CUBIC sender is unchanged.

```sh
cargo build --locked -p z-torrent-utp --example transfer
python3 benchmarks/native/utp.py 6 lte-weak,lte-rate,lte-loss,lte /path/to/previous target/debug/examples/transfer --controllers hybrid
# Linux, once per build
bash benchmarks/native/utp-tcp.sh target/debug/examples/transfer 6 cubic hybrid
```

The macOS relay alternated build order across six seeds per profile.
Each cell shows **previous / limited** in milliseconds. Queue columns
are medians of the six per-run packet waiting time percentiles. They
exclude propagation. The sender only sees RTT, which includes reverse
traffic and jitter. The 20–40 ms target cannot guarantee a queue bound.

| Profile  |  First 32 KiB |      Full 1 MiB |     Queue p95 |     Queue p99 |
| -------- | ------------: | --------------: | ------------: | ------------: |
| lte-weak | 556.5 / 553.0 | 3012.5 / 3719.5 |   88.2 / 41.3 |   99.4 / 53.9 |
| lte-rate | 293.5 / 290.5 | 2671.5 / 2639.5 | 122.2 / 116.3 | 148.6 / 148.8 |
| lte-loss | 292.5 / 293.0 | 1549.0 / 1568.5 |   19.5 / 19.3 |   24.9 / 26.2 |
| lte      | 295.0 / 289.5 |   995.0 / 992.5 |   94.7 / 43.5 |  100.3 / 48.6 |

Queue p95 fell in five of six pairs on both normal and weak LTE. On
normal LTE the median transfer time barely changed. On weak LTE the
median increased by 707 ms (23%). Neither the rate change nor the 1%
loss profile showed a consistent queue improvement. These trials use
the same seeds as the initial tuning runs, so they estimate the tradeoff
on these profiles only.

On Linux the two builds ran in separate batches with six runs per
controller and alternating controller order. Median competing TCP goodput
with hybrid rose from 12.045 to 14.295 Mbit/s. In exchange, the median µTP
time for 1 MiB increased from 1637 to 2396 ms. The CUBIC controls measured
14.73 and 14.72 Mbit/s for TCP, and 2647.5 and 2645 ms for µTP. The same
Linux setup and netem limits apply as in the controller comparison above.

#### Playback-aware request pacing

[Release trials on macOS arm64](streaming-utp-playback.json) compare the
same hybrid µTP seed and receiver settings before and after receiver
pacing. This uses the native player benchmark's verified reads, with a
32 MiB synthetic file, 256 KiB pieces and an eight-second playback clock
at 512 KiB/s. The player reads the next piece while consuming the current
one, verifies 4 MiB and then seeks to the penultimate piece. No codec runs.

```sh
make -C native rust-native
for profile in lte lte-weak; do
  for seed in 1 2 3; do
    ZT_RUST_NATIVE_ONLY=1 python3 benchmarks/native/utp-playback.py "$profile" "$seed"
  done
done
```

With a live playback rate, ten contiguous verified seconds beyond the
read cursor allow the receiver to space speculative piece reservations at
1.25 times consumption. The budget is shared across sources. It preserves
the existing read-ahead horizon and lets in-flight transfers finish.
Without enough verified data the ordinary scheduler keeps filling requests.

Medians below show **before / after** over three paired seeds. Received
payload is sampled immediately before the seek, including unfinished
pieces. Waiting during playback excludes startup and the final seek.

| Profile  | Received, MiB | Startup, ms | Waiting during playback, ms |    Seek, ms |
| -------- | ------------: | ----------: | --------------------------: | ----------: |
| lte      | 17.80 / 11.00 |   695 / 686 |                       0 / 0 |   587 / 286 |
| lte-weak |   4.84 / 4.42 | 1597 / 1981 |                   106 / 430 | 1371 / 1265 |

On LTE, pre-seek payload fell by 38% for the same amount played. That
difference measures deferred work. If the user keeps watching, those pieces
may still be useful. With the weak profile, all runs received less than
5 MiB before the seek, too little to trigger pacing even at the beginning.
Observed stalls ranged from 20 to 2577 ms in total. Three pairs do not
establish a startup or stall improvement.

#### Chromium 161 on macOS arm64

[Raw samples and bundle hashes](streaming-macos.json) compare the browser
bundle at `3c81d288` with batched v2 hash requests, the empty IndexedDB check
and playback-aware request depth. Each cell shows the median of three trials,
in milliseconds. The same Rust seed build served both clients. These numbers
do not measure the change to the Rust receiver.

| Profile | Start before | Start after | Seek before | Seek after |
| --- | ---: | ---: | ---: | ---: |
| audio | 5627 | 4804 | 14571 | 12119 |
| 1080p | 416 | 402 | 1282 | 1043 |
| 4k | 502 | 396 | 277 | 276 |

All 18 trials started before completion and sought outside the player's
buffer. No stalls were recorded outside seeking. One updated 1080p trial
dropped two frames. For 4K, median time between metadata and readiness fell
from 96 ms to 2 ms. Ogg remained slow at 320 kbit/s. Chromium requested
the end of the file before playing and probed several ranges during the seek.

The raw file also retains a preliminary series that shared one Rust session
across six clients per profile. It included a 14.4 s startup and a 10.3 s stall.
The cause is unresolved. The table uses fresh sessions to avoid carrying
peer state between trials. Audio and video ran in separate processes with
overlapping tests on the host. Small timing differences may reflect host load.

#### Ogg Opus range probes

[Follow-up measurements](streaming-ogg-macos.json) use the updated browser
bundle above as the baseline. Each row compares three paired trials per
build with the same 60 s Ogg fixture, 64 KiB pieces and a fresh seed for
each playback. Times and received bytes are medians.

| Upload cap | Start ms before → after | Seek ms before → after | Bytes by start before → after |
| --- | ---: | ---: | ---: |
| 320 kbit/s | 4795 → 3998 | 12116 → 10474 | 194002 → 161198 |
| Unlimited | 314 → 312 | 6 → 5 | 243183 → 161198 |

Chromium read the beginning and tail before playing. For the seek to 45 s
it probed several noncontiguous ranges. The browser now requests the first
two pieces of each Ogg audio range one at a time. Before advancing past each
one, it allows 16 ms for cancellation unless the next piece is verified or
ends the range. A third read restores normal prefetch. No stalls occurred
outside seeking. All unlimited seeks were buffered and all capped seeks were
unbuffered. The unlimited timings are too close to establish a speedup.
The host ran other tests concurrently. Repeat with the two commands below
and set `ZT_RTC_BASELINE_JS` for paired results.

```sh
node benchmarks/native/streaming.mjs 3 audio
ZT_STREAM_MBPS=0 node benchmarks/native/streaming.mjs 3 audio
```

#### Rust receiver with Ogg Opus

Run from the repository root with FFmpeg, Playwright Chromium and the Rust
session library. Arguments are mode, runs, upload bytes/s (0 uncapped) and
piece size in KiB. All modes use the same 60 s Opus fixture as above.

```sh
make -C native rust-native
python3 benchmarks/native/stream-seed.py opus-http 3 40000 64
python3 benchmarks/native/stream-seed.py opus-http 3 0 64
python3 benchmarks/native/stream-seed.py opus-read 3 40000 256
python3 benchmarks/native/stream-seed.py opus-read 3 40000 64
```

Each run starts fresh Rust sessions over loopback TCP with v2 metainfo
and a known peer. Timing starts at add. The HTTP timer ends when Chromium's
muted audio play promise resolves and the player reports back. The browser
page is reused. Direct reads end when 64 KiB match the source. These timings
exclude discovery, magnet resolution and real mobile network conditions.

macOS arm64 results with a 320 kbit/s cap, three trials each.

| Mode                       | Piece KiB | Start samples (ms)  | Median ms | Median received bytes |
| -------------------------- | --------: | ------------------- | --------: | --------------------: |
| HTTP before                |        64 | 10414, 10246, 10250 |     10250 |                421754 |
| HTTP after                 |        64 | 4111, 3696, 3696    |      3696 |                159610 |
| Direct read, default piece |       256 | 6147, 6146, 6147    |      6147 |                262144 |
| Direct read, smaller piece |        64 | 1231, 1232, 1231    |      1231 |                 65536 |

With HTTP enabled, single-file Ogg peers start with at most four outstanding
blocks. A full-range audio request from the browser gives the
last 64 KiB read-ahead priority while the header is pending. Chromium probed
offset 1114112 on this file. The first updated run received one extra block.
Uncapped HTTP runs took 154, 5, 5 ms before and 133, 6, 5 ms after. All had
already received the whole file, and the first run includes player warm-up.

The direct-read rows compare two new torrents on the same updated engine.
Use `Client::seed_with_piece_length` to choose smaller pieces when creating
a torrent. This changes its info hash and increases metadata overhead.

#### Time to decoded Opus audio

`opus-decode` feeds verified Rust reads into a non-seekable libopusfile
decoder until it produces at least 4,800 stereo frames (100 ms at 48 kHz).
It checks for a non-silent signal. The final argument sets the read size
in KiB (default 32). Install libopusfile or set `OPUSFILE_LIBRARY` to its
shared library path. No sound device is involved.

```sh
python3 benchmarks/native/stream-seed.py opus-decode 3 40000 32 128
python3 benchmarks/native/stream-seed.py opus-decode 3 40000 32 32
python3 benchmarks/native/stream-seed.py opus-http 3 40000 32
```

Three trials per row on macOS arm64 with libopusfile 0.12. The seed can
send its first 16 KiB block immediately and then paces traffic at 40,000 B/s.
The times measure local startup with that burst allowance. The direct
benchmark reproduces read sizes independently of the Desktop and Server UI.

| Piece KiB | Read KiB | Decode samples (ms) | Median ms | Received KiB |
| --------: | -------: | ------------------- | --------: | -----------: |
|       256 |       32 | 6147, 6146, 6147    |      6147 |          256 |
|        64 |       32 | 1232, 1232, 1233    |      1232 |           64 |
|        32 |      128 | 2870, 2871, 2872    |      2871 |          128 |
|        32 |       64 | 1232, 1233, 1232    |      1232 |           64 |
|        32 |       32 | 412, 419, 412       |       412 |           32 |
|        16 |       16 | 412, 414, 414       |       414 |           32 |

Desktop and Server now deliver Ogg audio in chunks bounded by 32 KiB
boundaries in the torrent. The 16 KiB case needed two reads for this
fixture. Other bitrates, page sizes and tags can change the minimum.

With 32 KiB pieces, Chromium over Rust HTTP took 4669, 4510, 4511 ms before
the follow-up and 3041, 2878, 2876 ms after it. Bytes received fell from
192378 to 126842. The first queue now fits a single small piece, and the
browser's short tail request retains priority through EOF. The 64 KiB
control took 3835, 3691, 3691 ms. Uncapped 32 KiB runs took 141, 9, 6 ms
and downloaded the entire file. Other local tests ran concurrently.

### Rust WebRTC sessions

Build the Node tracker and `make -C native rust-rtc`, then run
`node benchmarks/native/rtc.mjs --mib 128 --runs 5`. The tracker runs on
loopback. Two Rust sessions use WebRTC only, with no external ICE servers.
The benchmark verifies every file and measures active throughput from the
first nonzero receive sample to completion. CPU time includes both sessions
and Python polling. The WebSocket tracker runs in a separate process.

[Five alternating macOS trials per build](rtc-session-macos.json) compared
16 KiB messages with negotiated messages up to 64 KiB. Median active speed
changed from 50.35 to 51.00 MiB/s and CPU cost from 60.75 to 58.84 ms/MiB.
Startup varied from 61 to 1076 ms across both builds, with medians of 71 and
119 ms. Speed ranges overlap. A separate two-second sample showed frequent
UDP sends and receives in libdatachannel's SCTP/DTLS path. These local runs
do not establish browser, TURN or WAN performance.

#### Rust rtc backend

From the repository root with the Node tracker and browser bundle built:

```sh
make -C native rust-rtc
node benchmarks/native/rtc.mjs --backend rtc --mib 128 --runs 5
make -C native test-rtc-session
ZT_RTC_MIB=32 make -C native test-rtc-session
```

[Local macOS samples](rtc-managed-macos.json) use the same release library
for both Rust transports. Each trial changes both peers together. Order
alternates between pairs. Medians for 128 MiB plus 17 bytes:

| Backend | Active MiB/s | CPU ms/MiB | First bytes ms | Completion s |
| --- | ---: | ---: | ---: | ---: |
| libdatachannel | 53.89 | 57.43 | 78 | 2.472 |
| rtc 0.22.0-alpha.2 | 151.81 | 16.19 | 65 | 0.904 |

The browser benchmark uses a v1 torrent with 256 KiB pieces, WebRTC only,
and Chromium with local IP masking disabled. In three rtc runs with 32 MiB
plus 17 bytes, Rust to Chromium reached 41.19 MiB/s median (34.14–41.62)
and Chromium to Rust reached 33.56 MiB/s (22.76–34.05). The first sample
overlapped the end of another local browser run. Chromium times the first
download event through completion. Rust uses the polling method above.
Both validate the result outside the timed interval. A single
`ZT_RTC_MIB=32 make -C native test-webrtc-session` baseline with libdatachannel
reached 26.76 MiB/s to Chromium. The reverse transfer timed out after
2,654,208 received bytes. This is insufficient for a browser speedup estimate.

A separate raw DataChannel experiment used
`node experiments/rtc/browser.mjs 32 1 65536 rtc send` with 16 and 64 KiB
messages and three runs per setting. The inline byte comparison took 36
and 34 ms respectively. With `ZT_DEFER_VERIFY=1`, copying and checking at
the end raised median active throughput from 50.23 to 50.79 and from 52.94
to 54.38 MiB/s, but increased total times from 648 to 676 and 619 to 632 ms.
This measures synthetic byte comparison, separate from torrent piece hashing.

#### Scaling one Chromium client across Rust peers

Build the Node tracker, browser bundle and `make -C native rust-rtc`. With
Playwright Chromium installed, run from the repository root:

```sh
node benchmarks/native/rtc-browser.mjs 32 3 1,2,4,8
```

Arguments specify MiB per file, rounds and peer counts. The runner adds a
17-byte tail, reverses peer order each round and emits JSON lines. Override
`ZT_RTC_HOST` to choose a local IPv4 interface. This local test disables
Chromium's mDNS masking. Each Rust session has its own loopback WebSocket
tracker shared only with Chromium. TCP, uTP and external discovery are off.
The Rust peers cannot transfer pieces to each other.

- **Download** measures one v1 torrent with 256 KiB pieces. All Rust seeds
  share the work. The timer starts at the browser's first torrent download
  event and stops at completion. It excludes the first event's bytes.
- **Upload** sends a complete copy from Chromium to each independent Rust
  receiver. The rate sums useful bytes over one common interval from the
  first nonzero Rust sample until the last receiver finishes, subtracting
  bytes already received at that first sample. Polling sleeps for 5 ms
  between passes.
- Chromium checks SHA-256 and Rust checks every downloaded copy against
  the original after timing. `wireBytes` records payload bytes per browser
  connection in connection order. Redundant blocks may increase these
  counters without increasing useful throughput.

[Chromium 161 on macOS arm64](rtc-browser-macos.json), three rounds per
configuration with rtc 0.22.0-alpha.2 and 32 MiB plus 17 bytes per file.
All requested connections transferred payload in all 24 trials.

| Rust peers | Download MiB/s median (range) | Upload MiB/s median (range) |
| ---: | ---: | ---: |
| 1 | 40.77 (36.77–41.90) | 34.60 (34.59–35.11) |
| 2 | 42.60 (40.90–53.95) | 34.46 (34.07–38.48) |
| 4 | 47.41 (43.84–47.48) | 38.22 (35.89–38.41) |
| 8 | 49.06 (48.71–51.21) | 38.21 (37.99–38.62) |

At eight peers the busiest seed contributed 24–31% of wire payload.
Doubling from four to eight peers increased median download throughput
by 3.5% and left median upload throughput essentially unchanged. This
single-host test shares CPU across all peers and includes torrent scheduling.
It cannot isolate a Chromium transport limit or predict WAN performance.

#### Adaptive RTC send queues

From the same build, compare both Rust send policies with the same payload.
The benchmark alternates policy order between rounds. The adaptive rows also
capture [session metrics](../../native/SESSION.md#experimental-rust-datachannel)
after Chromium verifies the file. The default benchmark uses fixed thresholds.

```sh
ZT_RTC_DOWNLOAD_ONLY=1 ZT_RTC_WINDOW=both node benchmarks/native/rtc-browser.mjs 32 3 1,2,4,8
```

For a remote Chromium instance, connect to the matching Playwright
`chromium.launchServer` endpoint via `ZT_RTC_BROWSER_WS`. Keep it on loopback,
use SSH local forwarding for the control endpoint and reverse-forward the
HTTP port (`ZT_RTC_PORT`) and the next N tracker ports to the same loopback
ports on the browser host. Set `ZT_RTC_HOST` to a reachable sender IPv4
address for direct UDP. Only use a trusted remote browser and test data.

Where direct UDP is unavailable, the optional SSH benchmark uses one
UDP socket per peer at each end and a single SSH stream for the datagrams.
The tracker substitutes these local socket addresses in the SDP. Each
socket accepts packets only from its own bound address and the first local
source port. The remote host needs Python 3 and receives the bridge script.
Use the browser host's actual local IPv4 address for `ZT_RTC_REMOTE_IP`.
This mode measures the SSH path including TCP retransmissions, head-of-line
blocking and framing overhead. It cannot characterize direct UDP loss.

```sh
# Set ZT_RTC_BROWSER_WS and ZT_RTC_REMOTE_IP for the remote browser first.
ZT_RTC_DOWNLOAD_ONLY=1 ZT_RTC_WINDOW=both ZT_RTC_HOST=127.0.0.1 \
  ZT_RTC_SSH=lab-cm ZT_RTC_PORT=38300 node benchmarks/native/rtc-browser.mjs 6 3 1,4
```

[Final paired samples](rtc-window-macos-linux.json) use the same release
library with the switch off and on. Each median covers three verified
downloads. The local series used macOS Chromium 161 and 32 MiB plus 17 bytes.
The remote series used Mac senders, Linux Chromium 158 on lab-cm and 6 MiB
plus 17 bytes. Both series ran separately. Direct UDP probes timed out and
the direct WebRTC trial did not complete, so all Linux samples used the
SSH bridge.

| Browser | Senders | Fixed MiB/s | Adaptive MiB/s | Change |
| --- | ---: | ---: | ---: | ---: |
| Mac | 1 | 39.28 | 39.39 | +0.3% |
| Mac | 2 | 43.72 | 42.61 | −2.5% |
| Mac | 4 | 45.75 | 46.95 | +2.6% |
| Mac | 8 | 49.57 | 50.53 | +1.9% |
| Linux over SSH | 1 | 1.97 | 2.06 | +4.6% |
| Linux over SSH | 4 | 3.36 | 3.36 | 0.0% |

A single sender kept the same 512 KiB threshold in both modes. Its Linux
rates spanned 1.06–2.15 MiB/s, illustrating the noise in this comparison.
With four Linux-bound senders the adaptive threshold reached 128 KiB per
sender. The tests show no consistent throughput benefit. The much larger
effect in the [raw transport experiment](../../experiments/rtc/README.md#multiple-rust-peers-on-one-chromium-page)
used static ranges and no torrent scheduler. Keep adaptive mode opt-in.

#### Chromium download CPU profiles

Build the browser bundle and core with source maps, the Node tracker and
`make -C native rust-rtc`. With Playwright Chromium installed, run from the
repository root. Keep the matching bundle and maps until symbolization.

```sh
profiles=$(mktemp -d)
ZT_RTC_DOWNLOAD_ONLY=1 ZT_RTC_PROFILE_DIR="$profiles" \
  node benchmarks/native/rtc-browser.mjs 64 3 1,4,8
node benchmarks/native/rtc-profile.mjs "$profiles"/*.cpuprofile
ZT_RTC_DOWNLOAD_ONLY=1 ZT_RTC_CONTROLS=1 \
  node benchmarks/native/rtc-browser.mjs 64 3 1,8
```

The first series pairs each normal download with one using the DevTools
V8 profiler on the page. Order alternates each round. The requested sample
interval is 500 µs. Profiling starts at the first torrent download event
and stops at completion, before the final file read and SHA-256 check.
Every run retains normal v1 piece verification. Open the raw profiles in
DevTools or use the second command to map leaf samples through the standalone
and core source maps. Locations identify function starts. A left arrow
names a native call's nearest bundle caller.

The third command alternates production IndexedDB and a benchmark-only
Map with asynchronous callbacks. The historical samples below also included
an `immediate` control that disabled the browser adapter's idle callback.
This is now the browser default. See the scheduler comparison below for
running both modes of an older bundle.

The V8 profile covers the renderer main thread. The idle category can include
time spent waiting on other threads. Native WebRTC, WebCrypto and IndexedDB
work outside V8 is not accounted for by the initiating JS frame. Percentages
below count leaf samples, including idle, across three profiles per peer count.

[Recorded profiles and controls](rtc-profile-macos.json) on macOS arm64 with
Chromium 161, 64 MiB plus 17 bytes, 256 KiB pieces and fixed Rust send queues.
The two rate columns show medians in MiB/s. IndexedDB includes leaf locations
in the store adapter and native calls attributed to it. Hash refers to the
`uint8-util` wrapper that calls WebCrypto for SHA-1.

| Rust seeds | Normal | Profiled | V8 idle | Hash | IndexedDB | GC |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 49.67 | 48.09 | 89.29% | 2.25% | 2.13% | 0.43% |
| 4 | 52.00 | 54.94 | 86.31% | 3.15% | 2.52% | 0.56% |
| 8 | 56.52 | 56.91 | 86.04% | 2.71% | 2.33% | 0.52% |

Across 14,229 samples, 87.31% were idle. Concatenation in `uint8-util`
accounted for 0.52%. This measures one copying function, not all copies
within the browser. Run-to-run variation exceeds some of the differences
between profiled and normal transfers.

Separate unprofiled controls, median MiB/s over three rounds:

| Seeds | IndexedDB | RAM | IndexedDB with immediate scheduling | Scheduling gain |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 48.50 | 48.56 | 59.08 | +21.8% |
| 8 | 56.91 | 57.50 | 61.40 | +7.9% |

One preliminary immediate trial established only one of eight expected
connections. The complete series was repeated. All 18 control transfers
used the requested number of active peers and passed the file hash check.
Immediate scheduling won in each paired round. The experiment keeps
`#deferUpdate` microtask batching and skips the additional
`requestIdleCallback` in `Torrent.#update`. It covers a foreground test page
without competing UI work. Input latency and frame pacing under playback load
remain unmeasured.

#### Browser comparison with WebTorrent

The runner uses the browser bundle from the WebTorrent dependency pinned
by `packages/node`. Build the same components as for the scaling test.
Run each command separately from the repository root:

```sh
ZT_RTC_COMPARE=default ZT_RTC_DOWNLOAD_ONLY=1 node benchmarks/native/rtc-browser.mjs 64 3 1,8
ZT_RTC_COMPARE=memory ZT_RTC_DOWNLOAD_ONLY=1 node benchmarks/native/rtc-browser.mjs 64 3 1,8
ZT_RTC_COMPARE=default ZT_RTC_UPLOAD_ONLY=1 node benchmarks/native/rtc-browser.mjs 32 3 1,8
```

All clients use the same local Rust peers, private trackers and random v1
payload within a series. Each trial opens a fresh browser context. Peer
order reverses and client order rotates between rounds. `default` retains
each client's browser storage. `memory` gives all clients the same in-page
Map implementation with asynchronous callbacks. The historical results
below predate the change to immediate scheduling. The commands above now
compare the current Z-Torrent build with WebTorrent. To include the two
historical download modes, supply the older bundle as described below.

Download throughput starts at the first torrent download event. A
requestAnimationFrame loop runs during that interval and records gaps
between callbacks, including the partial intervals at either end. This is
a timing check on an otherwise empty headless page. It does not measure
interaction latency, rendering a busy dashboard or background tab behavior.
The runner checks that each connection contributed payload. It reports
invalid peer counts with an error and exits nonzero after the series.

[Local comparison samples](rtc-clients-macos.json) use Chromium 161 on macOS
arm64 and WebTorrent 3.0.21. Rates are median active MiB/s over three
complete rounds. In round two of the default eight-seed downloads, WebTorrent
opened eight connections and received the entire file from just one. That
trial passed the hash check but failed the active-peer check. We excluded
the whole three-client round and reran all three with
`ZT_RTC_COMPARE=default ZT_RTC_DOWNLOAD_ONLY=1 node benchmarks/native/rtc-browser.mjs 64 1 8`.
The raw data includes the excluded rows and marks the replacement rows
with `repeat: true`.

| Download (64 MiB + 17 bytes) | Seeds | WebTorrent | Z-Torrent | Z-Torrent immediate |
| --- | ---: | ---: | ---: | ---: |
| Default storage | 1 | 57.31 | 55.29 | 59.77 |
| Default storage | 8 | 58.20 | 58.96 | 61.05 |
| Shared RAM implementation | 1 | 56.22 | 54.26 | 59.68 |
| Shared RAM implementation | 8 | 58.39 | 59.61 | 60.93 |

Immediate scheduling led in all 12 complete download comparisons. Its
largest observed callback gap was 19.0 ms. No valid download recorded a
gap above 50 ms. Small differences in active throughput on this host may
not persist on slower links or during playback.

| Upload (32 MiB + 17 bytes per receiver) | Receivers | WebTorrent | Z-Torrent |
| --- | ---: | ---: | ---: |
| Default storage | 1 | 23.09 | 34.36 |
| Default storage | 8 | 37.16 | 37.54 |
| Shared RAM implementation | 1 | 23.05 | 22.78 |

Repeat the RAM upload control with
`ZT_RTC_COMPARE=memory ZT_RTC_UPLOAD_ONLY=1 node benchmarks/native/rtc-browser.mjs 32 3 1`.
Both clients alternated between roughly 23 and 34 MiB/s with a single
receiver, including in RAM. Three trials are insufficient to establish a
single-receiver advantage. The eight-receiver totals include eight full
copies and run through the last receiver's completion.

#### Browser request scheduler

The browser now schedules requests immediately and retains per-block
refill. To reproduce the four-way experiment, use a disposable checkout.
Save a trusted pre-change standalone bundle built with the browser idle
callback enabled, then run these commands from the current source tree
with that bundle still in dist. Omit the patch step to test production.

```sh
baseline=$(mktemp)
cp packages/browser/dist/z-torrent.min.js "$baseline"
git apply benchmarks/native/rtc-refill.patch
pnpm --filter @z-torrent/core run build
pnpm --filter @z-torrent/browser run build
ZT_RTC_BASELINE_JS="$baseline" ZT_RTC_COMPARE=default ZT_RTC_DOWNLOAD_ONLY=1 \
  node benchmarks/native/rtc-browser.mjs 64 4 1,8
```

The runner rotates four clients. `zt-previous` runs the saved bundle,
`zt-immediate` runs that same bundle with its idle callback disabled,
`zt` runs the new build and `webtorrent` runs the pinned browser client.
The immediate control retains the old per-block refill policy. All
Z-Torrent variants use IndexedDB and verify pieces. The runner checks
the final SHA-256 digest and records payload bytes per connection.

The [experimental patch](rtc-refill.patch) coalesces scheduler continuations
into the same microtask as block completions.
Once a WebRTC queue reaches its target, ordinary downloads and minute
prefetch wait for one quarter of the target to drain (rounded down,
at most 16 blocks). Targets below eight refill immediately. Near playback
requests can take any free slot up to the peer limit. The scheduler still
visits peers in round-robin passes and issues individual wire requests.

[Raw samples](rtc-scheduler-macos.json), Chromium 161 on macOS arm64,
64 MiB + 17 bytes, 256 KiB pieces, local Rust seeds, fixed send queues,
default stores. Median active download MiB/s over four complete rounds.

| Seeds | Previous | Immediate (selected) | Immediate + experimental patch | WebTorrent 3.0.21 |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 55.28 | 59.51 | 59.28 | 55.99 |
| 8 | 59.42 | 61.55 | 60.87 | 57.67 |

In these samples `zt` denotes the patched trial build. The shipped policy
matches `zt-immediate`. After accounting for the idle callback setting
and minifier symbol names, the production and baseline bundles matched.
In the second eight-seed round WebTorrent received all bytes from one
peer. All four entries from that round are marked `excluded`. The rerun
used `64 1 8` with the same environment and is marked `repeat`.

Immediate scheduling beat the previous policy in all eight valid pairs.
The patch lost six of eight pairs to immediate scheduling alone. The
largest animation frame gap for immediate scheduling was 18.8 ms on an
otherwise empty page. These local runs do not establish WAN throughput
or playback responsiveness.

#### Mac to Linux browser comparison and video

Use the loopback Playwright endpoint and SSH forwards described in the
remote Chromium setup above. Forward the HTTP port and the next four
tracker ports. Export `ZT_RTC_BROWSER_WS`, `ZT_RTC_REMOTE_IP` and the
following variables in the benchmark shell. Run series separately.

```sh
export ZT_RTC_DOWNLOAD_ONLY=1 ZT_RTC_COMPARE=default ZT_RTC_HOST=127.0.0.1
export ZT_RTC_SSH=lab-cm ZT_RTC_PORT=38700
node benchmarks/native/rtc-browser.mjs 6 3 1,4
ZT_RTC_ADD_RTT_MS=100 node benchmarks/native/rtc-browser.mjs 6 2 1
ZT_RTC_ADD_RTT_MS=100 ZT_RTC_LOSS_PCT=1 node benchmarks/native/rtc-browser.mjs 6 2 1
```

The bridge holds incoming datagrams at each end for half the added RTT.
Loss is a percentage per direction applied before delivery, using separate
fixed random seeds. It affects control packets too. Packet counts and
timing differ between clients. The underlying SSH/TCP connection still
retransmits lost bytes. These settings do not change the host interfaces.
Run `python3 benchmarks/native/test_rtc_bridge.py` for loopback checks.

The playback test uses a silent VP8 WebM test pattern. Use this command
to generate the file once on the seeding host. Its contents replace the
random payload regardless of the MiB argument.

```sh
video=$(mktemp -d)/test.webm
ffmpeg -f lavfi -i 'testsrc2=size=1280x720:rate=30' -t 12 -c:v libvpx \
  -deadline realtime -cpu-used 6 -threads 4 -b:v 4M -g 30 -f webm -live 1 "$video"
ZT_RTC_VIDEO="$video" ZT_RTC_VIDEO_SECONDS=12 ZT_RTC_ADD_RTT_MS=100 \
  node benchmarks/native/rtc-browser.mjs 6 1 1
```

The page appends each client's async file iterator to a MediaSource
buffer. The duration supplies an average byte rate for Z-Torrent's
playback windows. Startup runs from the first torrent download event to
the first HTML video `playing` event. Rebuffering counts subsequent
`waiting` to `playing` intervals. `playedAtCompletion` gives the video
position in seconds at torrent completion. Active throughput stops at
torrent completion even if playback continues. A trial requires playback
to end within 250 ms of the specified media duration and the entire file
to pass SHA-256 verification.

[SSH comparison samples](rtc-clients-macos-linux.json) use a Mac Rust
sender and headless Chromium 158 on Linux, WebTorrent 3.0.21, 256 KiB
pieces and fixed Rust send windows. Direct UDP echo returned 0 of 10
probes and ICMP returned 0 of 12. Neither establishes the actual packet
loss rate. Median application echo over a separate established SSH
connection was 47.9 ms across 21 probes after warm-up, ranging from 45.0
to 155.3 ms. An extra 100 ms in the bridge approximates a 148 ms path
at that median. There is no guarantee of constant RTT.

| Random payload | Seeds | Added RTT | Injected loss | Pairs | Z-Torrent MiB/s | WebTorrent MiB/s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 6 MiB + 17 B | 1 | 0 ms | 0% | 3 | 2.25 | 2.40 |
| 6 MiB + 17 B | 4 | 0 ms | 0% | 3 | 3.61 | 3.06 |
| 6 MiB + 17 B | 1 | 100 ms | 0% | 2 | 0.70 | 0.845 |
| 1 MiB + 17 B | 1 | 100 ms | 1% | 2 | 0.065 | 0.065 |

Rates are medians of the logged active MiB/s values (rounded to 0.01
per trial). Z-Torrent won two of three four-seed pairs and lost all
three single-seed pairs on the unmodified SSH path. The four-seed medians
are sensitive to individual trials. With added delay and loss, the first
6 MiB Z-Torrent run hit the 70 s worker timeout before WebTorrent was
attempted. The smaller rerun used the same command with `1 2 1`. Each
client won once. The timeout is recorded separately.

For video, repeat the playback command with `6 1 4` for four seeds.
Each cell below comes from **one** playback of the same 6,013,232-byte
file, with +100 ms RTT and no artificial loss. All durations are in ms.

| Seeds | Client | Startup | Pauses | Total pause time | Dropped frames / 360 |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1 | Z-Torrent | 2626 | 2 | 508 | 2 |
| 1 | WebTorrent | 2579 | 1 | 396 | 1 |
| 4 | Z-Torrent | 1344 | 0 | 0 | 0 |
| 4 | WebTorrent | 1769 | 0 | 0 | 0 |

All four videos started before the download finished. The short clip
exercises startup and near playback. It cannot evaluate minute-long
prefetch, sustained rebuffering or seeking.

#### JS 0.3.0 and Rust 0.2.0 on Apple M3 Pro

[Source build measurements](release-0.3.0-m3-pro.json) use a 512 MiB file
plus 17 bytes on macOS 27.3. Each pair runs in separate processes on the
same machine. One warm-up and five measured transfers per pair rotate
through seven clients. The independent SHA-256 check follows each transfer.
Disk cache residency is uncontrolled. The Rust C ABI receiver includes
the Python harness. RSS includes runtime and resident file mappings.
`ZT_BENCH_RSS=1` collects each child's lifetime peak using wait4. Values
in the JSON are bytes. Do not sum the two peaks as simultaneous usage.

Build the workspace, native Node adapter, Rakshasa helper and libtorrent
Python environment as for the local comparison above, then run

```sh
ZT_BENCH_RSS=1 ZT_RUST_NATIVE_ONLY=1 ZTORRENT_NODE_ADDON="$PWD/native/dist/ztorrent.node" \
python3 benchmarks/native/run.py --engines rust-native node-rust rasterbar rasterbar-tuned node webtorrent rakshasa \
  --mib 512 --piece-kib 256 --runs 5 --json /tmp/transfer-rss.json
```

#### Session memory on Linux

[Process RSS samples](client-memory-linux.json) compare Z-Torrent Rust 0.2.0
from the Native 0.1.2 Linux x64 GNU archive with libtorrent-rasterbar 2.0.12
(Ubuntu 26.04, Python 3.14). Both use a session limit of 2,000 connections.
Each job has a unique name and one 16 KiB piece. After adding all jobs,
one simulated seed per torrent completes the TCP handshake, advertises
the piece and waits for interest without unchoking. The simulator runs in
a separate process and checks that all sockets remain established.

Each run starts a fresh process. Client order alternates across three
rounds. The site uses the median of three /proc/self/status VmRSS readings
per stage, including the Python runtime. These are snapshots after a
500 ms settling period. No payload transfer or peak tracking is involved.

Extract the native release into native/dist, install python3-libtorrent
and run from the repository root.

```sh
(ulimit -n 8192 && python3 benchmarks/native/client_memory.py) > /tmp/client-memory-linux.json
```

#### Initial peer buffer capacity

[Paired measurements](peer-control-buffers.json) compare two experiments
against d1692f21. The baseline reserved 2 KiB in each direction. Both
experiments start the outbound Vec at 256 bytes and retain its capacity
as it grows. The control experiment (`small`) also reserves 256 bytes on
read while choked with no uploads allowed and no pending requests. The
output experiment (`out`) keeps the original read path. Each experiment
has its own baseline samples.

With 1,000 one-piece torrents and 1,000 choked connections, the output
experiment reduced median process RSS from 40.19 to 38.50 MiB on Linux
and 47.52 to 45.88 MiB on macOS. The [session test](client_memory.py)
used three fresh processes per build, alternating order. On macOS we
sampled RSS with ps and checked socket errors instead of Linux TCP_INFO.
Linux used the default engine features on lab-cm (4 vCPUs), macOS used
the native WebRTC build on an M3 Pro. Compare builds within each series.
These measurements do not predict savings after peer buffers grow.

Median throughput and CPU for the output experiment, 256 MiB + 17 bytes,
256 KiB pieces, local TCP, one excluded warm-up per configuration.

| Host | Seeds | Pairs | Base MiB/s | Out MiB/s | Base CPU ms/MiB | Out CPU ms/MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Linux | 1 | 24 | 1396.6 | 1394.5 | 2.073 | 2.070 |
| Linux | 4 | 10 | 1523.2 | 1514.4 | 1.750 | 1.759 |
| Linux | 16 | 10 | 1353.2 | 1379.3 | 1.954 | 1.885 |
| macOS | 1 | 24 | 3575.6 | 3551.8 | 1.010 | 1.008 |
| macOS | 4 | 20 | 5642.0 | 5565.1 | 0.962 | 0.960 |
| macOS | 16 | 20 | 4726.0 | 4729.7 | 0.995 | 0.997 |

For one seed, [run.py](run.py) uses the same build at both ends and
counts combined CPU. For multiple seeds, [swarm.py](swarm.py) downloads
from persistent baseline seeds sharing one source file and counts only
receiver CPU. Each pair alternates receiver order and uses a fresh process
per transfer. Both runners verify SHA-256. Null fields were unmeasured.

The control experiment saved more idle RSS but single-seed throughput
on Linux declined in both series (1,414 to 1,385 MiB/s pooled). We kept
the output change alone. The six output comparisons have median paired
speed changes between −0.95% and +1.15%. All six 95% percentile bootstrap
intervals include zero (5,000 resamples of pairs per group). Small
regressions remain possible.

## Idle read-only seed libraries

Run from the repository root on a machine that allows loopback TCP connections.

```sh
for count in 1000 10000 50000; do
  ZT_SEED_COUNT=$count cargo test --locked --manifest-path crates/engine/Cargo.toml \
    --features sqlite,webrtc --test client stale_candidates_do_not_block_incoming_seeds \
    -- --nocapture || break
done
```

The test creates one 4 KiB file per v2 seed and supplies each with a local endpoint
that closes connections immediately. The session has 256 peer slots at these sizes.
After two seconds the test samples the process descriptor count where available,
then downloads and verifies 50 evenly spaced files, starting with the last seed.
Latency includes adding metainfo to the reader and reading the complete file
over a direct TCP connection. DHT, trackers, WebRTC signaling and uTP are disabled
for this test. Registration time includes generating the fixture files.

|  Seeds | Registration | Open descriptors before reads | Verified reads |     p95 |
| -----: | -----------: | ----------------------------: | -------------: | ------: |
|  1,000 |       1.20 s |                             9 |          50/50 | 3.28 ms |
| 10,000 |       4.58 s |                             9 |          50/50 | 1.08 ms |
| 50,000 |      38.77 s |                             9 |          50/50 | 8.43 ms |

One macOS arm64 debug run with concurrent build activity. Use the results to
check reachability and descriptor growth. Real file layouts, public discovery
and network latency require separate measurements.
