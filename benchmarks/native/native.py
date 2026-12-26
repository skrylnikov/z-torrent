"""File-backed or in-memory transfer through the Z-Torrent C libraries."""

import ctypes as c
import mmap
import os
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests/native"))
import abi


def copy_mapping(file, mapping, seed):
    # Keep individual reads and writes below the platform's signed transfer limit.
    block = 8 * 2**20
    with memoryview(mapping) as view:
        for offset in range(0, len(view), block):
            with view[offset : offset + block] as part:
                count = file.readinto(part) if seed else file.write(part)
                if count != len(part):
                    raise RuntimeError("Incomplete benchmark file I/O")


def serve_prepared(meta, path, size, peer_id):
    seed = c.c_void_p()
    start, cpu = time.monotonic(), time.process_time()
    result = abi.seed_open(meta, len(meta), path, len(path), size, c.byref(seed))
    if result:
        raise RuntimeError(f"Cannot prepare Rust seed ({result})")
    try:
        setup, setup_cpu = time.monotonic() - start, time.process_time() - cpu
        listener = abi.listen(abi.ip, len(abi.ip), 0)
        if not listener:
            raise RuntimeError("Cannot bind loopback listener")
        try:
            cpu = time.process_time()
            print(abi.tcp_port(listener), setup, setup_cpu, flush=True)
            h = abi.accept(listener)
        finally:
            abi.close(listener)
        try:
            result = abi.seed_serve(h, seed, peer_id, len(peer_id))
            if result:
                raise RuntimeError(f"Cannot serve Rust seed ({result})")
        finally:
            abi.close(h)
        print(time.process_time() - cpu, flush=True)
    finally:
        abi.seed_free(seed)


def main():
    _, source, folder, port = sys.argv
    meta = Path(source).read_bytes()
    size = abi.inspect(meta, len(meta), c.create_string_buffer(20), 20)
    if not size:
        raise ValueError("Invalid metainfo")
    seed = int(port) == 0
    memory = os.environ.get("ZT_BENCH_RAM") == "1"
    peer_id = os.urandom(20)
    if seed and os.environ.get("ZT_BENCH_PREPARED") == "1":
        return serve_prepared(meta, os.fsencode(Path(folder) / "bench"), size, peer_id)
    with (Path(folder) / "bench").open("rb" if seed else "x+b") as file:
        if not seed:
            file.truncate(size)
        # ACCESS_COPY allows ctypes to borrow the seed mapping without copying its contents.
        access = mmap.ACCESS_COPY if seed else mmap.ACCESS_WRITE
        with mmap.mmap(-1 if memory else file.fileno(), size, access=access) as mapping:
            if memory:
                if seed:
                    copy_mapping(file, mapping, True)
                else:
                    # Fault in the anonymous output pages outside the transfer timer.
                    mapping[::mmap.PAGESIZE] = bytes((size - 1) // mmap.PAGESIZE + 1)
            data = (c.c_uint8 * size).from_buffer(mapping)
            try:
                if seed:
                    listener = abi.listen(abi.ip, len(abi.ip), 0)
                    if not listener:
                        raise RuntimeError("Cannot bind loopback listener")
                    cpu = time.process_time()
                    print(abi.tcp_port(listener), flush=True)
                    h = abi.accept(listener)
                    abi.close(listener)
                else:
                    cpu, start = time.process_time(), time.monotonic()
                    h = abi.connect(abi.ip, len(abi.ip), int(port))
                abi.transfer(h, seed, meta, data, peer_id)
                if seed:
                    used = time.process_time() - cpu
                    if abi.engine == "rust" and os.environ.get("ZT_BENCH_SCAN") == "1":
                        scan = abi.lib.zt_bench_seed_scan_ns
                        scan.restype = c.c_uint64
                        print(used, scan() / 1e9, flush=True)
                    else:
                        print(used, flush=True)
                else:
                    print(
                        time.monotonic() - start, time.process_time() - cpu, flush=True
                    )
            finally:
                del data
            if memory and not seed:
                copy_mapping(file, mapping, False)


with abi.worker():
    main()
