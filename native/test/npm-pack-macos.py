"""Compatibility entry for the original macOS smoke test."""
import subprocess
import sys
from pathlib import Path

scripts = Path(__file__).resolve().parents[1] / "npm"
for name in ("pack.py", "smoke.py"):
    subprocess.run([sys.executable, scripts / name], check=True)
