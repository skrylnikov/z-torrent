"""Loopback checks for one half of the SSH datagram bridge."""
import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import sys
import time
import unittest


class BridgeTest(unittest.TestCase):
    def open_bridge(self, rtt=0, loss=0):
        proc = subprocess.Popen(
            [sys.executable, str(Path(__file__).with_name("rtc-bridge.py")), "127.0.0.1", "1"],
            env=dict(os.environ, ZT_RTC_ADD_RTT_MS=str(rtt), ZT_RTC_LOSS_PCT=str(loss)),
            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        )
        self.addCleanup(proc.stdout.close)
        self.addCleanup(proc.wait, timeout=3)
        self.addCleanup(proc.stdin.close)
        port, = json.loads(proc.stdout.readline())
        peer = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.addCleanup(peer.close)
        peer.settimeout(1)
        peer.sendto(b"hi", ("127.0.0.1", port))
        self.assertEqual(proc.stdout.read(5), struct.pack("!BH", 0, 2) + b"hi")
        return peer, proc.stdin

    def test_fragmented_frame_and_order(self):
        peer, stream = self.open_bridge(rtt=100)
        start = time.monotonic()
        stream.write(b"\x00\x00")
        stream.flush()
        stream.write(b"\x01a\x00\x00\x01b")
        stream.flush()
        self.assertEqual(peer.recv(10), b"a")
        self.assertGreaterEqual(time.monotonic() - start, 0.045)
        self.assertEqual(peer.recv(10), b"b")

    def test_all_packets_lost(self):
        peer, stream = self.open_bridge(loss=100)
        stream.write(b"\x00\x00\x01a")
        stream.flush()
        peer.settimeout(0.15)
        with self.assertRaises(socket.timeout):
            peer.recv(10)


if __name__ == "__main__":
    unittest.main()
