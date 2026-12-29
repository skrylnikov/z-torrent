"""Cross-check BEP 52 layouts and transfers using the public session ABI."""
import os
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "bindings/python"))
from session import Session, SessionError

LOCAL = dict(engine="native", listen="127.0.0.1:0", ipv4_only=True, dht=False, trackers=False)


def rejected(call):
    try:
        call()
    except SessionError as exc:
        assert exc.code == -2, exc
        return
    raise AssertionError("invalid input accepted")


def split_layer(root):
    # The final hash needs a second range with one padding hash.
    with Session(root / "big", **LOCAL) as up, Session(root / "copy", **LOCAL) as down:
        with (root / "big/data").open("wb") as file:
            file.truncate(512 * 16384 + 1)
        seed = up.call("seed", path="data", version="v2", piece_length=16384)
        raw = down.call("resolve", magnet=seed["magnet"], peers=[up.call("info")["listen"]], timeout_ms=5000)
        assert raw == up.call("metainfo", id=seed["id"])


def verify(root, version):
    if version == "v2":
        split_layer(root)
    base = root / version
    state = str(base / "state")
    source = base / "src/bundle"
    (source / "sub").mkdir(parents=True)
    data = os.urandom(65536 * 2 + 19)
    files = {"a": data, "b": b"", "sub/c": b"short", "sub/d": data, "z": os.urandom(65536)}
    for path, content in files.items():
        (source / path).write_bytes(content)
    with Session(source.parent, **LOCAL) as up:
        seed = up.call("seed", path="bundle", version=version, piece_length=65536)
        uri = seed["magnet"]
        assert seed["version"] == version
        assert "btmh:1220" + seed["hash_v2"] in uri
        assert ("btih:" in uri) == (version == "hybrid")
        raw = up.call("metainfo", id=seed["id"])
        (root / (version + ".torrent")).write_bytes(raw)
        corrupt = bytearray(raw)
        corrupt[-3] ^= 1
        rejected(lambda: up.call("inspect", bytes(corrupt)))
        if version == "hybrid":
            rejected(lambda: up.call("inspect", raw.replace(b"4:attr1:p", b"4:attr1:x", 1)))
            with Session(source.parent, **LOCAL) as scan:
                # The payload agrees with v2, but the first v1 piece hash is wrong.
                wrong = bytearray(raw)
                wrong[raw.index(b":", raw.index(b"6:pieces") + 8) + 1] ^= 1
                checked = scan.call("add", bytes(wrong), overwrite=True, paused=True)
                assert checked["stats"]["file_progress"][0] == len(data) - 65536
                scan.call("remove", id=checked["id"])
                # A single-piece file has only a pieces root, no separate layer.
                wrong = bytearray(raw)
                wrong[raw.index(b"11:pieces root32:", raw.index(b"1:cd0:d")) + len(b"11:pieces root32:")] ^= 1
                checked = scan.call("add", bytes(wrong), overwrite=True, paused=True)
                assert checked["stats"]["file_progress"][2] == 0
        peer = up.call("info")["listen"]
        with Session(base / "dest", state_dir=state, **LOCAL) as down:
            v2_uri = "magnet:?xt=urn:btmh:1220" + seed["hash_v2"]
            resolved = down.call("resolve", magnet=v2_uri, peers=[peer], timeout_ms=4000)
            assert down.call("inspect", resolved)["hash_v2"] == seed["hash_v2"]
            bad = v2_uri[:-1] + ("1" if v2_uri[-1] == "0" else "0")
            # Allow the 1s, 4s and 16s metadata retries to finish before checking rejection.
            rejected(lambda: down.call("resolve", magnet=bad, peers=[peer]))
            job = down.call("add", magnet=uri, peers=[peer], only_files=[0], timeout_ms=5000)
            tid = job["id"]
            stats = down.call("wait", id=tid, timeout_ms=5000)["stats"]
            assert stats["progress_bytes"] == len(data), stats
            assert down.call("read", id=tid, file=0, offset=29, length=len(data)) == data[29:]
            down.call("select", id=tid, files=list(range(len(files))))
            stats = down.call("wait", id=tid, timeout_ms=7000)["stats"]
            assert stats["file_progress"] == list(map(len, files.values())), stats
            assert stats["progress_bytes"] == stats["total_bytes"] == sum(map(len, files.values()))
            folder = base / "dest/bundle"
            assert not (folder / ".pad").exists()
            for path, content in files.items():
                assert (folder / path).read_bytes() == content
            down.call("pause", id=tid)
        (folder / "sub/c").write_bytes(b"wrong")
        with Session(base / "dest", state_dir=state, **LOCAL) as down:
            restored, = down.call("list")
            assert not restored["stats"]["finished"]
            assert restored["stats"]["progress_bytes"] == sum(map(len, files.values())) - 5
            assert restored["stats"]["file_progress"][2] == 0
            down.call("resume", id=restored["id"])
            down.call("wait", id=restored["id"], timeout_ms=5000)
            assert (folder / "sub/c").read_bytes() == b"short"
    print(version, "creation, magnets, layers, selection, restart and repair passed")


def receive(root, version, uri, port):
    base = root / version
    with Session(base / "node-copy", **LOCAL) as client:
        job = client.call("add", magnet=uri, peers=[f"127.0.0.1:{port}"], timeout_ms=7000)
        assert job["version"] == version
        client.call("wait", id=job["id"], timeout_ms=7000)
        for src in (base / "src/bundle").rglob("*"):
            if src.is_file():
                dest = base / "node-copy" / src.relative_to(base / "src")
                assert src.read_bytes() == dest.read_bytes()
    print(version, "Node to Rust multi-file transfer passed")


if __name__ == "__main__":
    if len(sys.argv) == 3:
        verify(Path(sys.argv[1]), sys.argv[2])
    else:
        receive(Path(sys.argv[1]), *sys.argv[2:])
