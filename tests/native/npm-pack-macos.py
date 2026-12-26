"""Compatibility entry for the original macOS smoke test."""
import subprocess
import sys
from pathlib import Path

scripts = Path(__file__).resolve().parents[2] / "bindings/node"
for name in ("pack.py", "smoke.py"):
    subprocess.run([sys.executable, scripts / name], check=True)
