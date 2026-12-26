"""One disturbance per transfer. The netem supervisor owns the isolated loopback."""
import asyncio
import time


class Stress:
    def __init__(self, event, writers, offline, caps):
        self.event = event
        self.loop = asyncio.get_running_loop()
        self.writers = writers
        self.offline = offline
        self.caps = caps
        self.start = self.end = None
        self.samples = []
        self.last = self.gap = 0
        self.received = 0

    async def disconnect(self):
        for writer, index in list(self.writers.items()):
            if self.caps[index] >= 6:
                self.offline.add(index)
                writer.transport.abort()
        if not self.offline:
            raise RuntimeError("no fast seeds connected")

    def change(self, action):
        print("ZT:" + action, flush=True)
        if input() != "applied":
            raise RuntimeError("netem failed to acknowledge change")

    def observe(self, origin, elapsed, live, received, progress, done):
        if received != self.received:
            if self.start is not None:
                self.gap = max(self.gap, elapsed - max(self.start, self.last))
            self.received, self.last = received, elapsed
        if not self.samples or elapsed >= self.samples[-1][0] + 0.1 or done:
            self.samples.append([round(elapsed, 4), live, received, progress])
        if self.start is None and elapsed >= 4:
            if self.event == "disconnect":
                asyncio.run_coroutine_threadsafe(self.disconnect(), self.loop).result(5)
            elif self.event != "control":
                self.change(self.event)
            self.start = time.monotonic() - origin
        elif self.start is not None and self.end is None and elapsed >= self.start + 4:
            if self.event not in ("control", "disconnect"):
                self.change("restore")
            self.end = time.monotonic() - origin
        if done and self.end is None:
            raise RuntimeError("transfer too short for disturbance")

    def result(self):
        return dict(start=self.start, end=self.end, dropped=len(self.offline),
                    max_gap_ms=round(self.gap * 1000), samples=self.samples)
