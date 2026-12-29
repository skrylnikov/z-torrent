# Rust architecture audit

The original audit below describes the engine before the persistence fix. Keep the existing crates and separate Cargo lockfiles.

**Follow-up.** Manual pause, resume and selection commands now persist the proposed settings before updating live state or publishing success events. The [SQLite regression test](../crates/engine/tests/client.rs) covers slot limits, retries and reopening. The [file-backed test](../tests/native/scheduler.py) checks event history after failed writes. The [engine CI job](../.github/workflows/ci.yml) now exercises both storage paths. Automatic seeding limits retain their existing stop-first behavior.

## Scope and evidence

This review covers the native Rust session, the Desktop and Server adapters, extension management and Rust CI. It follows control changes from callers to storage, and piece writes from verification to notification. It includes two SQLite failure probes in a temporary copy of the current engine. Other findings below are static observations and testable risks. The review does not cover the internals of every Wasm guest, the now-removed rqbit backend or platform-specific media drivers.

| Boundary | Ownership | Recommendation |
| --- | --- | --- |
| [Engine](../crates/engine/Cargo.toml) | Published Rust API, C ABI, native transfers, scheduling and session persistence | Keep one published crate. Separate transport adapters from state transitions inside it. |
| [App core](../crates/app-core/src/lib.rs) | Port forwarding and diagnostics shared by both apps | Add shared application configuration and shutdown orchestration here as needed. |
| [Extension manager](../crates/extension-manager/src/lib.rs) | Host processes, automation, packages and media | Keep host lifecycle here. Playback uses a separate token registry. |
| [Desktop](../apps/desktop/src/engine.rs) and [Server](../apps/server/src/main.rs) | UI commands and HTTP handlers | Retain separate presentation, path rules, authentication and port fallback policies. |
| [Extensions](../extensions/Cargo.toml) | Host, SDK and Wasm guests | Preserve independent target builds. The manager already consumes the SDK by path. |

## 1. High priority — failed writes can leave a running torrent

**Reproduced.** [Pause and resume](../crates/engine/src/session/native/commands.rs#L142) alter the active token, notify observers and may launch work before saving the options. A failed save returns early, skipping the final scheduling step. The [public Rust methods](../crates/engine/src/session/native/api.rs#L724) use the same command path as the native session ABI.

| Initial state | API result when SQLite rejects the update | Live state after the call | State after reopening |
| --- | --- | --- | --- |
| Running | pause returned an error | Paused | Running |
| Paused | resume returned an error | Running | Paused |

To reproduce, use the [client test sandbox](../crates/engine/tests/client.rs), build a SQLite client with a temporary state directory and seed a 16,385-byte file. For the resume case, pause successfully first. Open a second connection to the temporary session.db and install the following trigger.

```sql
CREATE TRIGGER audit_fail BEFORE UPDATE OF options ON jobs
BEGIN
    SELECT RAISE(FAIL, 'audit failure');
END;
```

Call pause or resume and inspect the returned error and status().paused. Drop the trigger, call close and reopen the same directory. Both probes produced SQLite error 1811. The probes observed active state, without measuring actual bytes sent. They ran outside the repository.

**Recommended contract.** A rejected manual transition leaves the previous state intact and emits no success event. Compute proposed durable options under the existing mutation serialization, release the progress guard, persist and then apply the transition and notify. Keep the commit path free of cancellation points between persistence and publication. Never put disk I/O under the progress lock. A cancelled token cannot be restored by copying its handle. Define separate behavior for a successful save followed by failure to schedule another job.

[Selection changes](../crates/engine/src/session/native/commands.rs#L198) also wake workers and emit events before saving. Test their failure path separately, including a selection that would fire done. [Labels](../crates/engine/src/session/native/api.rs#L505) already attempt rollback. Test both file and SQLite backends, queued jobs, retry, event order and reopen. Keep automatic seed limits fail-safe if persistence fails.

## 2. High priority — independent operations share long critical sections

**Adding a torrent.** [Native::add](../crates/engine/src/session/native/registry.rs) serializes additions within a session. It takes the mutation lock to check active hashes and paths after any removal finishes, then releases it during file opening and verification. The blocking scan owns the addition guard so cancellation cannot expose its paths to a second add. Registration takes the mutation lock again and uses the current slot policy. Shutdown takes the locks in the same order.

The [pending scan test](../crates/engine/tests/client.rs) occupies the blocking worker, pauses and removes another torrent, cancels the add and checks that the worker retains its reservation. It then retries, checks duplicate identity and rejects a different hash targeting the same file. Concurrent scans would require per-hash and per-path reservations.

**SQLite checkpoints.** [Statistics](../crates/engine/src/session/native/database.rs) now use an in-memory lock for archived totals and rate history. Readers combine them with live counters under the registry lock. Removal updates archived totals only after commit and before releasing the registry. The [regression test](../crates/engine/src/session/native/api.rs) holds an in-flight write open and requires statistics to finish before the snapshot can proceed.

The connection still serializes [snapshot preparation](../crates/engine/src/session/native/resume.rs#L85) and other database writes. Removal can still hold the registry while waiting for the connection. Moving preparation outside the transaction requires handling concurrent removal, hash reuse and restoring dirty flags on failure.

**Extensions.** [Server](../apps/server/src/media.rs) and [Desktop](../apps/desktop/src/engine.rs) now resolve playback and artwork tokens through a shared [player](../crates/extension-manager/src/manager/media.rs). The read lock covers lookup and cancellation subscription only. Revoking a grant closes its cancellation channel. Shutdown clears all grants. A [server test](../apps/server/src/tests.rs) holds the manager mutex while reading a byte range, requesting artwork and checking shutdown revocation.

Other manager operations can still wait behind [downloads](../crates/extension-manager/src/manager/assets.rs) and [package inspection](../crates/extension-manager/src/manager/packages.rs). Before moving preparation outside the manager lock, account for cancellation and concurrent uninstall. Recheck package identity before committing and keep requests to each host pipe ordered.

## 3. Medium priority — lifecycle and read costs

- [Desktop](../apps/desktop/src/engine.rs) and [Server](../apps/server/src/main.rs) call [Client::shutdown](../crates/engine/src/session/native/api.rs) even when other owners retain the client. Shutdown rejects new mutations, drains pending writes and checkpoints state. Successful calls are idempotent. A failed checkpoint can be retried on the closed client. Server propagates the error and Desktop logs it. Dropping the last handle alone cancels activity without a checkpoint.
- [Desktop](../apps/desktop/src/engine.rs) and [Server](../apps/server/src/torrents/queue.rs) share [Client::queue_snapshot](../crates/engine/src/session/native/api.rs). It captures the current jobs under the registry lock and reads each job after releasing it. Desktop sorts by descending session ID. Server serializes typed rows directly. See the [queue benchmark](../benchmarks/native/README.md#queue-snapshots) for costs and limitations.
- [Download slot configuration](../crates/extension-manager/src/lib.rs#L9) belongs to application startup. Both apps call the extension manager to read an environment variable that controls the engine. Move parsing to app-core when consolidating shared client options. Keep application-specific settings validation separate.

## 4. Module layout and test coverage

| Current location | Implemented split | Invariant |
| --- | --- | --- |
| [session.rs](../crates/engine/src/session.rs) | C buffers, callbacks and exports live in [ffi.rs](../crates/engine/src/session/ffi.rs). Commands and configuration have separate modules. | Identical symbols, error codes, buffer ownership and cancellation. |
| [native/peer.rs](../crates/engine/src/session/native/peer.rs) | Handshake, metadata exchange and the block pipeline live under [peer/](../crates/engine/src/session/native/peer/). The exchange loop retains buffer ownership. | No extra copies, channels, tasks or dynamic dispatch per block. |
| [extension manager](../crates/extension-manager/src/manager.rs) | Assets, packages, installed state and host lifecycle have separate modules. [The queue](../crates/extension-manager/src/bridge/queue.rs) handles bridge actions and pending magnets. | Keep one writer for installed state and one ordered channel per host. |

The [shared CI check](../scripts/check-rust.sh) runs formatting and Clippy on default features. The [Desktop matrix](../.github/workflows/desktop-x64.yml#L50) runs engine tests with default features. Neither selects the [bench-only peer tests](../crates/engine/src/session/native/peer/pipeline/tests.rs). Add a dedicated engine job with the following command and run the [native scheduler scenarios](../tests/native/scheduler.py) against a built native library. Verify the [native packaging toolchain](../.github/workflows/native-packages.yml#L89) separately from the [workspace toolchain](../rust-toolchain.toml) before changing version policy.

```sh
cargo test --locked --manifest-path crates/engine/Cargo.toml --features bench,sqlite
```

## Delivery order and performance checks

1. Land regression tests and the persistence fix together. Cover disabled and enabled queue limits. Add the missing feature combination to CI.
2. Measure command and list latency during scans and checkpoints. Isolate media lookup from extension installation. Change one concurrency boundary per review.
3. Consolidate common application startup and shutdown. Split files separately from behavior changes so each move can be reviewed and reverted independently.
4. For changes touching transfer code, repeat the [Linux and macOS comparisons](../benchmarks/native/README.md#linux-have-comparison) on the same host and compiler, with alternating build order, 1, 4 and 16 seeds, CPU per MiB and payload verification. Include a mixed swarm with incomplete peers and duplicate requests. The existing full-seed measurements do not establish how mixed swarms behave. Avoid a global actor rewrite or a new crate per subsystem without evidence that it solves a measured problem.
