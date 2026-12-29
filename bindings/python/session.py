"""Blocking Python binding for the Rust session ABI. Use worker threads for waits."""
import ctypes as c
import json
import os
from pathlib import Path
import sys

ext = "dylib" if sys.platform == "darwin" else "so"
suffix = "_native" if os.environ.get("ZT_RUST_NATIVE_ONLY") == "1" else ""
if os.environ.get("ZT_RTC_BUILD") == "1":
    suffix = "_rtc"
if os.environ.get("ZT_RUST_STORAGE_BENCH") == "1":
    suffix = "_storage"
library = Path(__file__).resolve().parents[2] / "native/dist" / f"libztorrent_rust{suffix}.{ext}"
lib = c.CDLL(str(library))


class Buffer(c.Structure):
    _fields_ = [("data", c.c_void_p), ("len", c.c_size_t)]

    def unpack(self, code, binary=False):
        try:
            data = c.string_at(self.data, self.len) if self.len else b""
            if code:
                raise SessionError(code, data.decode())
            return data if binary else json.loads(data)
        finally:
            lib.zt_buffer_free(c.byref(self))


class SessionError(RuntimeError):
    def __init__(self, code, message):
        super().__init__(message)
        self.code = code


ptr = c.c_void_p
span = [ptr, c.c_size_t]
result = c.POINTER(Buffer)
lib.zt_session_open.argtypes = [*span, c.POINTER(ptr), result]
lib.zt_session_call.argtypes = [ptr, *span, *span, c.c_uint32, result]
for name, arg in [("zt_buffer_free", result), ("zt_session_close", ptr), ("zt_session_cancel", ptr)]:
    fn = getattr(lib, name)
    fn.argtypes = [arg]
    fn.restype = None


class PieceStore(c.Structure):
    """Adapter for a thread-safe object with read() and write() methods."""
    _read = c.CFUNCTYPE(c.c_int32, ptr, ptr, c.c_size_t, c.c_size_t, ptr, c.c_size_t)
    _write = c.CFUNCTYPE(c.c_int32, ptr, ptr, c.c_size_t, ptr, c.c_size_t)
    _fields_ = [("context", ptr), ("read", _read), ("write", _write)]

    def __init__(self, store):
        def read(_, swarm, index, offset, dst, size):
            try:
                data = store.read(c.string_at(swarm, 20), index, offset, size)
                if data is None:
                    return 1
                if not isinstance(data, bytes) or len(data) != size:
                    return -1
                c.memmove(dst, data, size)
                return 0
            except BaseException:
                return -1

        def write(_, swarm, index, src, size):
            try:
                store.write(c.string_at(swarm, 20), index, c.string_at(src, size))
                return 0
            except BaseException:
                return -1

        super().__init__(None, self._read(read), self._write(write))


class Session:
    def __init__(self, root, store=None, **config):
        self.handle = ptr()
        request = json.dumps(dict(config, root=os.path.abspath(root))).encode()
        out = Buffer()
        if store is None:
            code = lib.zt_session_open(request, len(request), c.byref(self.handle), c.byref(out))
        else:
            self._store = PieceStore(store)
            open_store = lib.zt_session_open_with_store
            open_store.argtypes = [*span, c.POINTER(PieceStore), c.POINTER(ptr), result]
            code = open_store(request, len(request), c.byref(self._store),
                              c.byref(self.handle), c.byref(out))
        out.unpack(code, binary=True)

    def call(self, op, payload=b"", timeout_ms=30000, **args):
        request = json.dumps(dict(args, op=op)).encode()
        out = Buffer()
        code = lib.zt_session_call(self.handle, request, len(request), payload, len(payload),
                                   timeout_ms, c.byref(out))
        return out.unpack(code, op in {"read", "metainfo", "resolve", "feed_item"})

    def cancel(self):
        lib.zt_session_cancel(self.handle)

    def close(self):
        lib.zt_session_close(self.handle)
        self.handle = ptr()

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()
