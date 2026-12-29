"""Install packed binaries through a disposable registry serving only loopback."""
import argparse
import base64
import hashlib
import json
import os
import shutil
import subprocess
import tarfile
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import unquote, urlsplit

from pack import HERE, META, NATIVE, host_package, manifest, pack


def smoke(root, archives, manager):
    os.environ["npm_config_cache"] = str(root / "cache")
    os.environ.pop("ZTORRENT_NODE_ADDON", None)
    os.environ["NPM_CONFIG_USERCONFIG"] = str(root / "empty.npmrc")
    # Isolate the actual native entry and optional peer from unrelated JS dependencies.
    client = root / "client"
    node = NATIVE.parent / "packages/node"
    adapter = NATIVE / "dist/adapter/native.js"
    if adapter.is_file():
        (client / "dist").mkdir(parents=True)
        shutil.copyfile(adapter, client / "dist/native.js")
    else:
        subprocess.run(["node", "bindings/node/smoke-adapter.mjs", client / "dist"],
                       cwd=NATIVE.parent, check=True)
    config = json.loads((node / "package.json").read_text())
    for key in ("dependencies", "devDependencies", "optionalDependencies", "scripts"):
        config.pop(key)
    (client / "package.json").write_text(json.dumps(config))
    target = host_package()
    version = META["version"]
    packages = {name: manifest(name) for name in META["optionalDependencies"]}
    packages[META["name"]] = META
    files = {name: archives / f"{name[1:].replace('/', '-')}-{version}.tgz"
             for name in (target, META["name"])}
    for name, archive_path in files.items():
        with tarfile.open(archive_path) as packed:
            actual = json.load(packed.extractfile("package/package.json"))
            for key, value in packages[name].items():
                if key != "publishConfig" and actual.get(key) != value:
                    raise RuntimeError(f"{archive_path}: unexpected {key}")
            packages[name] = actual
    requested = set()

    class Registry(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            path = unquote(urlsplit(self.path).path).lstrip("/")
            if path in packages:
                info = packages[path]
                dist = {"tarball": f"{url}/files/{path}"}
                if path in files:
                    digest = hashlib.sha512(files[path].read_bytes()).digest()
                    dist["integrity"] = "sha512-" + base64.b64encode(digest).decode()
                payload = json.dumps({
                    "name": path, "dist-tags": {"latest": version},
                    "time": {version: "2020-01-01T00:00:00.000Z"},
                    "versions": {version: dict(info, dist=dist)},
                }).encode()
                kind = "application/json"
            elif path.startswith("files/") and path[6:] in files:
                requested.add(path[6:])
                payload = files[path[6:]].read_bytes()
                kind = "application/octet-stream"
            else:
                return self.send_error(404)
            self.send_response(200)
            self.send_header("Content-Type", kind)
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

    archive = pack(client, root)
    with ThreadingHTTPServer(("127.0.0.1", 0), Registry) as server:
        url = f"http://127.0.0.1:{server.server_port}"
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            for omit in (False, True):
                app = root / ("missing" if omit else "installed")
                app.mkdir()
                (app / ".npmrc").write_text(f"@z-torrent:registry={url}/\nregistry={url}/\n")
                (app / "package.json").write_text(json.dumps({
                    "name": "local-check", "private": True, "type": "module",
                    "dependencies": {"@z-torrent/node": archive.as_uri(), "@z-torrent/native": version},
                }))
                shutil.copyfile(HERE / "smoke.mjs", app / "check.mjs")
                args = [manager, "install", "--ignore-scripts", "--registry", url]
                if manager == "npm":
                    args += ["--no-audit", "--no-fund", "--fetch-retries=0"]
                    if omit:
                        args.append("--omit=optional")
                else:
                    args += ["--store-dir", str(root / "store")]
                    if omit:
                        args.append("--no-optional")
                subprocess.run(args, cwd=app, timeout=90, check=True)
                subprocess.run(["node", "check.mjs", "missing" if omit else target],
                               cwd=app, timeout=25, check=True)
            if target not in requested:
                raise RuntimeError("Platform tarball was not installed from the test registry")
        finally:
            server.shutdown()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=NATIVE / "dist/npm")
    parser.add_argument("--manager", choices=["npm", "pnpm"], default="npm")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        smoke(Path(tmp), args.out.resolve(), args.manager)
