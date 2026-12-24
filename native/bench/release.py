"""Run file-backed comparisons against the published native and Node clients."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

NATIVE = Path(__file__).resolve().parents[1]
CLIENTS = ["rust-native", "node-rust", "rasterbar", "rasterbar-tuned", "node", "webtorrent", "rakshasa"]


def main():
    rakshasa = (NATIVE / "dist/rakshasa").resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="zt-release-") as directory:
        root = Path(directory)
        (root / "package.json").write_text(json.dumps({"private": True, "type": "module"}))
        subprocess.run(
            ["npm", "install", "--no-audit", "--no-fund", "--include=optional",
             "@z-torrent/node@0.2.0", "@z-torrent/native@0.1.0", "webtorrent@3.0.21"],
            cwd=root, check=True,
        )
        modules = root / "node_modules"
        node = root / "packages/node"
        node.mkdir(parents=True)
        (node / "dist").symlink_to(modules / "@z-torrent/node/dist")
        dist = root / "native/dist"
        dist.mkdir(parents=True)
        (dist / "rakshasa").symlink_to(rakshasa)
        addon = subprocess.check_output(
            ["node", "-p", "require('@z-torrent/native').addonPath"], cwd=root, text=True
        ).strip()
        for lib in Path(addon).parent.iterdir():
            if lib.name.endswith(".dylib") or ".so" in lib.suffixes:
                shutil.copy2(lib, dist / lib.name)
        for file in ("examples/session.py", "bench/run.py", "bench/managed.py",
                     "bench/rasterbar.py", "bench/node.mjs", "bench/clients.mjs"):
            target = root / "native" / file
            target.parent.mkdir(exist_ok=True)
            shutil.copy2(NATIVE / file, target)
        env = os.environ.copy()
        env.pop("ZTORRENT_NODE_ADDON", None)
        env["ZT_RUST_NATIVE_ONLY"] = "1"
        env.setdefault("INTEROP_PYTHON", str(NATIVE.parent / "node_modules/.interop-venv/bin/python"))
        subprocess.run(
            [sys.executable, root / "native/bench/run.py", "--engines", *CLIENTS,
             "--piece-kib", "256", *sys.argv[1:]], env=env, check=True,
        )


if __name__ == "__main__":
    main()
