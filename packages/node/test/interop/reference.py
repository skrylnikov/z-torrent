"""Local TCP or µTP peer for the interoperability suite."""

import json
import sys
import time
from pathlib import Path

import libtorrent as lt


def wait_for_seed(handle: lt.torrent_handle) -> None:
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        status = handle.status()
        if status.errc.value():
            raise RuntimeError(status.errc.message())
        if status.is_seeding:
            return
        time.sleep(0.05)
    raise TimeoutError(f"{status.state}, {status.num_peers} peers, {status.progress:.1%}")


def main() -> None:
    action, directory, arg, *rest = sys.argv[1:]
    utp = "utp" in rest
    policy = lt.enc_policy.forced if "encrypted" in rest else lt.enc_policy.disabled
    session = lt.session({
        "listen_interfaces": "127.0.0.1:0",
        "enable_dht": False,
        "enable_lsd": False,
        "enable_upnp": False,
        "enable_natpmp": False,
        "enable_incoming_utp": utp,
        "enable_outgoing_utp": utp,
        "enable_incoming_tcp": not utp,
        "enable_outgoing_tcp": not utp,
        "out_enc_policy": int(policy),
        "in_enc_policy": int(policy),
    })
    if action == "seed":
        paths = ["bundle/a.bin", "bundle/b.bin"] if "multi" in rest else ["payload.bin"]
        files = [lt.create_file_entry(path, (Path(directory) / path).stat().st_size) for path in paths]
        flags = {"v1": lt.create_torrent.v1_only, "hybrid": 0, "v2": lt.create_torrent.v2_only}
        torrent = lt.create_torrent(files, 32768, flags[arg])
        lt.set_piece_hashes(torrent, directory)
        data = lt.bencode(torrent.generate())
        (Path(directory) / "seed.torrent").write_bytes(data)
        params = lt.load_torrent_buffer(data)
    elif arg == "torrent":
        params = lt.load_torrent_buffer((Path(directory) / "seed.torrent").read_bytes())
    else:
        params = lt.parse_magnet_uri(arg)
    params.save_path = directory
    params.flags &= ~(lt.torrent_flags.paused | lt.torrent_flags.auto_managed)
    handle = session.add_torrent(params)
    if action == "download":
        handle.connect_peer(("127.0.0.1", int(rest[0])))
    wait_for_seed(handle)
    if action == "seed":
        hashes = handle.info_hashes()
        digest = hashes.v1 if hashes.has_v1() else hashes.v2
        print(json.dumps({"port": session.listen_port(), "hash": str(digest), "v2": str(hashes.v2)}), flush=True)
        sys.stdin.read()


if __name__ == "__main__":
    main()
