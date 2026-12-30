"""Time a non-seekable libopusfile reader up to its first 100 ms of stereo PCM."""
import ctypes as c
from ctypes.util import find_library
import os
import time

library = os.environ.get("OPUSFILE_LIBRARY") or find_library("opusfile")
if not library:
    raise RuntimeError("Install libopusfile or set OPUSFILE_LIBRARY to its shared library")
opus = c.CDLL(library)
Read = c.CFUNCTYPE(c.c_int, c.c_void_p, c.c_void_p, c.c_int)


class Callbacks(c.Structure):
    _fields_ = [("read", Read), ("seek", c.c_void_p), ("tell", c.c_void_p), ("close", c.c_void_p)]


opus.op_open_callbacks.argtypes = [c.c_void_p, c.POINTER(Callbacks), c.c_void_p, c.c_size_t,
                                   c.POINTER(c.c_int)]
opus.op_open_callbacks.restype = c.c_void_p
opus.op_read_float_stereo.argtypes = [c.c_void_p, c.POINTER(c.c_float), c.c_int]
opus.op_free.argtypes = [c.c_void_p]
opus.op_free.restype = None


def decode(session, tid, chunk_size):
    offset = 0
    pending = b""
    failure = None
    first_read = None

    @Read
    def read(_, dst, size):
        nonlocal pending, offset, failure, first_read
        try:
            if not pending and size:
                pending = session.call("read", id=tid, file=0, offset=offset, length=chunk_size)
                if offset == 0:
                    first_read = time.monotonic()
                offset += len(pending)
            n = min(size, len(pending))
            c.memmove(dst, pending, n)
            pending = pending[n:]
            return n
        except Exception as error:
            failure = error
            return -1

    callbacks = Callbacks(read)
    error = c.c_int()
    decoder = opus.op_open_callbacks(None, callbacks, None, 0, c.byref(error))
    if not decoder:
        raise RuntimeError(f"Opening Opus failed: {error.value}") from failure
    try:
        pcm = (c.c_float * (5760 * 2))()
        frames = 0
        while frames < 4800:
            n = opus.op_read_float_stereo(decoder, pcm, len(pcm))
            if n <= 0:
                raise RuntimeError(f"Decoding Opus failed: {n}") from failure
            frames += n
        assert any(pcm[:n*2]), "Silent test tone"
        return offset, first_read
    finally:
        opus.op_free(decoder)
