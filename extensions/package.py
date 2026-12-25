"""Stage optional offline ZIP and individual release files for the native build."""
from hashlib import sha256
from pathlib import Path
import platform
from zipfile import ZipFile, ZIP_DEFLATED

target = Path(__file__).parent / 'target'
release = target / 'release'
system = platform.system().lower()
arch = platform.machine().lower()
platform_id = f"{'macos' if system == 'darwin' else system}-" + {
    'arm64': 'aarch64', 'amd64': 'x86_64'
}.get(arch, arch)
host = 'ztorrent-extension-host' + ('.exe' if system == 'windows' else '')
files = (host, 'transmission.zext', 'media-player.zext', 'disk-analyzer.zext', 'ratio-monitor.zext', 'torrent-dashboard.zext', 'auto-cleaner.zext', 'watch-folder.zext')
assets = target / 'assets'
assets.mkdir(exist_ok=True)
with ZipFile(target / f'extension-assets-{platform_id}.zip', 'w', ZIP_DEFLATED) as archive:
    for name in files:
        archive.write(release / name, 'extension-assets/' + name)
with (assets / 'SHA256SUMS').open('w') as sums:
    for name in files:
        data = (release / name).read_bytes()
        filename = name if name != host else f'{host}-{platform_id}'
        (assets / filename).write_bytes(data)
        print(sha256(data).hexdigest(), filename, sep='  ', file=sums)
