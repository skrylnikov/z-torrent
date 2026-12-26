"""Compare verified playback from JS, native and libtorrent in netem.sh namespaces."""
import argparse
import base64
from contextlib import ExitStack, contextmanager
import hashlib
import json
import math
import os
from pathlib import Path
import tempfile
from threading import Event, Thread
import time

PIECE = 256 << 10
RATES = [6, 2, 9, 4, 1, 8, 3, 10, 5, 7]
PROFILES = {
    "hd": (8, RATES),
    "uhd": (40, RATES * 2),
    "remux": (80, RATES * 2),
    "deficit": (20, [1, 2, 3, 4, 5]),
    "churn": (20, RATES),
    "seek": (20, RATES),
    "partial": (20, RATES * 2),
    "loss": (20, RATES),
}


def piece_bytes(index):
    return hashlib.shake_128(index.to_bytes(8, "big")).digest(PIECE)


def fixture(root, count, partial):
    # Unique deterministic pieces expose stale data after a seek.
    hashes = bytearray()
    with ExitStack() as stack:
        files = []
        for part in range(2 if partial else 1):
            folder = root / str(part)
            folder.mkdir()
            files.append(stack.enter_context((folder / "video").open("wb")))
        for i in range(count):
            data = piece_bytes(i)
            file = files[i % len(files)]
            file.seek(i * PIECE)
            file.write(data)
            hashes.extend(hashlib.sha1(data).digest())
        for file in files:
            file.truncate(count * PIECE)
    return (b"d4:infod6:lengthi%de4:name5:video12:piece lengthi%de6:pieces%d:"
            % (count * PIECE, PIECE, len(hashes))) + hashes + b"ee"


@contextmanager
def receiver(client, folder, port, meta, rate, rebuffer_ms):
    from wan import LOCAL, LOOPBACK, Session

    if client == "node":
        from rotation_clients import node_receiver
        with node_receiver(folder, meta, port=port, host=LOOPBACK, playbackBps=rate) as exchange:
            def read(i, seek, refresh):
                return base64.b64decode(exchange([i, seek]))
            yield read
        return

    if client == "native":
        options = dict(LOCAL, listen=f"{LOOPBACK}:{port}", playback_bps=rate)
        if rebuffer_ms:
            options["rebuffer_ms"] = rebuffer_ms
        with Session(folder, **options) as s:
            tid = s.call("add", meta)["id"]

            def read(i, seek, refresh):
                return s.call("read", id=tid, file=0, offset=i * PIECE, length=PIECE,
                              timeout_ms=45000)

            yield read
        return

    import libtorrent as lt
    session = lt.session(dict(
        listen_interfaces=f"{LOOPBACK}:{port}", enable_dht=False, enable_lsd=False,
        enable_upnp=False, enable_natpmp=False, enable_incoming_utp=False,
        enable_outgoing_utp=False, listen_system_port_fallback=False,
        max_retry_port_bind=0, connections_limit=48,
    ))
    params = lt.load_torrent_buffer(meta)
    params.save_path = str(folder)
    params.flags &= ~(lt.torrent_flags.paused | lt.torrent_flags.auto_managed)
    params.flags |= lt.torrent_flags.disable_pex
    handle = session.add_torrent(params)
    end = time.monotonic() + 10
    while session.listen_port() != port or handle.status().state != lt.torrent_status.downloading:
        if time.monotonic() > end:
            raise TimeoutError("libtorrent startup")
        time.sleep(0.01)

    frontier = 0

    def read(i, seek, refresh):
        nonlocal frontier
        if seek:
            handle.clear_piece_deadlines()
        if seek or refresh:
            frontier = i + 1
        # Both schedulers see one minute ahead. Refresh deadlines after stalls.
        handle.set_piece_deadline(i, 0, lt.deadline_flags_t.alert_when_available)
        stop = min(params.ti.num_pieces(), i + 1 + math.ceil(60 * rate / PIECE))
        for j in range(max(i + 1, frontier), stop):
            handle.set_piece_deadline(j, round((j - i) * PIECE * 1000 / rate))
        frontier = stop
        until = time.monotonic() + 45
        while time.monotonic() < until:
            session.wait_for_alert(100)
            for alert in session.pop_alerts():
                if isinstance(alert, lt.read_piece_alert) and alert.piece == i:
                    if not alert.buffer:
                        raise RuntimeError(alert.message())
                    return bytes(alert.buffer)
                if isinstance(alert, lt.torrent_error_alert):
                    raise RuntimeError(alert.message())
        raise TimeoutError(f"libtorrent piece {i}")

    try:
        yield read
    finally:
        session.remove_torrent(handle)


def traffic(traces, played):
    # Union of byte intervals across all seeds, including overlapping requests.
    end = unique = consumed = 0
    for offset, size in sorted(block for trace in traces for block in trace):
        fresh = max(0, offset + size - max(offset, end))
        unique += fresh
        if offset // PIECE in played:
            consumed += fresh
        end = max(end, offset + size)
    if consumed != len(played) * PIECE:
        raise ValueError("incomplete upload trace")
    sent = [sum(size for _, size in trace) for trace in traces]
    return dict(seed_bytes=sent, played_bytes=consumed, ahead_bytes=unique - consumed,
                duplicate_bytes=sum(sent) - unique)


def play(read, rate, count, seconds, seek, start, played=None):
    pieces = math.ceil(seconds * rate / PIECE)
    starts = [0]
    if seek:
        starts += [int(count * ratio) for ratio in (0.65, 0.2, 0.8)]
    stalls, starts_ms = [], []
    verified = 0
    for segment, offset in enumerate(starts):
        begin = time.monotonic() if segment else start
        due = None
        refresh = False
        length = (segment + 1) * pieces // len(starts) - segment * pieces // len(starts)
        for i in range(offset, offset + length):
            data = read(i, i == offset, refresh)
            ready = time.monotonic()
            if data != piece_bytes(i):
                raise ValueError(f"incorrect data at piece {i}")
            verified += len(data)
            if played is not None:
                played.add(i)
            refresh = due is None or ready - due > 0.1
            if due is None:
                starts_ms.append((ready - begin) * 1000)
            elif ready > due:
                stalls.append((ready - due) * 1000)
            else:
                time.sleep(max(0, due - time.monotonic()))
            due = max(ready, due or 0) + PIECE / rate
        time.sleep(max(0, due - time.monotonic()))
    return dict(start_ms=starts_ms[0], seeks_ms=starts_ms[1:], stalls=len(stalls),
                pauses_ms=stalls, stalled_ms=sum(stalls), waiting_ms=sum(stalls) + sum(starts_ms),
                verified_bytes=verified, media_seconds=verified / rate)


def trial(root, args, client, meta, count, rate, caps):
    from wan import LOCAL, LOOPBACK, Session

    with ExitStack() as stack:
        jobs = []
        for n, cap in enumerate(caps):
            folder = root / str(n % 2 if args.profile == "partial" else 0)
            session = stack.enter_context(Session(folder, **LOCAL, workers=1, upload_bps=cap * 125000))
            tid = session.call("add", meta, overwrite=True, only_files=[], timeout_ms=120000)["id"]
            if args.trace and not jobs and "upload_trace" not in session.call("status", id=tid):
                raise RuntimeError("--trace requires a native build with --features bench")
            jobs.append((session, tid))
        target = root / client
        target.mkdir()
        read = stack.enter_context(receiver(client, target, args.port, meta, rate, args.rebuffer_ms))
        addr = f"{LOOPBACK}:{args.port}"
        start = time.monotonic()
        for session, tid in jobs:
            session.call("add_peer", id=tid, addr=addr)
        events = []
        errors = []
        if args.profile == "churn":
            stop = Event()

            def cycle():
                while not stop.wait(10):
                    active = len(events) % 2
                    for s, job in jobs[::2]:
                        s.call("add_peer" if active else "remove_peer", id=job, addr=addr)
                    events.append(dict(seconds=time.monotonic() - start, reconnect=bool(active)))

            def churn():
                try:
                    cycle()
                except Exception as error:
                    errors.append(error)

            worker = Thread(target=churn)
            worker.start()
            stack.callback(worker.join)
            stack.callback(stop.set)
        played = set()
        row = play(read, rate, count, args.seconds, args.profile == "seek", start, played)
        if args.profile == "churn":
            stop.set()
            worker.join()
            if errors:
                raise errors[0]
        status = [s.call("status", id=job) for s, job in jobs]
        row.update(client=client, events=events)
        if client == "native":
            row["rebuffer_ms"] = args.rebuffer_ms
        if args.trace:
            row.update(traffic([info["upload_trace"] for info in status], played))
        else:
            row["seed_bytes"] = [info["stats"]["uploaded_bytes"] for info in status]
        return row


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--loopback", action="store_true", required=True)
    parser.add_argument("--port", type=int, required=True)
    parser.add_argument("--profile", choices=PROFILES, required=True)
    parser.add_argument("--seconds", type=int, default=120)
    parser.add_argument("--rebuffer-ms", type=int, default=0, help="native refill wait budget")
    parser.add_argument("--reverse", action="store_true")
    parser.add_argument("--client", choices=["native", "node", "rasterbar"])
    parser.add_argument("--trace", action="store_true", help="count overlapping uploads (bench build)")
    parser.add_argument("--json", type=Path, required=True)
    args = parser.parse_args()
    if not 0 <= args.rebuffer_ms < 45000:
        parser.error("rebuffer budget must be shorter than the read timeout")
    if not 4 <= args.seconds <= 180 or os.environ.get("ZT_DISTINCT_IPS") != "1":
        parser.error("run netem.sh with --player and 4–180 seconds")
    version = None
    if args.client in (None, "rasterbar"):
        import libtorrent as lt
        version = lt.__version__
    if args.trace:
        os.environ["ZT_TRACE_UPLOADS"] = "1"
    mbps, caps = PROFILES[args.profile]
    rate = mbps * 125000
    count = math.ceil((args.seconds + 60) * rate / PIECE)
    if args.profile == "seek":
        count *= 2
    result = dict(profile=args.profile, mbps=mbps, netem=os.environ["ZT_NETEM"],
                  caps=caps, piece_bytes=PIECE, file_bytes=count * PIECE,
                  libtorrent=version, samples=[])
    with tempfile.TemporaryDirectory(dir=args.json.parent) as tmp:
        root = Path(tmp)
        meta = fixture(root, count, args.profile == "partial")
        order = [args.client] if args.client else ["native", "rasterbar"]
        if args.reverse:
            order.reverse()
        for client in order:
            row = trial(root, args, client, meta, count, rate, caps)
            result["samples"].append(row)
            args.json.write_text(json.dumps(result, indent=2) + "\n")
            print(args.profile, client, row["waiting_ms"], row["stalls"], flush=True)


if __name__ == "__main__":
    main()
