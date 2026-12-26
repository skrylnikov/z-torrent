"""Validate the official catalog before building or distributing its packages."""
import json
from pathlib import Path
import re


def packages():
    root = Path(__file__).parent
    entries = json.loads((root / 'catalog.json').read_text(encoding='utf-8'))
    names = []
    ids = set()
    for entry in entries:
        name = entry['package']
        if not re.fullmatch(r'[a-z][a-z0-9-]*', name) or name in names or entry['id'] in ids:
            raise ValueError(f'Invalid or duplicate catalog entry: {name}')
        manifest = json.loads((root / name / 'manifest.json').read_text(encoding='utf-8'))
        if manifest['id'] != entry['id']:
            raise ValueError(f'Catalog ID differs from {name}/manifest.json')
        names.append(name)
        ids.add(entry['id'])
    if not names:
        raise ValueError('Empty catalog')
    return names


if __name__ == '__main__':
    print(*packages())
