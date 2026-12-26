"""Produce a loader and one host-specific npm tarball. Never publish or change dist binaries."""
import argparse
import json
import shutil
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
NATIVE = HERE.parents[1] / "native"
LOADER = HERE / "loader"
META = json.loads((LOADER / "package.json").read_text())


def run(*args, cwd=HERE):
    return subprocess.check_output(args, cwd=cwd, text=True).strip()


def host_package():
    return run("node", "-p", "require('./loader/platform.cjs')(process.platform,process.arch)")


def manifest(name):
    version = META["version"]
    if META["optionalDependencies"][name] != version:
        raise ValueError(f"{name} must be pinned to {version}")
    system, cpu, *abi = name.removeprefix("@z-torrent/native-").split("-")
    result = {k: META[k] for k in ("author", "license", "engines", "repository", "publishConfig")}
    result.update(name=name, version=version, os=[system], cpu=[cpu], main="ztorrent.node",
                  description=f"Z-Torrent Rust Node-API binary for {system} {cpu}")
    if abi:
        result["libc"] = ["glibc" if abi == ["gnu"] else "musl"]
    return result


def macos(folder):
    openssl = Path(run("brew", "--prefix", "openssl@3"))
    shutil.copyfile(openssl / "LICENSE.txt", folder / "LICENSE-OpenSSL")
    for name in ("libssl.3.dylib", "libcrypto.3.dylib"):
        shutil.copyfile(openssl / "lib" / name, folder / name)
    for file in folder.glob("*.dylib"):
        edits = ["-id", "@rpath/" + file.name]
        for line in run("otool", "-L", file).splitlines()[2:]:
            dep = line.split(" (compatibility")[0].strip()
            if dep.startswith(("/usr/lib/", "/System/")):
                continue
            local = folder / Path(dep).name
            if not local.is_file():
                raise RuntimeError(f"Unbundled dependency: {dep}")
            edits.extend(["-change", dep, "@loader_path/" + local.name])
        run("install_name_tool", *edits, file)
        run("codesign", "-f", "-s", "-", file)


def linux(folder):
    shutil.copyfile(HERE / "LICENSE-OpenSSL", folder / "LICENSE-OpenSSL")
    dependencies = run("ldd", folder / "libdatachannel.so.0.24").splitlines()
    for name in ("libssl.so.3", "libcrypto.so.3"):
        path = next(line.split()[2] for line in dependencies if line.strip().startswith(name + " =>"))
        shutil.copyfile(path, folder / name)
    for file in [folder / "ztorrent.node", *folder.glob("*.so*")]:
        run("patchelf", "--set-rpath", "$ORIGIN", file)
        for dep in run("patchelf", "--print-needed", file).splitlines():
            if "/" in dep:
                raise RuntimeError(f"Nonportable dependency: {dep}")


def pack(folder, out):
    name = run("npm", "pack", "--offline", "--ignore-scripts", "--silent",
               "--pack-destination", out, cwd=folder)
    return out / name


def build(out, expected):
    name = host_package()
    if expected and expected != name:
        raise ValueError(f"Expected {expected}, detected {name}")
    meta = manifest(name)
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        (folder / "package.json").write_text(json.dumps(meta, indent=2) + "\n")
        shutil.copyfile(LOADER / "LICENSE", folder / "LICENSE")
        shutil.copyfile(NATIVE.parent / "crates/engine/ztorrent.h", folder / "ztorrent.h")
        shutil.copyfile(NATIVE / "SESSION.md", folder / "SESSION.md")
        shutil.copyfile(NATIVE / ".deps/libdatachannel-LICENSE", folder / "LICENSE-libdatachannel")
        (folder / "README.md").write_text(
            f"# {name}\n\nInstall @z-torrent/native to select this package automatically.\n\n"
            "Includes [libdatachannel 0.24.2 with submodules]"
            "(https://github.com/paullouisageneau/libdatachannel/tree/v0.24.2) and OpenSSL 3.\n"
        )
        darwin = meta["os"] == ["darwin"]
        rust = "libztorrent_rust_native." + ("dylib" if darwin else "so")
        rtc = "libdatachannel.0.dylib" if darwin else "libdatachannel.so.0.24"
        for file in ("ztorrent.node", rust, rtc):
            shutil.copyfile(NATIVE / "dist" / file, folder / file)
        (macos if darwin else linux)(folder)
        print(pack(folder, out))
    print(pack(LOADER, out))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=NATIVE / "dist/npm")
    parser.add_argument("--expected")
    args = parser.parse_args()
    build(args.out.resolve(), args.expected)
