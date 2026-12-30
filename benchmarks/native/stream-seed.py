"""Generate seekable media for local WebRTC and Rust HTTP streaming trials."""
from contextlib import nullcontext
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from lte import HOST, PROFILES, relay
from rtc import Session, options

network = os.getenv("ZT_STREAM_NETWORK")
if network and network not in PROFILES:
    raise ValueError(f"Unknown ZT_STREAM_NETWORK: {network}")

# Duration, frame size, target kbit/s, piece KiB.
profiles = {
    "audio": (60, None, 160, 64),
    "1080p": (90, "1920x1080", 6000, 128),
    "4k": (180, "3840x2160", 48000, 256),
}


def ffmpeg(*args):
    subprocess.run(["ffmpeg", "-v", "error", "-nostdin", *args], check=True)


def media(root, profile):
    seconds, size, rate, piece = profiles[profile]
    if size:
        # Repeat a short encoded pattern so even the large sample builds quickly.
        clip = root / "clip.webm"
        path = root / "video.webm"
        ffmpeg("-f", "lavfi", "-i", f"testsrc2=size={size}:rate=30", "-t", "3",
               "-c:v", "libvpx", "-deadline", "realtime", "-cpu-used", "8",
               "-threads", "4", "-g", "30", "-b:v", f"{rate}k", clip)
        ffmpeg("-stream_loop", str(seconds // 3 - 1), "-i", clip, "-c", "copy",
               "-cues_to_front", "1", path)
    else:
        path = root / "audio.ogg"
        ffmpeg("-f", "lavfi", "-i", "sine=frequency=440", "-t", str(seconds),
               "-c:a", "libopus", "-vbr", "off", "-b:a", f"{rate}k", path)
    return path, seconds, piece * 1024


def native_start(root, mode, runs, cap, piece_kib=None, read_kib=32):
    assert runs > 0 and cap >= 0
    fast = os.getenv("ZT_STREAM_UTP_FAST_START", "off")
    if fast not in ("off", "receiver", "seed", "both"):
        raise ValueError(f"Unknown ZT_STREAM_UTP_FAST_START: {fast}")
    hybrid = os.getenv("ZT_STREAM_UTP_HYBRID", "0")
    if hybrid not in ("0", "1"):
        raise ValueError(f"Unknown ZT_STREAM_UTP_HYBRID: {hybrid}")
    seed_options = {"utp_hybrid": True} if hybrid == "1" else {}
    video = mode.startswith("utp-")
    if (video or fast != "off" or seed_options) and not network:
        raise ValueError("Set ZT_STREAM_NETWORK to loopback, lte or lte-weak for µTP")
    local = dict(engine="native", listen="127.0.0.1:0", ipv4_only=True, dht=False, trackers=False,
                 tcp=not network, utp=bool(network), local_discovery=False, nat_pmp=False, upnp=False)
    path, _, block = media(root, mode[4:] if video else "audio")
    piece = block if piece_kib is None else piece_kib * 1024
    if mode == "opus-decode":
        from opus_decode import decode
        from utp_startup import startup_ms
        block = read_kib * 1024
        assert 0 < block <= 8 << 20
    if mode == "opus-read" or video:
        with path.open("rb") as source:
            expected = source.read(16 << 20 if video else block)
    player = Path(__file__).with_name("opus-http.mjs")
    process = (subprocess.Popen(["node", player], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                text=True) if mode == "opus-http" else nullcontext())
    with process as browser:
        if browser and browser.stdout.readline().strip() != "ready":
            raise RuntimeError("Chromium failed to start")
        for i in range(runs):
            with Session(root, **local, **seed_options, upload_bps=cap or None,
                         utp_fast_start=fast in ("seed", "both")) as seed, \
                    Session(root / str(i), **local, utp_fast_start=fast in ("receiver", "both"),
                            http_listen="127.0.0.1:0" if browser else None) as down, \
                    relay(network, i+1) as link:
                job = seed.call("seed", path=path.name, version="v2", piece_length=piece)
                meta = seed.call("metainfo", id=job["id"])
                peer = seed.call("info")["listen"]
                if link:
                    link.peers[0] = (HOST, int(peer.split(":")[1]))
                    peer = f"{HOST}:{link.ports[1]}"
                    if mode == "opus-decode":
                        link.trace = []
                start = time.monotonic()
                tid = down.call("add", meta, peers=[peer])["id"]
                details = {"ranges": []}
                if browser:
                    url = down.call("status", id=tid)["files"][0]["stream_url"]
                    print(url, file=browser.stdin, flush=True)
                    details["ranges"] = json.loads(browser.stdout.readline())
                elif mode == "opus-decode":
                    details["read_size"] = block
                    details["decoder_bytes"], first_read = decode(down, tid, block)
                else:
                    chunk = down.call("read", id=tid, file=0, offset=0, length=block)
                    assert chunk == expected[:block]
                elapsed = (time.monotonic() - start) * 1000
                stats = down.call("status", id=tid)["stats"]
                assert stats["received_bytes"] >= min(piece, path.stat().st_size) and not stats["error"]
                if video:
                    for offset in range(block, len(expected), block):
                        chunk = down.call("read", id=tid, file=0, offset=offset, length=block)
                        assert chunk == expected[offset:offset+block]
                    details["total_ms"] = round((time.monotonic() - start) * 1000)
                    details["read_bytes"] = len(expected)
                if link and link.trace is not None:
                    stages = startup_ms(link.trace.copy(), start, min(piece, path.stat().st_size))
                    stages["first_read"] = round((first_read - start) * 1000, 2)
                    stages["decoded"] = round(elapsed, 2)
                    details["startup_ms"] = stages
                if link:
                    details.update(transport="utp", utp_fast_start=fast, utp_hybrid=hybrid == "1", network=link.report())
                print(json.dumps(dict(mode=mode, round=i+1, piece=piece, upload_bps=cap, start_ms=round(elapsed),
                                      start_bytes=stats["received_bytes"], **details)), flush=True)
        if browser:
            browser.stdin.close()
            if browser.wait():
                raise RuntimeError("Chromium player failed")


if __name__ == "__main__" and sys.argv[1] in ("opus-http", "opus-read", "opus-decode", "utp-1080p", "utp-4k"):
    with tempfile.TemporaryDirectory() as tmp:
        native_start(Path(tmp), sys.argv[1], *map(int, sys.argv[2:]))
elif __name__ == "__main__":
    profile, tracker, host, cap = sys.argv[1:]
    with tempfile.TemporaryDirectory() as tmp:
        path, seconds, piece = media(Path(tmp), profile)
        trial = 1
        while True:
            with Session(tmp, **options, rtc_host=host, upload_bps=int(cap) or None) as seed, \
                    relay(network, trial) as link:
                job = seed.call("seed", path=path.name, version="v2", piece_length=piece,
                                trackers=[tracker])
                print(json.dumps(dict(magnet=job["magnet"], seconds=seconds, ports=link.ports if link else None,
                                      bytes=path.stat().st_size, piece=piece)), flush=True)
                command = sys.stdin.readline()
                if command.strip() == "stats" and link:
                    print(json.dumps(link.report()), flush=True)
                    command = sys.stdin.readline()
                if not command:
                    break
                trial = int(command.split()[1])
