"""Print public IPv4 bootstrap contacts from a Z-Torrent DHT cache."""

import ipaddress
import json
from pathlib import Path
import random
import sys


def contacts(path: Path) -> list[str]:
    with path.open(encoding="utf-8") as source:
        buckets = json.load(source)["table"]["buckets"]["data"]
    result = set()
    for bucket in buckets:
        for node in bucket["data"].get("Leaf", {}).get("nodes", []):
            if node.get("errors_in_a_row"):
                continue
            host, _, port = node["addr"].rpartition(":")
            try:
                address = ipaddress.IPv4Address(host)
                if address.is_global and not address.is_multicast and 0 < int(port) <= 65535:
                    result.add(f"{address}:{int(port)}")
            except ValueError:
                continue
    return random.sample(sorted(result), min(len(result), 12))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("Usage: python3 dht-contacts.py /path/to/resume/dht.json")
    nodes = contacts(Path(sys.argv[1]))
    if not nodes:
        sys.exit("No usable public IPv4 contacts in the DHT cache")
    print(",".join(nodes))
