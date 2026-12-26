"""Prepare the Windows cross-build without changing the Cargo registry or native builds."""
from pathlib import Path
import json
import shutil
import subprocess
import sys
import zipfile

root = Path(__file__).resolve().parent
target = 'x86_64-pc-windows-gnu'
metadata = json.loads(subprocess.check_output(
    ['cargo', 'metadata', '--locked', '--format-version', '1', '--filter-platform', target], cwd=root))
renderer, = [pkg for pkg in metadata['packages'] if pkg['name'] == 'gpui_renderer_d3d11']
if renderer['version'] != '0.3.0':
    raise SystemExit('Review GPUI shader integration for the new version')
src = Path(renderer['manifest_path']).parent
if sys.argv[1:] == ['--package']:
    exe = Path(metadata['target_directory']) / target / 'debug/z-torrent-desktop.exe'
    binary = exe.read_bytes()
    assets, = [pkg for pkg in metadata['packages'] if pkg['name'] == 'gpui-kit-assets']
    icons = Path(assets['manifest_path']).parent / 'assets/icons'
    for name in ('inbox', 'search', 'plus', 'pause', 'arrow-up'):
        if (icons / f'{name}.svg').read_bytes() not in binary:
            raise SystemExit(f'Missing embedded GPUI icon: {name}')
    source = (src / 'src/shaders.hlsl').read_bytes()
    if not source or source not in binary or b'D3DCompile\0' not in binary:
        raise SystemExit('Missing GPUI runtime shaders. Rebuild with target/preview.toml.')
    output = root / 'target/dist/x64-preview/Z-Torrent-windows-x64-preview3.zip'
    output.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(output, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=3) as archive:
        archive.writestr(exe.name, binary)
        archive.write(root.parents[1] / 'crates/engine/LICENSE', 'LICENSE')
        archive.write(src / 'LICENSE-APACHE', 'GPUI-LICENSE-APACHE')
        archive.writestr('NOTICE.txt', 'GPUI renderer 0.3.0 modified to compile embedded HLSL using D3DCompile on Windows.')
    print(output)
    sys.exit(0)

dest = root / 'target' / 'preview-renderer'
shutil.copytree(src, dest, dirs_exist_ok=True)
path = dest / 'src/directx_renderer.rs'
code = path.read_text()
start = code.index('    macro_rules! compiled_shader')
end = code.index('    pub(crate) fn shader_bytes', start)
path.write_text(code[:start] + (root / 'windows-shaders.rs').read_text() + code[end:])
config = root / 'target' / 'preview.toml'
config.write_text('paths = [' + json.dumps(str(dest)) + ']\n')

# Cargo paths overrides leave the lockfile and cached upstream crate intact.
print(f'Use cargo --config {config} for the Windows preview.')
