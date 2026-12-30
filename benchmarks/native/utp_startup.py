"""Reconstruct the initial plaintext BitTorrent exchange on our local µTP relay."""
import struct


def ordered_data(trace, direction, times):
    # SYN consumes one sequence number. The seed's STATE advertises its first DATA.
    expected = None
    pending = {}
    for ms, side, packet in trace:
        if side != direction:
            continue
        kind = packet[0] >> 4
        seq = int.from_bytes(packet[16:18], "big")
        if expected is None and kind == (4 if side else 2):
            expected = (seq + side) % 65536
            times["syn_at_seed" if side else "syn_ack"] = ms
        if kind != 0 or expected is None or (seq - expected) % 65536 >= 32768:
            continue
        pos, extension = 20, packet[1]
        while extension:
            extension, size = packet[pos:pos+2]
            pos += 2 + size
        pending[seq] = packet[pos:]
        while expected in pending:
            yield ms, pending.pop(expected)
            expected = (expected + 1) % 65536


def startup_ms(trace, start, piece):
    """Cumulative delivery times. Missing milestones stay absent on short captures."""
    events = [(round((at - start) * 1000, 2), side, data) for at, side, data in trace]
    times = {}
    for side in (0, 1):
        buf = bytearray()
        handshake = True
        blocks = {}
        contiguous = 0
        for ms, payload in ordered_data(events, side, times):
            buf.extend(payload)
            if handshake:
                if len(buf) < 68:
                    continue
                assert buf[:20] == b"\x13BitTorrent protocol"
                times["hello_at_seed" if side else "handshake"] = ms
                del buf[:68]
                handshake = False
            while len(buf) >= 4:
                end = 4 + int.from_bytes(buf[:4], "big")
                if not side and end > 13 and len(buf) > 13 and buf[4] == 7:
                    times.setdefault("first_payload", ms)
                if len(buf) < end:
                    break
                tag = buf[4] if end > 4 else None
                if side and tag == 2:
                    times.setdefault("interested_at_seed", ms)
                elif side and tag == 6:
                    times.setdefault("request_at_seed", ms)
                elif not side and tag == 1:
                    times.setdefault("unchoke", ms)
                elif not side and tag == 7:
                    times.setdefault("first_block", ms)
                    index, offset = struct.unpack_from("!II", buf, 5)
                    if index == 0 and end > 13 and contiguous <= offset < piece:
                        blocks[offset] = end - 13
                        while contiguous in blocks:
                            contiguous += blocks.pop(contiguous)
                        if contiguous == piece:
                            times["first_piece"] = ms
                del buf[:end]
    return dict(sorted(times.items(), key=lambda event: event[1]))
