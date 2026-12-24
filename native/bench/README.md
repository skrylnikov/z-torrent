# Native transfer benchmarks

See the [follow-up measurements](diagnostics.md) for seed verification costs and the effect of Rasterbar's scheduling and send buffer settings.

## Release comparison

The [landing page](../../site/README.md) plots the following runs, including ranges and the sum of seed preparation and transfer times. The numbers below are **medians**, with each configuration running at both ends. Higher MiB/s and lower combined CPU ms/MiB are better.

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
python3 native/bench/release.py --tmpfs /dev/shm --mib 2048 --runs 7 --json ram-2048.json --checkpoint rounds.json
python3 native/bench/release.py --tmpfs /dev/shm --mib 512 --runs 7 --json ram-512.json
```

The runner checks the actual filesystem and free space for both payload copies plus 16 MiB. It checks available RAM including the cgroup v2 limit when exposed, leaving a minimum of 1 GiB for other allocations. These checks are estimates. Allow extra room for other workloads. It aborts on a change to the system-wide Linux swap-out counter. Each measured sample records `block_in` and `block_out` from the child processes using `getrusage`. These counts cover peer startup through shutdown, including executable and dependency reads. They exclude the parent process, which generates the fixture, checks SHA-256 and writes the report.

The optional `--checkpoint` file is atomically replaced after each complete measured round. Its `completed_rounds` and `requested_rounds` distinguish an interrupted series from a full run. Use a separate output path for the final report.

### Repeat with the released packages

Install [Rakshasa and the Rasterbar Python bindings](#reproduce), Node 26.15.1 and Python 3.13. Set `RAK_PREFIX` to the Rakshasa installation and `INTEROP_PYTHON` to the Python interpreter with libtorrent installed. Use a disk-backed temporary directory with space for two copies of the payload and the npm install. From the repository root run

```sh
make -C native dist/rakshasa
python3 native/bench/release.py --mib 512 --runs 7 --json /tmp/release-512.json
```

The [release runner](release.py) installs the pinned clients from npm in a temporary project and stages the packaged libraries beside the C ABI host. Transitive dependency versions can change. To match the Mac order, append `--engines rust-native node-rust rakshasa rasterbar rasterbar-tuned node webtorrent`. On Linux, Rakshasa was built from tag `v0.16.31` with `autoreconf -fi`, `./configure --disable-static CXXFLAGS=-O3` and the default assertions. The [adapter](rakshasa.cpp) cancels the progress timer after timing so the scheduler can shut down cleanly.

## Node binding and client overhead

Build the [native prerequisites](../README.md#build) and use Python 3.11+ from the repository root.

```sh
pnpm exec turbo build --filter=@z-torrent/node
make -C native node
python3 native/bench/binding.py --mib 8 64 --runs 9 --json /tmp/binding.json
```

The [polling baseline](binding-local.json), [event-driven results](binding-events.json) and [native entry comparison](binding-light.json) use a fresh process per peer, one TCP loopback connection and a fixed Rust peer. The C host (`direct`) loads the same native library as Node's `NativeSession` (`addon`). Both call `add` and `wait`. The `createClient` cases wait for `done`. The current runner loads `rust`, `rust-probe` and `addon` through the native entry point. The `rust-full` control and `js` use the main entry point, as did all Node cases in the first two runs. A separate `rust-probe` download also issues `wait` after `ready` to measure the notification delay. Probe results are excluded from the main comparison.

Each size uses one random v1 file with a 17-byte tail and 256 KiB pieces. One warm-up round precedes measured rounds with rotating order. All transfers are checked with SHA-256 after shutdown. Both throughput figures use the receiver's time from add to completion, including connection setup. Upload tests always use the C host as receiver. The direct pair supplies both baseline rows. CPU includes all process threads during the transfer. Peak RSS includes runtime startup and seed preparation. Each column reports the median. These short file-backed runs measure application completion latency with a warm filesystem cache.

## File-backed receiver storage

The [storage runner](storage.py) uses a separate benchmark build. Production sessions still use positional writes. Run from the repository root with the [native prerequisites](../README.md#build) installed.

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

The [experimental writer](../rust/src/session/native/mapped.rs) only handles new single-file outputs. Resumed files use ordinary writes. The reserved, mapped and window modes serialize writes behind the same mutex. Every mode verifies each piece in the original buffer before writing. Mapped modes copy verified bytes into mapped pages. This tests the storage path only.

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

The [selector](../rust/src/session/native/prehash.rs) tests whether the receiver can choose between ordinary verification and `prehash` while a download is in progress. Both paths verify every piece, use ordinary positional writes, and publish each verified piece separately. All tests below used one loopback TCP peer on an M3 Pro, fresh files with a 17-byte tail, 256 KiB pieces and an independent SHA-256 check. The tables show medians. Speed is MiB/s and CPU is receiver process time in ms/MiB through the last verified write.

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
- `writer` verifies the same batch and moves its buffers to a [dedicated thread](../rust/src/session/native/writer.rs) for the torrent. Its FIFO holds two waiting jobs in addition to the active one. Each verifier waits for its buffers or an error before completing the job. The thread writes in submission order, which can differ from file-offset order. It never waits for a missing piece.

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

The [native receiver](../rust/src/session/native/peer.rs) now groups completed pieces while download budget is available. If the next block must wait, the receiver starts verification and file writes before sleeping. Existing per-piece hashes, the 1 ms collection target and the rate limiter settings are unchanged.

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
ZT_RUST_NATIVE_ONLY=1 python3 native/bench/run.py --engines rust-native \
  --download-mbps 1000 --mib 2048 --piece-kib 256 --runs 2
```

## Native session rate limiter

[Raw samples](limiter-m3-pro.json) compare the previous Rust limiter with the [shared schedule](../rust/src/session/native/limit.rs) on the M3 Pro. Both ends used the same standalone build on a single loopback TCP connection. Only one direction was limited per run. Each pair transferred the same random file for that rate, with 256 KiB v1 pieces and a 17-byte tail. We alternated build order for four measured rounds after a warmup. All 60 transfers passed SHA-256 verification.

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
    ZT_RUST_NATIVE_ONLY=1 python3 native/bench/run.py --engines rust-native \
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
  ZT_RUST_NATIVE_ONLY=1 python3 native/bench/run.py --engines rust-native rakshasa \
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

Rust [charges each received block](../rust/src/session/native/peer.rs) against a [session deadline](../rust/src/session/native/limit.rs). At 1,000 Mbit/s a 16 KiB block corresponds to 131 microseconds. The original scheduler reset a past deadline to the current time, discarding credit for late wakeups. The observed ceiling was consistent with two blocks per millisecond. The commands below run the same cases with the installed build.

```sh
for rate in 100 500 1000; do
  ZT_RUST_NATIVE_ONLY=1 python3 native/bench/run.py --engines rust-native rakshasa \
    --download-mbps "$rate" --mib 32 --piece-kib 256 --runs 2 --json "/tmp/cap-$rate.json"
done
ZT_RUST_NATIVE_ONLY=1 python3 native/bench/run.py --engines rust-native rakshasa \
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
ZT_RUST_NATIVE_ONLY=1 python3 native/bench/run.py --engines rust-native rakshasa --mib 2048 --piece-kib 256 --runs 6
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
ZT_RUST_NATIVE_ONLY=1 python3 native/bench/run.py --engines rust-native rakshasa rasterbar rasterbar-tuned node webtorrent --mib 2048 --piece-kib 256 --runs 6
```

## Native session engine

The [native session](../SESSION.md) and the compatibility engine ran through the same C API and [Python adapter](managed.py). Both downloaded to fresh files and verified an existing file before seeding. Each engine exchanged data with another instance of itself over a single TCP connection on an M3 Pro. Discovery was disabled. [Raw samples](native-session-m3-pro-2048.json) cover five rotating rounds after one warmup, with the same random 2 GiB plus 17 bytes and 256 KiB pieces. All 24 transfers passed a separate SHA-256 check.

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
python3 native/bench/run.py --engines rust-native rust-session rust-prepared rust --mib 2048 --piece-kib 256 --runs 5
```

## Managed Rust sessions

This earlier run uses the librqbit compatibility engine for the session row. [Raw samples](sessions-m3-pro-2048.json) compare each engine against itself on the M3 Pro. A single loopback TCP connection transferred the same random 2 GiB plus 17 bytes with 256 KiB pieces. Each pair had one warmup and three measured runs in rotating order. All 12 outputs passed SHA-256 verification.

| Rust mode | Median MiB/s | Range MiB/s | Total CPU ms/MiB | Seed preparation, seconds |
| --- | ---: | ---: | ---: | ---: |
| [Session](../SESSION.md) | 576 | 569–577 | 3.704 | 0.842 |
| Direct | 2,987 | 2,874–2,998 | 1.232 | Included |
| Direct with prepared seed | 4,259 | 4,171–4,508 | 0.810 | 0.407 |

The session run uses an explicit peer with DHT and trackers disabled. The timer includes adding the torrent on the receiver, opening its files and waiting for completion. Direct receivers map the output before timing. Preparation, process startup, session startup and shutdown are outside transfer and CPU measurements. Direct mode with an ordinary seed checks its input during transfer. The session engine uses its own file I/O, scheduling and verification. These results measure the combined cost of those differences on a single connection.

```sh
make -C native rust
python3 native/bench/run.py --engines rust-session rust-prepared rust --mib 2048 --piece-kib 256 --runs 3
```

## Adaptive download verification

[Raw samples and worker counts](rust-adaptive-m3-pro.json) on the M3 Pro compare the saved three-worker Rust receiver (`fixed`) with the [adaptive receiver](../README.md#rust-download-verification). Each comparison used a shared random v1 payload with a 17-byte tail, 256 KiB pieces, a file-backed receiver, one warmup, alternating order and five measured runs per receiver. Columns show medians. CPU measures just the receiving process in ms per MiB. All 39 transfers including the variable-rate tests and warmups passed SHA-256 verification.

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
ZT_BENCH_UPLOAD_MIB=12 python3 native/bench/run.py --seed node --engines rust --mib 24 --piece-kib 256 --runs 5
ZT_BENCH_UPLOAD_MIB=120 python3 native/bench/run.py --seed node --engines rust --mib 128 --piece-kib 256 --runs 5
ZT_BENCH_UPLOAD_MIB=32,0,32,0 python3 native/bench/run.py --seed node --engines rust --mib 256 --piece-kib 256 --runs 2
python3 native/bench/run.py --seed rust-prepared --engines rust --mib 2048 --piece-kib 256 --runs 5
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

With the same prepared seed implementation, the [updated receiver](../rust/src/wire.rs) delivered 3.17 times the throughput at 5.6% higher pair CPU time per MiB. Average CPU usage during the transfer rose from 1.19 to 3.97 cores across both processes. For ordinary Rust the speedup was 2.19 times with 4.7% higher CPU per MiB. The ordinary seed still spends about 235 ms verifying the input inside the timer.

The prepared seed holds a private 2 GiB copy and took 395 ms to load and verify for the updated receiver. Rakshasa spent 866 ms preparing its seed. Columns with setup include those costs per sample. All columns show medians. Startup and durable disk flushes are excluded. Results apply to this loopback workload. See the [worker count and direct read experiments](diagnostics.md#rust-receiver-experiments) for the selection of three workers and buffered reads.

To compare the current builds after [installing dependencies](#reproduce), run the following from the project root.

```sh
make -C native rust dist/rakshasa dist/libztorrent_rust_bench.dylib
ZT_BENCH_SCAN=1 python3 native/bench/run.py --engines rust rust-prepared rakshasa --mib 2048 --piece-kib 256 --runs 5 --json /tmp/downloads.json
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

`rust-prepared` uses [the reusable Rust seed](../README.md#reusing-a-rust-seed) with a standard file-backed receiver. The snapshot takes a payload-sized allocation and a median 405 ms to load and verify. Including preparation for each sample gives 1,223.4 MiB/s and 1.247 CPU ms/MiB. For one transfer the ordinary call wins. Using the median times, the snapshot would save wall time from about the third sequential transfer. Each benchmark process prepares a fresh snapshot, so this crossover is an estimate.

In the separate [512 MiB memory comparison](rust-m3-pro-ram-512.json) the old and new Rust pairs reached 928.1 and 1,597.6 MiB/s with preloaded data, including the seed check. The Node.js TCP control with receiver-side piece verification reached 1,631.2 MiB/s. Its sender skips the initial piece check and BitTorrent messaging. Pair CPU was 1.353, 1.049 and 0.850 ms/MiB respectively.

To run the current modes on macOS, use the commands below. The storage report includes the snapshot preparation in the `+setup` columns. The `base` labels identify the saved pre-change library used for this comparison.

```sh
make -C native dist/libztorrent_rust_bench.dylib
python3 native/bench/diagnose.py --storage --mib 2048 --piece-kib 256 --runs 5
ZT_BENCH_SCAN=1 python3 native/bench/run.py --engines rust-ram tcp-sha1 --mib 512 --piece-kib 256 --runs 5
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
ZT_BENCH_SCAN=1 python3 native/bench/run.py \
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
python3 native/bench/diagnose.py --storage --mib 2048 --piece-kib 256 --runs 3 --json /tmp/zt-storage.json
```

| Rust seed | Rust receiver | Median MiB/s | Seed verification, s | Transfer including verification, s | Pair CPU ms/MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| File | File | 199.6 | 4.82 | 10.26 | 2.304 |
| Preloaded | File | 494.3 | 1.24 | 4.14 | 2.395 |
| File | RAM | 193.8 | 6.53 | 10.57 | 2.066 |

Preloading the seed made the timed transfer 2.48 times as fast. The preload itself is outside the timer. Moving only the receiver to RAM did not improve median throughput. The [seed](../rust/src/wire.rs) reads the entire input once to verify it and again to answer requests. Accessing the file mapping during both passes was expensive under these conditions. The measurements do not separate storage latency, page faults and other scheduling delays. The file-to-file baseline varied between sessions (139.2 MiB/s in the six-client test and 199.6 MiB/s here). Compare the three rows within this run. Blood follows a similar seed verification sequence, but this test only isolates the Rust endpoints.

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
python3 native/bench/run.py --seed node --engines node node-stream --mib 2048 --piece-kib 256 --runs 5 --json /tmp/zt-stream.json
```

The `node-stream` receiver starts deselected and calls `selectStreamPieces` for the whole file before connecting. It exercises the streaming request order with the same storage and verification as `node`. Both modes measure time to complete the download. Playback, decoding and reading the downloaded file from an application are outside the timer.

The optional `node-fragmented` receiver splits incoming buffers into chunks of at most 1 KiB before passing them to the wire parser. This isolates repeated frame assembly while retaining the TCP transfer, piece checks and file writes. The split happens inside the receiver process and does not change the network MTU.

```sh
python3 native/bench/run.py --seed node --engines node-fragmented --mib 2048 --piece-kib 256 --runs 3
```

The [wire protocol](../../packages/protocol/src/index.ts) indexes pending outbound requests by piece, checking block offset and length inside that piece. The public request array still supports cancellation and reordering. The parser also joins split frames without copying subsequent complete messages from the same socket read. These changes apply to the shared Node.js and browser protocol.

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

The [wire parser](../../packages/protocol/src/index.ts) now appends fragments to a reusable buffer for the current frame. The first allocation can hold a standard block and its header. Larger frames grow with the data received. Any complete frames after a split message still reference the socket input.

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
python3 native/bench/run.py --engines node webtorrent --mib 256 --runs 5
python3 native/bench/run.py --seed webtorrent --engines node --mib 64 --runs 3
python3 native/bench/run.py --receiver webtorrent --engines node --mib 64 --runs 3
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

Build the [native libraries](../README.md) and workspace clients first. The harness uses Python 3.11+ and a C++20 compiler. The two libtorrent projects require separate adapters.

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
python3 native/bench/run.py --engines rust blood node --mib 64 --runs 5 --json /tmp/zt.json
python3 native/bench/run.py --seed rust --engines blood node rasterbar rakshasa --mib 256
python3 native/bench/run.py --receiver rust --engines blood node rasterbar rakshasa --mib 256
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
