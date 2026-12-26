"""Outbound peer selection against hundreds of paced loopback BitTorrent seeds."""
import argparse
import asyncio
from contextlib import AsyncExitStack, suppress
import hashlib
import json
import os
from pathlib import Path
import random
import struct
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests/native"))
from metainfo import fixture

PIECE = 256 << 10
LIMIT = 48
HELLO = b"\x13BitTorrent protocol" + bytes(8)


def rates(count, profile, seed):
    if profile == "uniform":
        return [1] * count
    caps = [1] * (count * 3 // 4) + [2, 4, 6, 8, 10] * (count // 20)
    rng = random.Random(seed)
    if profile == "late":
        rest = caps[LIMIT:]
        rng.shuffle(rest)
        caps[LIMIT:] = rest
    else:
        rng.shuffle(caps)
    return caps


async def trial(args, data, meta, digest, seed):
    caps = rates(args.peers, args.profile, seed)
    sent = [0] * len(caps)
    owners = {}
    sent_by_piece = {}
    repeats = {}
    connected = []
    errors = []
    tasks = set()
    requested = {}
    live = set()
    offline = set()
    writers = {}
    stress = None
    if args.event:
        from rotation_stress import Stress
        stress = Stress(args.event, writers, offline, caps)
    peak_wire = 0
    first_payload = None
    count = len(data) // PIECE
    bits = bytes([255]) * (count // 8) + (bytes([256 - (1 << (8 - count % 8))]) if count % 8 else b"")

    async def serve(reader, writer):
        nonlocal peak_wire
        task = asyncio.current_task()
        tasks.add(task)
        try:
            ip = writer.get_extra_info("sockname")[0]
            index = addresses.index(f"{ip}:{args.port}")
            hello = await reader.readexactly(68)
            if hello[28:48] != digest:
                raise ValueError("unexpected swarm")
            if index in offline:
                return
            writers[writer] = index
            connected.append(index)
            live.add(task)
            peak_wire = max(peak_wire, len(live))
            writer.write(HELLO + digest + (index + 1).to_bytes(20, "big"))
            writer.write(struct.pack(">IB", 1 + len(bits), 5) + bits + struct.pack(">IB", 1, 1))
            pending = {}
            wake = asyncio.Event()

            async def upload():
                nonlocal first_payload
                due = time.monotonic()
                while True:
                    await wake.wait()
                    while pending:
                        key = next(iter(pending))
                        piece, offset, length = key
                        slot = requested[index]
                        now = time.monotonic()
                        due = max(due, now - 0.005) + length / (125000 * caps[slot])
                        await asyncio.sleep(max(0, due - now))
                        if pending.pop(key, None) is None:
                            continue
                        start = piece * PIECE + offset
                        writer.write(struct.pack(">IBII", length + 9, 7, piece, offset)
                                     + data[start:start + length])
                        await writer.drain()
                        if first_payload is None:
                            first_payload = time.monotonic()
                        sent[slot] += length
                        if args.client:
                            sent_by_piece[piece] = sent_by_piece.get(piece, 0) + length
                    wake.clear()

            sender = asyncio.create_task(upload())
            try:
                while True:
                    size, = struct.unpack(">I", await reader.readexactly(4))
                    if size > 65536:
                        raise ValueError("oversized message")
                    msg = await reader.readexactly(size)
                    if msg[:1] not in (b"\x06", b"\x08"):
                        continue
                    key = struct.unpack(">III", msg[1:])
                    piece, offset, length = key
                    if piece >= count or not 0 < length <= 16384 or offset + length > PIECE:
                        raise ValueError("invalid request")
                    if msg[0] == 8:
                        pending.pop(key, None)
                        continue
                    # A dropped handshake must not consume a slow slot.
                    slot = len(requested) if args.client and args.profile == "late" else index
                    requested.setdefault(index, slot)
                    if args.client:
                        # Multiple peers can serve distinct blocks of the same piece.
                        owner, at = owners.setdefault(key, (index, time.monotonic()))
                        if owner != index and piece not in repeats:
                            repeats[piece] = dict(age_ms=round((time.monotonic() - at) * 1000),
                                                  sent_before=sent_by_piece.get(piece, 0))
                    pending[key] = True
                    wake.set()
            finally:
                sender.cancel()
                with suppress(asyncio.CancelledError):
                    await sender
        except (asyncio.IncompleteReadError, ConnectionError):
            pass
        except Exception as error:
            errors.append(error)
        finally:
            writers.pop(writer, None)
            writer.close()
            live.discard(task)
            with suppress(ConnectionError):
                await writer.wait_closed()
            tasks.discard(task)

    addresses = []
    with tempfile.TemporaryDirectory() as root:
        async with AsyncExitStack() as stack:
            network, subnet = ("10.77", 1) if args.client else ("127.2", 0)
            for i in range(len(caps)):
                ip = f"{network}.{subnet + i // 250}.{1 + i % 250}"
                addresses.append(f"{ip}:{args.port}")
                await stack.enter_async_context(await asyncio.start_server(serve, ip, args.port))
            if args.client:
                from rotation_clients import download, tracker

                tracked = await tracker(stack, addresses, meta)
                result = await asyncio.to_thread(download, args.client, Path(root) / "x",
                                                 tracked, None if args.defaults else args.peer_limit, len(data), stress)
                if stress:
                    result["stress"] = stress.result()
            else:
                from wan import LOCAL, Session
                with Session(root, **LOCAL, peer_limit=LIMIT) as client:
                    start = time.monotonic()
                    tid = client.call("add", meta, peers=addresses)["id"]
                    samples = []
                    while True:
                        stats = client.call("status", id=tid)["stats"]
                        elapsed = time.monotonic() - start
                        if stats["num_peers"] > LIMIT or stats["error"] or errors or elapsed > 120:
                            raise RuntimeError((stats, errors))
                        if stats["finished"]:
                            break
                        if elapsed >= len(samples):
                            peers = client.call("peers", id=tid)["peers"]
                            samples.append([round(elapsed, 2), len(peers),
                                            sum(caps[addresses.index(p)] for p in peers),
                                            stats["progress_bytes"]])
                        await asyncio.sleep(0.05)
            if (Path(root) / "x").read_bytes() != data:
                raise ValueError("download mismatch")
            # Some clients close their last sockets asynchronously.
            if tasks:
                _, pending = await asyncio.wait(tasks, timeout=2)
                for task in pending:
                    task.cancel()
                await asyncio.gather(*pending, return_exceptions=True)
    if errors:
        raise errors[0]
    if args.client:
        elapsed = result["seconds"]
        delay = first_payload - result.pop("start")
        for piece, repeat in repeats.items():
            repeat["excess"] = sent_by_piece[piece] - PIECE
        return dict(seed=seed, **result, repeated_pieces=repeats, mbps=len(data) * 8e-6 / elapsed, first_payload_ms=delay * 1000,
                    active_mbps=len(data) * 8e-6 / (elapsed - delay), peak_wire=peak_wire,
                    connections=len(connected), unique=len(set(connected)),
                    initial_mbps=sum(caps[i] for i in list(requested.values())[:LIMIT]),
                    contributors=sum(n > 0 for n in sent), sent=sum(sent))
    return dict(seed=seed, seconds=elapsed, mbps=len(data) * 8e-6 / elapsed,
                initial_mbps=sum(caps[i] for i in connected[:LIMIT]), connections=len(connected),
                unique=len(set(connected)), received=stats["received_bytes"],
                sent=sum(sent), samples=samples)


async def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--loopback", action="store_true", required=True)
    parser.add_argument("--port", type=int, required=True)
    parser.add_argument("--profile", choices=["mixed", "late", "uniform"], required=True)
    parser.add_argument("--peers", type=int, choices=[200, 500], default=200)
    parser.add_argument("--mib", type=int, choices=[64, 128, 256], default=128)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--client", choices=["native", "node", "rasterbar", "transmission"])
    parser.add_argument("--event", choices=["control", "loss", "latency", "bandwidth", "disconnect"])
    limits = parser.add_mutually_exclusive_group()
    limits.add_argument("--peer-limit", type=int, default=LIMIT)
    limits.add_argument("--defaults", action="store_true")
    parser.add_argument("--json", type=Path, required=True)
    args = parser.parse_args()
    if args.event and (os.getenv("ZT_STRESS") != "1" or args.client not in ("native", "node")
                       or args.profile != "mixed" or os.getenv("ZT_NETEM") != "100 44 0"
                       or args.mib < 128):
        parser.error("events require netem.sh 100 44 0 --stress --client native/node --profile mixed --mib 128 or 256")
    if not 1 <= args.peer_limit <= 200:
        parser.error("peer limit must be in 1–200")
    if not args.client and (args.peer_limit != LIMIT or args.defaults):
        parser.error("custom limits require --client")
    if args.runs < 1:
        parser.error("positive runs required")
    data = hashlib.shake_128(b"rotation").digest(args.mib << 20)
    meta, digest = fixture(data, PIECE)
    result = dict(profile=args.profile, candidates=args.peers, limit=LIMIT,
                  netem=os.environ["ZT_NETEM"], mib=args.mib, trials=[])
    if args.client:
        result.update(client=args.client, limit=None if args.defaults else args.peer_limit)
    if args.event:
        result["event"] = args.event
    for seed in range(args.runs):
        row = await trial(args, data, meta, digest, seed)
        result["trials"].append(row)
        args.json.write_text(json.dumps(result, indent=2) + "\n")
        print(args.profile, seed, row["initial_mbps"], row["unique"], round(row["mbps"], 2), flush=True)


if __name__ == "__main__":
    asyncio.run(main())
