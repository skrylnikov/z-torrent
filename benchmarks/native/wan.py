"""Measure upload from this host to an SSH-accessible native receiver."""
import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, contextmanager
import hashlib
import ipaddress
import json
import os
import re
from pathlib import Path
import select
import shlex
import socket
import statistics
import subprocess
import sys
import tempfile
import time

os.environ["ZT_RUST_NATIVE_ONLY"] = "1"
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "bindings/python"))
from session import Session

LOCAL = dict(engine="native", listen="127.0.0.1:0", ipv4_only=True, dht=False,
             trackers=False, local_discovery=False, ut_pex=False, upnp=False,
             nat_pmp=False, utp=False, webrtc=False, web_seeds=False)
TIMEOUT = 180
LOOPBACK = "127.0.0.1"


@contextmanager
def connection(port, direct_ip):
    if direct_ip:
        with socket.create_server((direct_ip, port), backlog=1) as listener:
            listener.settimeout(20)
            start = time.monotonic()
            print("listening", flush=True)
            with listener.accept()[0] as conn:
                conn.settimeout(TIMEOUT)
                yield conn, start
    else:
        start = time.monotonic()
        with socket.create_connection((LOOPBACK, port), timeout=TIMEOUT) as conn:
            yield conn, start


def raw_receive(path, port, size, direct_ip):
    with path.open("wb") as target, connection(port, direct_ip) as (conn, start):
        left = size
        while left:
            block = conn.recv(min(left, 256 * 1024))
            if not block:
                raise EOFError("short TCP transfer")
            if left == size:
                first = time.monotonic()
            target.write(block)
            left -= len(block)
    return dict(seconds=time.monotonic() - start, first_ms=(first - start) * 1000)


def swarm_progress(client, tid, start):
    """Sample received payload, including any duplicates, away from startup and the tail."""
    marks = []
    for percent in (10, 80):
        while True:
            stats = client.call("status", id=tid)["stats"]
            elapsed = time.monotonic() - start
            if stats["received_bytes"] * 100 >= stats["total_bytes"] * percent:
                marks.append(dict(seconds=elapsed, received=stats["received_bytes"],
                                  verified=stats["progress_bytes"], peers=stats["num_peers"]))
                break
            if elapsed >= TIMEOUT or stats["finished"]:
                return {}
            time.sleep(0.025)
    a, b = marks
    duration = b["seconds"] - a["seconds"]
    if duration < 0.1:
        return {}
    return dict(checkpoints=marks, middle_mbps=(b["received"] - a["received"]) * 8e-6 / duration)


def playback(client, tid, start, rate, seek_offset):
    def wait():
        stats = client.call("wait", id=tid, timeout_ms=TIMEOUT * 1000)["stats"]
        return time.monotonic() - start, stats["received_bytes"]

    # One verified chunk in the player. Fetch the next while this one plays.
    stalls = []

    def segment(offset, seconds):
        remaining = rate * seconds
        due = None
        begin = time.monotonic()
        while remaining:
            length = min(256 << 10, remaining)
            data = client.call("read", id=tid, file=0, offset=offset, length=length,
                               timeout_ms=TIMEOUT * 1000)
            ready = time.monotonic()
            if len(data) != length:
                raise EOFError("short playback read")
            if due is None:
                first = ready
            elif ready > due:
                stalls.append((ready - due) * 1000)
            else:
                time.sleep(due - ready)
            due = max(ready, due or 0) + length / rate
            offset += length
            remaining -= length
        time.sleep(max(0, due - time.monotonic()))
        return first, first - begin

    with ThreadPoolExecutor(1) as pool:
        completion = pool.submit(wait)
        first, _ = segment(0, 1)
        _, seek = segment(seek_offset, 2)
        duration, received = completion.result()
    return dict(seconds=duration, received_bytes=received, first_ms=(first - start) * 1000,
                seek_ms=seek * 1000, seek_offset=seek_offset, stalls=len(stalls),
                stall_ms=sum(stalls), pauses_ms=stalls)


def torrent_receive(path, port, meta, direct_ip, seek_offset, sample_swarm, rate, deadlines):
    config = LOCAL | {"listen": f"{direct_ip}:{port}"} if direct_ip else LOCAL
    if rate and deadlines:
        config = config | {"playback_bps": rate}
    elif rate:
        config = config | {"read_ahead_bytes": 16 << 20}
    with Session(path.parent, **config) as client:
        start = time.monotonic()
        tid = client.call("add", meta, peers=[] if direct_ip else [f"{LOOPBACK}:{port}"])["id"]
        if direct_ip:
            start = time.monotonic()
            print("listening", flush=True)
        if rate:
            return playback(client, tid, start, rate, seek_offset)
        client.call("read", id=tid, file=0, offset=0, length=1, timeout_ms=TIMEOUT * 1000)
        first = time.monotonic()
        initial = client.call("status", id=tid)["stats"]["progress_bytes"]
        checkpoint = time.monotonic()
        peers = client.call("peers", id=tid)["peers"]
        window = next((p["request_window"] for p in peers.values()), None)
        seek = {}
        if seek_offset is not None:
            at = time.monotonic()
            client.call("read", id=tid, file=0, offset=seek_offset, length=1, timeout_ms=TIMEOUT * 1000)
            seek = dict(seek_offset=seek_offset, seek_ms=(time.monotonic() - at) * 1000)
        progress = swarm_progress(client, tid, start) if sample_swarm else {}
        stats = client.call("wait", id=tid, timeout_ms=TIMEOUT * 1000)["stats"]
        finish = time.monotonic()
        return dict(seconds=finish - start, first_ms=(first - start) * 1000,
                    first_verified_bytes=initial, remaining_seconds=finish - checkpoint,
                    window_at_first_byte=window, received_bytes=stats["received_bytes"],
                    memory=client.call("info")["memory"], **seek, **progress)


def receive(direct_ip):
    print("ready", flush=True)
    for line in sys.stdin:
        request = json.loads(line)
        port = request["port"]
        if request["mode"] == "ping":
            samples = []
            with connection(port, direct_ip) as (conn, _):
                conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                for _ in range(10):
                    start = time.monotonic()
                    conn.sendall(b"x")
                    if conn.recv(1) != b"x":
                        raise EOFError("invalid echo")
                    samples.append((time.monotonic() - start) * 1000)
            print(json.dumps(samples), flush=True)
            continue
        if not re.fullmatch(r"tcp|piece-[0-9]+", request["mode"]):
            raise ValueError("unexpected transfer mode")
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / request["mode"]
            if request["mode"] == "tcp":
                result = raw_receive(path, port, request["size"], direct_ip)
            elif request.get("receiver", "native") == "native":
                result = torrent_receive(path, port, base64.b64decode(request["meta"]), direct_ip,
                                         request.get("seek_offset"), request.get("sample_swarm"),
                                         request.get("playback_bps"), request.get("deadlines"))
            else:
                from wan_receivers import rasterbar, transmission
                from rotation_clients import node_download
                engine = {"node": node_download, "rasterbar": rasterbar, "transmission": transmission}[request["receiver"]]
                result = engine(path, port, base64.b64decode(request["meta"]), direct_ip, TIMEOUT,
                                request["size"] if request.get("sample_swarm") else None)
            with path.open("rb") as file:
                result["sha256"] = hashlib.file_digest(file, "sha256").hexdigest()
        print(json.dumps(result), flush=True)


def reply(proc, timeout=TIMEOUT):
    if not select.select([proc.stdout], [], [], timeout)[0]:
        raise TimeoutError("no response from receiver")
    line = proc.stdout.readline()
    if not line:
        raise EOFError("receiver exited")
    return line.strip()


@contextmanager
def rasterbar_seed(root, meta):
    import libtorrent as lt

    session = lt.session(dict(
        listen_interfaces="127.0.0.1:0", enable_incoming_tcp=False,
        enable_incoming_utp=False, enable_outgoing_utp=False, enable_dht=False,
        enable_lsd=False, enable_upnp=False, enable_natpmp=False,
        out_enc_policy=int(lt.enc_policy.disabled),
    ))
    params = lt.load_torrent_buffer(base64.b64decode(meta))
    params.save_path = str(root)
    params.flags &= ~(lt.torrent_flags.paused | lt.torrent_flags.auto_managed)
    params.flags |= lt.torrent_flags.disable_pex
    handle = session.add_torrent(params)
    deadline = time.monotonic() + 30
    try:
        while not handle.status().is_seeding:
            if time.monotonic() >= deadline:
                raise TimeoutError("libtorrent did not verify the seed")
            time.sleep(0.01)
        yield handle
    finally:
        session.remove_torrent(handle)


def record_rates(row, size):
    row["mbps"] = size * 8e-6 / row["seconds"]
    if "first_verified_bytes" not in row:
        return
    initial = row["first_verified_bytes"]
    duration = row["remaining_seconds"]
    if 0 < initial <= size // 2 and duration >= 0.1 and "seek_ms" not in row:
        row["active_mbps"] = (size - initial) * 8e-6 / duration


def native_transfer(proc, addr, jobs, drop_ms):
    def uploaded():
        return [s.call("status", id=tid)["stats"]["uploaded_bytes"] for s, tid in jobs]

    before = uploaded() if len(jobs) > 1 else None
    with ExitStack() as stack:
        for session, tid in jobs:
            session.call("add_peer", id=tid, addr=addr)
            stack.callback(session.call, "remove_peer", id=tid, addr=addr)
        dropped = False
        if drop_ms and not select.select([proc.stdout], [], [], drop_ms / 1000)[0]:
            session, tid = jobs[0]
            session.call("remove_peer", id=tid, addr=addr)
            dropped = True
        row = json.loads(reply(proc))
        if before is not None:
            row["seed_bytes"] = [end - start for start, end in zip(before, uploaded())]
            row["dropped"] = dropped
        return row


def measure(args, root, senders, listener, payload):
    sender = senders[0]
    ssh = ["ssh", "-S", str(root / "ssh"), "-o", "BatchMode=yes",
           "-o", "Compression=no", "-o", "ConnectTimeout=12"]
    cmd = (f"cd {shlex.quote(args.remote_dir or '.')} && "
           f"{shlex.quote(args.remote_python)} benchmarks/native/wan.py --receive")
    if args.direct_ip:
        cmd += f" --direct-ip {args.direct_ip}"
    command = ([sys.executable, __file__, "--receive", "--loopback"] if args.loopback
               else ssh + ["-TM", args.host, cmd])
    proc = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    try:
        if reply(proc, 30) != "ready":
            raise RuntimeError("unexpected SSH output")

        def forward(port):
            rule = f"{LOOPBACK}:0:{LOOPBACK}:{port}"
            return int(subprocess.check_output(ssh + ["-O", "forward", "-R", rule, args.host],
                                               timeout=15))

        if args.direct_ip:
            raw_port = seed_port = args.port
        else:
            raw_port = forward(listener.getsockname()[1])
            seed_port = forward(int(sender.call("info")["listen"].split(":")[-1]))
        metadata = {}
        seeds = {}
        for kib in args.piece_kib:
            name = f"piece-{kib}"
            (root / name).write_bytes(payload)
            tid = sender.call("seed", path=name, piece_length=kib * 1024)["id"]
            seeds[name] = [(sender, tid)]
            for peer in senders[1:]:
                job = peer.call("seed", path=name, piece_length=kib * 1024)
                seeds[name].append((peer, job["id"]))
            metadata[name] = base64.b64encode(sender.call("metainfo", id=tid)).decode()

        def run(mode, receiver=None):
            if mode in metadata and args.seed == "rasterbar":
                with rasterbar_seed(root, metadata[mode]) as handle:
                    return transfer(mode, receiver, handle)
            return transfer(mode, receiver, None)

        def transfer(mode, receiver, handle):
            request = dict(mode=mode, size=len(payload), port=raw_port)
            if mode in metadata:
                request.update(port=seed_port, meta=metadata[mode], receiver=receiver)
                if args.playback_mbps:
                    request.update(playback_bps=args.playback_mbps * 125000, deadlines=args.deadlines)
                if args.seeds > 1:
                    request["sample_swarm"] = True
                if args.seek_percent is not None:
                    request["seek_offset"] = len(payload) * args.seek_percent // 100
            print(json.dumps(request), file=proc.stdin, flush=True)
            if args.direct_ip:
                if reply(proc, 20) != "listening":
                    raise RuntimeError("receiver did not bind the test port")
                if handle is not None:
                    handle.connect_peer((args.direct_ip, args.port))
                elif mode in metadata:
                    addr = f"{args.direct_ip}:{seed_port}"
                    return native_transfer(proc, addr, seeds[mode], args.drop_ms)
            if mode not in metadata:
                with (socket.create_connection((args.direct_ip, raw_port), timeout=15)
                      if args.direct_ip else listener.accept()[0]) as conn:
                    conn.settimeout(TIMEOUT)
                    if mode == "ping":
                        conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                        for _ in range(10):
                            conn.sendall(conn.recv(1))
                    else:
                        conn.sendall(payload)
            return json.loads(reply(proc))

        digest = hashlib.sha256(payload).hexdigest()
        transport = "Direct TCP" if args.direct_ip else "TCP over OpenSSH reverse forward"
        if args.loopback:
            transport = "Loopback TCP"
        results = dict(transport=transport, bytes=len(payload),
                       seed=args.seed, sha256=digest, samples=[], rtt_ms=[])
        if "ZT_NETEM" in os.environ:
            results["distinct_ips"] = os.environ.get("ZT_DISTINCT_IPS") == "1"
            rate, rtt, loss = map(float, os.environ["ZT_NETEM"].split())
            results["netem"] = dict(mbps=rate, rtt_ms=rtt, loss_percent=loss)
        results.update(seeds=args.seeds, seed_mbps=args.seed_mbps, drop_ms=args.drop_ms)
        if args.playback_mbps:
            results.update(playback_mbps=args.playback_mbps, deadlines=args.deadlines)
        if args.seed == "rasterbar":
            import libtorrent as lt
            results["seed_version"] = lt.__version__
        for i in range(args.runs):
            times = run("ping")
            results["rtt_ms"].append(times)
            print(f"Round {i + 1}, echo median {statistics.median(times):.1f} ms", flush=True)
            receivers = args.receivers
            modes = [] if args.skip_tcp else [("tcp", None)]
            for j, name in enumerate(metadata):
                offset = (i + j) % len(receivers)
                modes.extend((name, r) for r in receivers[offset:] + receivers[:offset])
            shift = i % len(modes) if len(receivers) == 1 else 0
            for mode, receiver in modes[shift:] + modes[:shift]:
                row = run(mode, receiver)
                if receiver:
                    row["piece_kib"] = int(mode.split("-")[1])
                    row["receiver"] = receiver
                    if receiver != "native":
                        mode = f"{receiver}-{mode}"
                if row.pop("sha256") != digest:
                    raise ValueError(f"{mode} hash mismatch")
                row.update(mode=mode, round=i + 1)
                record_rates(row, len(payload))
                results["samples"].append(row)
                active = f", active {row['active_mbps']:.2f}" if "active_mbps" in row else ""
                if "stalls" in row:
                    print(f"seek {row['seek_ms']:.0f} ms, {row['stalls']} stalls, {row['stall_ms']:.0f} ms")
                print(f"{mode}: total {row['mbps']:.2f}{active} Mbit/s, first byte {row['first_ms']:.0f} ms",
                      flush=True)
                if args.json:
                    args.json.write_text(json.dumps(results, indent=2) + "\n")
        for mode in dict.fromkeys(r["mode"] for r in results["samples"]):
            rows = [r for r in results["samples"] if r["mode"] == mode]
            speed = statistics.median(r["mbps"] for r in rows)
            first = statistics.median(r["first_ms"] for r in rows)
            active = [r["active_mbps"] for r in rows if "active_mbps" in r]
            rates = f", active {statistics.median(active):.2f} ({len(active)}/{len(rows)})" if active else ""
            middle = [r["middle_mbps"] for r in rows if "middle_mbps" in r]
            if middle:
                rates += f", middle {statistics.median(middle):.2f}"
            print(f"{mode} medians: total {speed:.2f}{rates} Mbit/s, first byte {first:.0f} ms")
            if "stalls" in rows[0]:
                seek = statistics.median(r["seek_ms"] for r in rows)
                count = statistics.median(r["stalls"] for r in rows)
                stalled = statistics.median(r["stall_ms"] for r in rows)
                waiting = statistics.median(r["first_ms"] + r["seek_ms"] + r["stall_ms"] for r in rows)
                print(f"Playback medians: seek {seek:.0f} ms, {count:g} stalls, "
                      f"stalled {stalled:.0f} ms, total waiting {waiting:.0f} ms")
            if "seed_bytes" in rows[0]:
                counts = [sum(n > 0 for n in r["seed_bytes"]) for r in rows]
                print(f"Contributing seeds: {min(counts)}–{max(counts)} of {args.seeds}")
    finally:
        proc.stdin.close()
        if proc.poll() is None and (root / "ssh").exists():
            subprocess.run(ssh + ["-O", "exit", args.host], timeout=10)
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.terminate()
            proc.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--receive", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--host")
    parser.add_argument("--remote-dir")
    parser.add_argument("--remote-python", default="python3")
    parser.add_argument("--seed", choices=["native", "rasterbar"], default="native")
    parser.add_argument("--seeds", type=int, default=1)
    parser.add_argument("--seed-mbps", type=float, nargs="+", help="per-seed caps, repeated in order")
    parser.add_argument("--drop-ms", type=int, help="disconnect the first seed after this delay")
    parser.add_argument("--playback-mbps", type=int, help="play 1 second, seek, play 2 seconds")
    parser.add_argument("--deadlines", action="store_true", help="send playback rate to native scheduler")
    parser.add_argument("--seek-percent", type=int, help="read at this percentage after byte zero")
    parser.add_argument("--receivers", nargs="+", default=["native"],
                        choices=["native", "node", "rasterbar", "transmission"])
    route = parser.add_mutually_exclusive_group()
    route.add_argument("--direct-ip", type=ipaddress.IPv4Address,
                       help="connect directly to this private receiver IP instead of forwarding")
    route.add_argument("--loopback", action="store_true", help="run both endpoints on this host")
    parser.add_argument("--port", type=int, default=51419, help="direct TCP port")
    parser.add_argument("--mib", type=int, default=8)
    parser.add_argument("--skip-tcp", action="store_true",
                        help="skip the single-socket reference transfer on slow links")
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--piece-kib", nargs="+", type=int, default=[256, 4096])
    parser.add_argument("--json", type=Path)
    args = parser.parse_args()
    if args.direct_ip and not any(args.direct_ip in ipaddress.ip_network(net) for net in
                                  ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "100.64.0.0/10")):
        parser.error("use an RFC 1918 or shared address for --direct-ip")
    if not 1024 <= args.port <= 65535:
        parser.error("use a port between 1024 and 65535")
    if args.loopback:
        args.direct_ip = LOOPBACK
    elif args.direct_ip:
        args.direct_ip = str(args.direct_ip)
    if args.receive:
        receive(args.direct_ip)
        return
    if not args.loopback and (not args.host or args.host.startswith("-") or not args.remote_dir):
        parser.error("provide --host and --remote-dir")
    if not args.direct_ip and (args.receivers != ["native"] or args.seed != "native"):
        parser.error("third-party engines require --direct-ip or --loopback")
    if len(set(args.receivers)) != len(args.receivers):
        parser.error("receiver names must be unique")
    if args.deadlines and not args.playback_mbps:
        parser.error("--deadlines requires --playback-mbps")
    if args.playback_mbps is not None:
        size = args.mib * 2**20 + 17
        rate = args.playback_mbps * 125000
        offset = size * (args.seek_percent or 0) // 100
        if rate <= 0 or offset < rate or offset + 2 * rate > size:
            parser.error("playback requires a positive rate and --seek-percent with room for both segments")
    if args.seek_percent is not None and (args.receivers != ["native"] or not 1 <= args.seek_percent <= 99):
        parser.error("seek requires native only and a position between 1 and 99 percent")
    if not 1 <= args.seeds <= 100:
        parser.error("use 1–100 seeds")
    if (args.seeds > 1 or args.seed_mbps) and (not args.loopback or args.seed != "native"):
        parser.error("seed groups and upload caps require native loopback seeds")
    if args.seed_mbps and any(not 0.131072 <= rate <= 10000 for rate in args.seed_mbps):
        parser.error("seed caps must be 0.131072–10000 Mbit/s (at least one block per second)")
    if args.drop_ms is not None and (args.seeds < 2 or not 1 <= args.drop_ms < TIMEOUT * 1000):
        parser.error("use at least two seeds and a positive delay below the timeout")
    if not 1 <= args.mib <= 1024 or args.runs < 1:
        parser.error("use 1–1024 MiB and positive runs")
    if len(set(args.piece_kib)) != len(args.piece_kib):
        parser.error("piece sizes must be unique")
    if any(not 16 <= k <= 16384 or k.bit_count() != 1 for k in args.piece_kib):
        parser.error("use power-of-two piece sizes of 16–16384 KiB")
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp, socket.socket() as listener:
        listener.bind((LOOPBACK, 0))
        listener.listen(1)
        listener.settimeout(20)
        with ExitStack() as stack:
            senders = []
            for i in range(args.seeds):
                config = LOCAL.copy()
                if args.seed_mbps:
                    config["upload_bps"] = int(args.seed_mbps[i % len(args.seed_mbps)] * 125000)
                senders.append(stack.enter_context(Session(tmp, **config)))
            measure(args, Path(tmp), senders, listener, os.urandom(args.mib * 2**20 + 17))


if __name__ == "__main__":
    main()
