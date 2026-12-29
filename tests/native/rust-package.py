"""Build the verified Cargo archive and run its API tests in an external project."""
import os
import shutil
import subprocess
import tempfile
import tomllib
from pathlib import Path

crate = Path(__file__).resolve().parents[2] / "crates/engine"
package = tomllib.loads((crate / "Cargo.toml").read_text())["package"]
target = Path(os.environ.get("CARGO_TARGET_DIR", crate / "target")).resolve()
env = dict(os.environ, CARGO_TARGET_DIR=str(target))
subprocess.run(
    ["cargo", "package", "--locked", "--allow-dirty"], cwd=crate, env=env, check=True
)
verified = target / "package" / f"{package['name']}-{package['version']}"
with tempfile.TemporaryDirectory(prefix="zt-consumer-") as tmp:
    app = Path(tmp)
    shutil.copytree(verified, app / "vendor")
    shutil.copyfile(verified / "Cargo.lock", app / "Cargo.lock")
    (app / "Cargo.toml").write_text("""
[package]
name = "zt-consumer"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
ztorrent-rust = { path = "vendor" }
tokio = { version = "1", features = ["macros", "rt-multi-thread", "time", "net"] }
rand = "0.9"

[dev-dependencies]
futures = "0.3"
hex = "0.4"
librqbit-core = { version = "9.1.0", default-features = false, features = ["sha1-ring"] }
sha1 = "0.11"

[[test]]
name = "client"
path = "vendor/tests/client.rs"
""")
    subprocess.run(["cargo", "test", "--test", "client"], cwd=app, env=env, check=True)
