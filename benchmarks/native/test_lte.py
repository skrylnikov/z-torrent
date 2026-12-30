"""Packet scheduling and loopback checks for the streaming benchmark."""
import socket
import struct
import time
import unittest

from lte import Direction, HOST, PROFILES, Relay, relay
from utp import percentiles, retries
from utp_startup import startup_ms


class LteTest(unittest.TestCase):
    def test_queue_percentiles(self):
        self.assertEqual(percentiles(range(100, 0, -1)), dict(p50=50, p95=95, p99=99))

    def test_packet_straddles_rate_changes(self):
        down, up = Relay("lte-rate", 1, []).links
        down.delay = down.jitter = down.loss = 0
        down.queue_ms = []
        down.enqueue(bytes(2750), .349, .349)
        self.assertAlmostEqual(down.next, .351)
        down.enqueue(bytes(250), .349, .349)
        self.assertAlmostEqual(down.next, .352)
        self.assertAlmostEqual(down.queue_ms[-1], 2)
        down.enqueue(bytes(1500), 1.149, 1.149)
        self.assertAlmostEqual(down.next, 1.151)
        self.assertFalse(up.rate_steps)

    def test_early_loss_and_retries_before_shaping(self):
        down, up = Relay("lte-early", 1, []).links
        down.utp_data = []
        for i, seq in enumerate([65532, 65533, 65534, 65535, 0, 1, 0, 0]):
            data = struct.pack("!BB14xHH", 1, 0, seq, 0)
            for link in (down, up):
                link.enqueue(data, i / 10, i / 10)
        down.enqueue(struct.pack("!BB14xHH", 33, 0, 0, 0), 1, 1)
        self.assertEqual((down.stats["dropped"], up.stats["dropped"]), (1, 0))
        self.assertEqual(retries(down.utp_data), [200, 100])

    def test_mtu_includes_ipv4_and_udp_headers(self):
        link = Direction(20, dict(PROFILES["lte-mtu"], loss_pct=0), 1)
        link.enqueue(bytes(1252), 0)
        link.enqueue(bytes(1253), 0)
        self.assertEqual(len(link.queue), 1)
        self.assertEqual(link.stats["dropped"], 1)

    def test_radio_events_end_at_800_ms(self):
        for profile in ("lte-step", "lte-outage"):
            link = Direction(0, dict(PROFILES[profile], jitter_ms=0, loss_pct=0), 1)
            for t in (0.44, 0.45, 0.80):
                link.enqueue(b"x", t, t)
            self.assertEqual([round(due * 1000) for due, _ in link.queue],
                             [470, 550, 830] if profile == "lte-step" else [470, 830])
            self.assertEqual(link.stats["dropped"], int(profile == "lte-outage"))

    def test_startup_reassembles_across_wrap_loss_and_duplicates(self):
        def packet(kind, seq, payload=b""):
            return struct.pack("!BB14xH2x", kind << 4 | 1, 0, seq) + payload

        hello = b"\x13BitTorrent protocol" + bytes(48)
        unchoke = struct.pack("!IB", 1, 1)
        request = struct.pack("!IBIII", 13, 6, 0, 0, 4)
        block = struct.pack("!IBII", 13, 7, 0, 0) + b"opus"
        trace = [
            (1, 1, packet(4, 7)),
            (2, 0, packet(2, 65535)),
            (3, 1, packet(0, 8, hello)),
            (4, 0, packet(0, 65535, hello + unchoke)),
            (5, 1, packet(0, 9, request)),
            (6, 0, packet(0, 0, block[:14])),
            (7, 0, packet(0, 0, block[:14])),
            (8, 0, packet(0, 2, block[15:])),
            (9, 0, packet(0, 1, block[14:15])),
        ]
        times = startup_ms(trace, 0, 4)
        self.assertEqual(times["handshake"], 4000)
        self.assertEqual(times["unchoke"], 4000)
        self.assertEqual(times["request_at_seed"], 5000)
        self.assertEqual(times["first_payload"], 6000)
        self.assertEqual(times["first_piece"], 9000)
        self.assertNotIn("first_piece", startup_ms(trace[:-1], 0, 4))

        tail = struct.pack("!IBII", 13, 7, 0, 4) + b"tail"
        reversed_blocks = trace[:5] + [
            (6, 0, packet(0, 0, tail + tail)),
            (7, 0, packet(0, 1, block)),
        ]
        self.assertEqual(startup_ms(reversed_blocks, 0, 8)["first_piece"], 7000)

    def test_pacing_and_bounded_queue(self):
        profile = dict(PROFILES["lte"], jitter_ms=0, loss_pct=0)
        link = Direction(1, profile, 1)
        for _ in range(40):
            link.enqueue(bytes(1250), 0)
        self.assertAlmostEqual(link.queue[0][0], 0.04)
        self.assertAlmostEqual(link.queue[1][0], 0.05)
        self.assertGreater(link.stats["overflow"], 0)
        self.assertEqual(len(link.queue) + link.stats["overflow"], 40)

    def test_seeded_loss_and_jitter(self):
        def trace(seed):
            link = Direction(5, PROFILES["lte-weak"], seed)
            for i in range(1000):
                link.enqueue(b"x", i)
            return link.stats["dropped"], [due % 1 for due, _ in link.queue]

        drops, delays = trace(42)
        self.assertEqual(trace(42), (drops, delays))
        self.assertNotEqual(trace(43), (drops, delays))
        self.assertGreater(drops, 0)
        self.assertTrue(0.035 <= min(delays) < 0.055 < max(delays) < 0.076)

    def test_round_trip(self):
        with relay("lte", 1) as link, socket.socket(type=socket.SOCK_DGRAM) as seed, \
                socket.socket(type=socket.SOCK_DGRAM) as client:
            seed.bind((HOST, 0))
            seed.settimeout(2)
            client.settimeout(2)
            link.peers[0] = seed.getsockname()
            start = time.monotonic()
            client.sendto(b"get", (HOST, link.ports[1]))
            request, peer = seed.recvfrom(10)
            self.assertEqual(request, b"get")
            seed.sendto(b"data", peer)
            self.assertEqual(client.recv(10), b"data")
            self.assertGreaterEqual(time.monotonic() - start, 0.044)
        report = link.report()
        self.assertEqual(report["down"]["delivered_bytes"], 4)
        self.assertEqual(report["up"]["delivered_bytes"], 3)


if __name__ == "__main__":
    unittest.main()
