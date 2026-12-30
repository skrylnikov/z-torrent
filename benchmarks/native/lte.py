"""Synthetic, full-duplex LTE profiles for two local UDP endpoints."""
from collections import deque
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager, ExitStack
import random
import select
import socket
from threading import Event
import time


PROFILES = {
    "loopback": dict(down_mbps=0, up_mbps=0, rtt_ms=0, jitter_ms=0, loss_pct=0),
    "lte": dict(down_mbps=20, up_mbps=5, rtt_ms=60, jitter_ms=8, loss_pct=0.2),
    "lte-weak": dict(down_mbps=5, up_mbps=1, rtt_ms=110, jitter_ms=20, loss_pct=0.8),
}
PROFILES["lte-loss"] = dict(PROFILES["lte"], loss_pct=1.0)
PROFILES["lte-early"] = dict(PROFILES["lte-weak"], loss_pct=0, drop_down_packet=5)
PROFILES["lte-mtu"] = dict(PROFILES["lte"], mtu=1280)
PROFILES["lte-step"] = dict(PROFILES["lte"], extra_rtt_ms=140, event_ms=(450, 800))
PROFILES["lte-outage"] = dict(PROFILES["lte"], outage=True, event_ms=(450, 800))
PROFILES["lte-rate"] = dict(PROFILES["lte"], down_steps=[(350, 2), (1150, 10)])
HOST = "127.0.0.1"


class Direction:
    def __init__(self, mbps, profile, seed):
        self.rate = mbps * 125000 if mbps else float("inf")
        self.delay = profile["rtt_ms"] / 2000
        self.jitter = profile["jitter_ms"] / 1000
        self.loss = profile["loss_pct"] / 100
        self.mtu = profile.get("mtu")
        self.event = profile.get("event_ms")
        self.outage = profile.get("outage", False)
        self.extra_delay = profile.get("extra_rtt_ms", 0) / 2000
        self.random = random.Random(seed)
        self.timing = random.Random(seed + 1000000)
        self.change_at = 0
        self.lag = self.delay
        self.next = 0
        self.queue = deque()
        self.drop_packet = None
        self.utp_data = None
        self.rate_steps = ()
        self.queue_ms = None
        self.stats = dict(packets=0, dropped=0, overflow=0, delivered_bytes=0)

    def enqueue(self, packet, now, elapsed=0):
        self.stats["packets"] += 1
        if self.utp_data is not None and len(packet) >= 20 and packet[0] == 1:  # ST_DATA, v1
            self.utp_data.append((packet[16:18], elapsed))
        affected = self.event and self.event[0] <= elapsed * 1000 < self.event[1]
        if (affected and self.outage) or (self.mtu and len(packet) + 28 > self.mtu):
            self.stats["dropped"] += 1
            return
        # Nearby packets see the same radio delay. Pace departures even when it falls.
        if now >= self.change_at:
            self.lag = self.delay + self.timing.uniform(-self.jitter, self.jitter)
            self.change_at = now + 0.1
        arrival = now + self.lag + (self.extra_delay if affected else 0)
        # Bound queued airtime so an overloaded video cannot build an unlimited backlog.
        if self.next - arrival > 0.25:
            self.stats["overflow"] += 1
            return
        if self.queue_ms is not None:
            self.queue_ms.append(max(0, self.next - arrival) * 1000)
        self.next = max(arrival, self.next)
        remaining = len(packet)
        for at_ms, mbps in self.rate_steps:
            boundary = now - elapsed + at_ms / 1000
            available = max(0, boundary - self.next) * self.rate
            if remaining <= available:
                break
            remaining -= available
            self.next = max(self.next, boundary)
            self.rate = mbps * 125000
            self.rate_steps = self.rate_steps[1:]
        self.next += remaining / self.rate
        if self.stats["packets"] == self.drop_packet or self.random.random() < self.loss:
            self.stats["dropped"] += 1
            return
        self.queue.append((self.next, packet))


class Relay:
    def __init__(self, name, seed, sockets):
        self.name, self.seed = name, seed
        self.sockets = sockets
        self.ports = [sock.getsockname()[1] for sock in sockets]
        self.peers = [None, None]
        self.trace = None
        profile = PROFILES[name]
        self.links = [Direction(profile[key], profile, 2 * seed + i)
                      for i, key in enumerate(("down_mbps", "up_mbps"))]
        self.links[0].drop_packet = profile.get("drop_down_packet")
        self.links[0].rate_steps = profile.get("down_steps", ())
        self.stop = Event()

    def run(self):
        start = None
        while not self.stop.is_set():
            now = time.monotonic()
            timeout = 0.05
            for i, link in enumerate(self.links):
                dest = self.peers[1 - i]
                if not dest:
                    continue
                while link.queue and link.queue[0][0] <= now:
                    _, packet = link.queue.popleft()
                    if self.trace is not None and len(self.trace) < 512:
                        self.trace.append((time.monotonic(), i, packet))
                    self.sockets[1 - i].sendto(packet, dest)
                    link.stats["delivered_bytes"] += len(packet)
                if link.queue:
                    timeout = min(timeout, link.queue[0][0] - now)
            for sock in select.select(self.sockets, [], [], timeout)[0]:
                packet, addr = sock.recvfrom(65536)
                i = self.sockets.index(sock)
                if addr[0] != HOST or self.peers[i] not in (None, addr):
                    continue
                self.peers[i] = addr
                now = time.monotonic()
                if start is None:
                    start = now
                self.links[i].enqueue(packet, now, now - start)

    def report(self):
        down, up = (link.stats.copy() for link in self.links)
        if not down["delivered_bytes"] or not up["delivered_bytes"]:
            raise RuntimeError("no bidirectional traffic through LTE relay")
        return dict(profile=self.name, seed=self.seed, **PROFILES[self.name], down=down, up=up)


@contextmanager
def relay(name, seed, ports=(0, 0)):
    if not name:
        yield None
        return
    with ExitStack() as stack:
        sockets = [stack.enter_context(socket.socket(socket.AF_INET, socket.SOCK_DGRAM))
                   for _ in range(2)]
        for sock, port in zip(sockets, ports, strict=True):
            sock.bind((HOST, port))
        link = Relay(name, seed, sockets)
        pool = stack.enter_context(ThreadPoolExecutor(1))
        task = pool.submit(link.run)
        try:
            yield link
        finally:
            link.stop.set()
            task.result()
