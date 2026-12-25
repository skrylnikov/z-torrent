"""Pack an ABI v1 manifest and Wasm module into a portable Z-Torrent extension."""
import argparse
import json
from pathlib import Path
from zipfile import ZipFile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('manifest', type=Path)
    parser.add_argument('module', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    if args.output.suffix != '.zext':
        parser.error('expected a .zext output path')
    if args.manifest.stat().st_size > 4096 or args.module.stat().st_size > 8 << 20:
        parser.error('manifest or module exceeds host limits')
    manifest = json.loads(args.manifest.read_bytes())
    if not isinstance(manifest, dict) or manifest.get('abi') != 1:
        parser.error('expected ABI 1')
    if manifest.get('panel') and (manifest.get('permissions') != ['torrents.read']
                                  or manifest.get('transport') != 'json'):
        parser.error('panels require read-only JSON transport')
    module = args.module.read_bytes()
    if not module.startswith(b'\x00asm\x01\x00\x00\x00'):
        parser.error('expected a WebAssembly core module')
    with ZipFile(args.output, 'w') as archive:
        archive.write(args.manifest, 'manifest.json')
        archive.writestr('extension.wasm', module)


if __name__ == '__main__':
    main()
