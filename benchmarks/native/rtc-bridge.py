"""Carry benchmark datagrams between two local peers over SSH stdin/stdout."""
from collections import deque
import ipaddress
import json
import os
from pathlib import Path
import random
import select
import shlex
import socket
import struct
import subprocess
import sys
import time


def bridge(address, count, remote=None):
    if not 1 <= count <= 8:
        raise ValueError("expected 1–8 peers")
    address = str(ipaddress.IPv4Address(address))
    channels = [socket.socket(socket.AF_INET, socket.SOCK_DGRAM) for _ in range(count)]
    sources = [None] * count
    for channel in channels:
        channel.bind((address, 0))
    ports = [s.getsockname()[1] for s in channels]
    if remote:
        reader, writer = remote.stdout, remote.stdin
        print(json.dumps([ports, json.loads(reader.readline())]), flush=True)
    else:
        reader, writer = sys.stdin.buffer, sys.stdout.buffer
        print(json.dumps(ports), flush=True)
    delay = float(os.getenv("ZT_RTC_ADD_RTT_MS", "0")) / 2000
    loss = float(os.getenv("ZT_RTC_LOSS_PCT", "0")) / 100
    if not (0 <= delay <= 1 and 0 <= loss <= 1):
        raise ValueError("invalid bridge delay or loss")
    rng = random.Random(42 if remote else 43)
    deliveries = deque()
    pending = bytearray()
    inputs = [reader, *channels]
    if remote:
        inputs.append(sys.stdin)
    while True:
        while deliveries and deliveries[0][0] <= time.monotonic():
            _, i, packet = deliveries.popleft()
            channels[i].sendto(packet, sources[i])
        timeout = max(0, deliveries[0][0] - time.monotonic()) if deliveries else 90
        ready, _, _ = select.select(inputs, [], [], timeout)
        if (not ready and not deliveries) or sys.stdin in ready:
            return
        for stream in ready:
            if stream == reader:
                block = reader.read1(65536)
                if not block:
                    return
                pending.extend(block)
                while len(pending) >= 3:
                    i, size = struct.unpack_from("!BH", pending)
                    if len(pending) < size + 3:
                        break
                    if sources[i] and not (loss and rng.random() < loss):
                        packet = pending[3:3+size]
                        if delay:
                            deliveries.append((time.monotonic() + delay, i, packet))
                        else:
                            channels[i].sendto(packet, sources[i])
                    del pending[:3+size]
            else:
                i = channels.index(stream)
                packet, source = stream.recvfrom(65536)
                if source[0] != address or (sources[i] and source != sources[i]):
                    continue
                sources[i] = source
                writer.write(struct.pack("!BH", i, len(packet)) + packet)
                writer.flush()


if __name__ == "__main__":
    if len(sys.argv) == 3:
        bridge(sys.argv[1], int(sys.argv[2]))
    else:
        host, address, count = sys.argv[1:]
        command = shlex.join([
            "env",
            "ZT_RTC_ADD_RTT_MS=" + os.getenv("ZT_RTC_ADD_RTT_MS", "0"),
            "ZT_RTC_LOSS_PCT=" + os.getenv("ZT_RTC_LOSS_PCT", "0"),
            "python3", "-c", Path(__file__).read_text(), address, count,
        ])
        with subprocess.Popen(["ssh", "-T", "-o", "BatchMode=yes", "--", host, command],
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
            bridge("127.0.0.1", int(count), proc)
