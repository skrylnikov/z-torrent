"""Loopback HTTP playback and BEP 17/19 tests using the public C ABI."""
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import sys
import tempfile
import threading
import time
from urllib.parse import urlsplit, parse_qs

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "bindings/python"))
from session import Session, SessionError

LOCAL = dict(engine="native", listen="127.0.0.1:0", ipv4_only=True, dht=False, trackers=False)
PLAY = dict(LOCAL, http_listen="127.0.0.1:0", http_origin="https://player.example")
WEB = dict(PLAY, tcp=False, web_seeds=True)
PIECE = 32768


def request(url, method="GET", **headers):
    parts = urlsplit(url)
    conn = HTTPConnection(parts.hostname, parts.port, timeout=7)
    try:
        conn.request(method, parts.path, headers=headers)
        response = conn.getresponse()
        return response.status, response.headers, response.read()
    finally:
        conn.close()


def stream(client, tid, index=0):
    return client.call("status", id=tid)["files"][index]["stream_url"]


def defaults(root):
    for options in (dict(http_listen="0.0.0.0:0"), dict(http_origin="*"),
                    dict(http_listen="127.0.0.1:0", http_origin="*")):
        try:
            with Session(root / "invalid", **LOCAL, **options):
                raise AssertionError(f"unsafe configuration accepted: {options}")
        except SessionError:
            pass
    with Session(root / "defaults", **LOCAL) as client:
        info = client.call("info")
        assert info["http_base"] is None and not info["web_seeds"]
        (root / "defaults/a").write_bytes(b"test")
        mirror = "http://127.0.0.1:1/a"
        job = client.call("seed", path="a", url_list=[mirror])
        assert "stream_url" not in client.call("status", id=job["id"])["files"][0]
        raw = client.call("metainfo", id=job["id"])
        with Session(root / "defaults-copy", **LOCAL) as down:
            try:
                down.call("add", raw, url_list=[mirror])
                raise AssertionError("explicit mirror accepted with web_seeds disabled")
            except SessionError as err:
                assert "web_seeds" in str(err)
            assert down.call("add", raw)["web_seed_count"] == 1
    print("HTTP defaults, listener and origin restrictions passed", flush=True)


def playback(root):
    name = "тест #1 %.mp4"
    source = os.urandom(PIECE * 5 + 13)
    with Session(root / "player", **PLAY) as up:
        (root / "player" / name).write_bytes(source)
        job = up.call("seed", path=name, piece_length=PIECE)
        url = stream(up, job["id"])
        assert "%231%20%25.mp4" in url
        assert request(url)[2] == source
        code, h, body = request(url, "HEAD")
        assert code == 200 and not body and int(h["Content-Length"]) == len(source)
        assert h["Content-Type"] == "video/mp4" and h["Accept-Ranges"] == "bytes"
        code, h, body = request(url, Range="bytes=32766-32769", Origin=PLAY["http_origin"])
        assert code == 206 and h["Content-Range"] == f"bytes 32766-32769/{len(source)}"
        assert body == source[32766:32770] and h["Access-Control-Allow-Origin"] == PLAY["http_origin"]
        assert request(url, "HEAD", Range="bytes=-7")[1]["Content-Length"] == "7"
        assert request(url, Range="bytes=-7")[2] == source[-7:]
        assert request(url, Range="bytes=17-")[2] == source[17:]
        code, h, _ = request(url, Range=f"bytes={len(source)}-")
        assert code == 416 and h["Content-Range"] == f"bytes */{len(source)}"
        assert request(url, "POST")[0] == 405
        code, h, _ = request(url, "OPTIONS", Origin=PLAY["http_origin"], **{
            "Access-Control-Request-Method": "GET",
            "Access-Control-Request-Headers": "cache-control,range",
        })
        assert code == 204
        allowed = {name.strip().lower() for name in h["Access-Control-Allow-Headers"].split(",")}
        assert {"range", "cache-control"} <= allowed
        assert request(url, Origin="https://elsewhere.example")[0] == 403
        assert request(url, Host="other.example")[0] == 403
        assert request(url + "/%2e%2e")[0] == 404
        up.call("remove", id=job["id"])
        assert request(url)[0] == 404
    print("HTTP playback, HEAD, ranges, CORS and removal passed", flush=True)


def directory(root, version):
    base = root / version
    with Session(base / "src", **PLAY) as up, Session(base / "copy", **WEB) as down:
        folder = base / "src/bundle"
        (folder / "nested").mkdir(parents=True)
        files = {"a": os.urandom(17), "empty": b"", "nested/№ ?#.bin": os.urandom(PIECE * 2 + 5)}
        for path, data in files.items():
            (folder / path).write_bytes(data)
        seed = up.call("seed", path="bundle", version=version, piece_length=PIECE)
        base_url = up.call("info")["http_base"] + "/" + seed["hash"] + "/"
        raw = up.call("metainfo", id=seed["id"])
        job = down.call("add", raw, url_list=[base_url, base_url], only_files=[0])
        assert job["hash"] == seed["hash"] and job["web_seed_count"] == 1
        tid = job["id"]
        down.call("wait", id=tid, timeout_ms=5000)
        assert request(stream(down, tid, 2))[0] == 404
        down.call("select", id=tid, files=[0, 1, 2])
        down.call("wait", id=tid, timeout_ms=5000)
        for index, (path, data) in enumerate(files.items()):
            assert (base / "copy/bundle" / path).read_bytes() == data
            status, _, body = request(stream(down, tid, index))
            assert status == 200 and body == data
        assert down.call("inspect", down.call("metainfo", id=tid))["web_seed_count"] == 1
    print(version, "directory mirror, selection and streaming passed", flush=True)


def mixed(root):
    data = os.urandom(PIECE * 16)
    with Session(root / "mixed-src", **PLAY) as up, Session(
        root / "mixed-dst", **LOCAL, web_seeds=True, download_bps=512 * 1024
    ) as down:
        (root / "mixed-src/file").write_bytes(data)
        seed = up.call("seed", path="file", piece_length=PIECE)
        raw = up.call("metainfo", id=seed["id"])
        job = down.call("add", raw, peers=[up.call("info")["listen"]],
                        url_list=[stream(up, seed["id"])])
        down.call("wait", id=job["id"], timeout_ms=7000)
        assert (root / "mixed-dst/file").read_bytes() == data
        # Local HTTP reads are excluded from wire upload accounting.
        tcp = up.call("status", id=seed["id"])["stats"]["uploaded_bytes"]
        assert PIECE <= tcp <= len(data) - PIECE, tcp
    print(f"Mixed download passed (TCP {tcp}, HTTP {len(data) - tcp} bytes)", flush=True)


def progressive(root):
    data = os.urandom(8 * PIECE + 37)
    starts = []
    waiting = threading.Event()
    release = threading.Event()

    class Mirror(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            assert self.path == "/media?key=a%26b"
            start, end = map(int, self.headers["Range"][6:].split("-"))
            starts.append(start)
            if start == PIECE:
                waiting.set()
                assert release.wait(5)
            if start == 2 * PIECE:
                time.sleep(0.3)
            body = data[start:end + 1]
            self.send_response(206)
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Content-Range", f"bytes {start}-{end}/{len(data)}")
            self.end_headers()
            self.wfile.write(body)

    with ThreadingHTTPServer(("127.0.0.1", 0), Mirror) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        mirror = f"http://127.0.0.1:{server.server_port}/media?key=a%26b"
        with Session(root / "seed", **LOCAL) as up, Session(root / "down", **WEB) as down:
            (root / "seed/file").write_bytes(data)
            job = up.call("seed", path="file", piece_length=PIECE, url_list=[mirror])
            assert parse_qs(urlsplit(job["magnet"]).query)["ws"] == [mirror]
            raw = up.call("metainfo", id=job["id"])
            tid = down.call("add", raw, paused=True)["id"]
            url = stream(down, tid)
            assert request(url, "HEAD")[0] == 200
            assert request(url)[0] == 503
            down.call("resume", id=tid)
            assert waiting.wait(5)
            peers = down.call("peers", id=tid)["peers"]
            assert peers["webseed:0"]["conn_kind"] == "webseed"
            assert request(url, Range="bytes=0-100")[2] == data[:101]
            assert not down.call("status", id=tid)["stats"]["finished"]
            # Hold the current HTTP request while the player seeks to the tail.
            threading.Timer(0.25, release.set).start()
            assert request(url, Range="bytes=-12")[2] == data[-12:]
            assert starts[:3] == [0, PIECE, 8 * PIECE], starts
            down.call("wait", id=tid, timeout_ms=5000)
            assert request(url)[2] == data
        server.shutdown()
    print("Progressive playback and seek before completion passed", flush=True)


def http_seed(root, version):
    base = root / ("httpseed-" + version)
    a, b = os.urandom(17), os.urandom(PIECE + 5)
    pieces = [a, b[:PIECE], b[PIECE:]] if version != "v1" else [(a + b)[:PIECE], (a + b)[PIECE:]]
    requests = []

    class Seed(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            path = urlsplit(self.path)
            params = parse_qs(path.query, encoding="latin-1")
            index = int(params["piece"][0])
            requests.append((time.monotonic(), path, params, self.headers.get("Range")))
            data = pieces[index]
            if version == "v1" and len(requests) == 1:
                code, data = 503, b"2"
            elif version == "v1" and len(requests) == 2:
                code, data = 200, bytes(len(data))
            else:
                code = 200
            self.send_response(code)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    with ThreadingHTTPServer(("127.0.0.1", 0), Seed) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        url = f"http://127.0.0.1:{server.server_port}/seed?key=a%2Bb".encode()
        with Session(base / "src", **LOCAL) as up, Session(base / "copy", **WEB) as down:
            folder = base / "src/files"
            folder.mkdir()
            (folder / "a").write_bytes(a)
            (folder / "b").write_bytes(b)
            seed = up.call("seed", path="files", version=version, piece_length=PIECE)
            raw = up.call("metainfo", id=seed["id"])
            entry = str(len(url)).encode() + b":" + url
            raw = b"d9:httpseedsl" + entry * 2 + b"e" + raw[1:]
            with Session(base / "mixed", **WEB) as mixed:
                added = mixed.call("add", raw, paused=True, url_list=["https://example.org/files/"])
                assert added["web_seed_count"] == 2
                exported = mixed.call("metainfo", id=added["id"])
                assert exported.count(entry) == 2 and b"8:url-listl" in exported
                magnet = mixed.call("status", id=added["id"])["magnet"]
                assert magnet.count("ws=") == 1 and "seed%3F" not in magnet
            job = down.call("add", raw)
            assert job["hash"] == seed["hash"] and job["web_seed_count"] == 1
            magnet = down.call("status", id=job["id"])["magnet"]
            assert "ws=" not in magnet and "key=" not in magnet
            down.call("wait", id=job["id"], timeout_ms=10000)
            assert (base / "copy/files/a").read_bytes() == a
            assert (base / "copy/files/b").read_bytes() == b
            assert len(requests) == len(pieces) + (2 if version == "v1" else 0)
            if version == "v1":
                assert requests[1][0] - requests[0][0] >= 1.95
            for _, path, params, header in requests:
                assert path.path == "/seed" and params["key"] == ["a+b"] and header is None
                assert params["info_hash"] == [bytes.fromhex(seed["hash"]).decode("latin-1")]
                if version == "hybrid" and params["piece"] == ["0"]:
                    assert params["ranges"] == ["0-16"]
        server.shutdown()
    print(version, "BEP 17 piece download passed", flush=True)


def retry(root):
    data = os.urandom(5000)
    requests = []

    class Mirror(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            requests.append(self.path)
            self.send_response(206)
            # Even valid bytes must be rejected if the server responds at a wrong offset.
            self.send_header("Content-Range", "bytes 1-5000/5001" if len(requests) == 1 else "bytes 0-4999/5000")
            self.end_headers()
            self.wfile.write(bytes(len(data)) if len(requests) == 2 else data)

    with ThreadingHTTPServer(("127.0.0.1", 0), Mirror) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        url = f"http://127.0.0.1:{server.server_port}/"
        with Session(root / "retry-seed", **LOCAL) as up, Session(root / "retry", **WEB) as down:
            (root / "retry-seed/file").write_bytes(data)
            seed = up.call("seed", path="file", url_list=[url])
            uri = seed["magnet"]
            with Session(root / "resolve", **LOCAL) as lookup:
                raw = lookup.call("resolve", magnet=uri, peers=[up.call("info")["listen"]], timeout_ms=5000)
                assert lookup.call("inspect", raw)["web_seed_count"] == 1
            tid = down.call("add", raw)["id"]
            down.call("wait", id=tid, timeout_ms=7000)
            assert requests == ["/file"] * 3 and (root / "retry/file").read_bytes() == data
        server.shutdown()
    print("Incorrect Content-Range and bad hash rejected, retry passed", flush=True)


def relay(root, origin):
    # Web Seeds are the only source. Keep streaming available until JS closes stdin.
    with Session(root / "relay", **dict(WEB, http_origin=origin)) as client:
        job = client.call("add", (root / "media.torrent").read_bytes())
        assert job["web_seed_count"] == 1
        client.call("wait", id=job["id"], timeout_ms=7000)
        print(json.dumps({"url": stream(client, job["id"])}), flush=True)
        sys.stdin.read()


if __name__ == "__main__":
    if len(sys.argv) > 1:
        relay(Path(sys.argv[1]), sys.argv[2])
        sys.exit(0)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        defaults(root)
        playback(root)
        for version in ("v1", "v2", "hybrid"):
            directory(root, version)
            http_seed(root, version)
        mixed(root)
        progressive(root)
        retry(root)
