"""Exercise both cleanup modes and watch-folder deduplication in a disposable profile."""
import hashlib
import http.server
import json
import os
from pathlib import Path
import secrets
import sqlite3
import subprocess
import tempfile
import threading
import time

from arr_smoke import Seed, encode, wait_for
from smoke import port, request, root


def check():
    address = f'127.0.0.1:{port()}'
    token = secrets.token_hex(18)
    auth = {'Authorization': 'Bearer ' + token}

    def command(action, expected=200, **args):
        body = json.dumps(dict(action=action, **args))
        data = request(address, '/api/extensions', expected, auth, body)[1]
        if expected == 200:
            return json.loads(data)

    def panel(key):
        return command('panel', id='dev.ztorrent.' + key, language='en', section=key)['panel']['rows']

    def jobs():
        return json.loads(request(address, '/api/torrents', 200, auth)[1])['rows']

    with tempfile.TemporaryDirectory() as folder, http.server.ThreadingHTTPServer(('127.0.0.1', 0), Seed) as seed:
        directory = Path(folder)
        env = {k: v for k, v in os.environ.items() if not k.startswith('ZT_')}
        env.update(ZT_DATA=folder, ZT_BIND=address, ZT_PASSWORD=token)
        prefs = dict(port=port(), dht=False, trackers=False, utp=False, pex=False, web_seeds=True,
                     auto_forward=False, download=0, upload=0, folder='', accent='#0876e2')
        (directory / 'settings.json').write_text(json.dumps(prefs))
        seed.files = {}
        threading.Thread(target=seed.serve_forever, daemon=True).start()

        def start():
            return subprocess.Popen([root / 'server/target/debug/z-torrent-server'], env=env)

        cleaner = 'dev.ztorrent.cleaner'
        watch = 'dev.ztorrent.watch'
        server = start()
        try:
            wait_for(lambda: request(address, '/api/extensions', 200, auth), 10)
            for name, key in [('torrent_dashboard', 'dashboard'), ('auto_cleaner', 'cleaner'), ('watch_folder', 'watch')]:
                command('install_' + name)
                command('enable', id='dev.ztorrent.' + key)
            assert panel('dashboard')[0]['value'] == '0'
            assert panel('cleaner')[0]['value'] == 'Preview'
            command('watch_inbox', id=watch, active=True)
            inbox = directory / 'watch'
            for name in ['keep.bin', 'delete.bin']:
                data = name.encode() * 500
                seed.files['/' + name] = data
                info = {'name': name, 'length': len(data), 'private': 1, 'piece length': 16384,
                        'pieces': hashlib.sha1(data).digest()}
                (inbox / (name + '.torrent')).write_bytes(encode({
                    'info': info, 'url-list': f'http://127.0.0.1:{seed.server_port}/{name}'}))
            wait_for(lambda: len(jobs()) == 2 and all(r['finished'] for r in jobs()), 25)
            assert panel('watch')[3]['value'] == '2'
            assert panel('dashboard')[0]['value'] == '2'
            server.terminate()
            server.wait(timeout=10)
            # Simulate lifetime uploads in this test's offline database only.
            with sqlite3.connect(directory / 'resume/session.db') as db:
                db.execute("UPDATE jobs SET received=100, sent=CASE WHEN hash IN (SELECT hash FROM metainfo WHERE instr(meta, 'keep.bin')>0) THEN 200 ELSE 100 END")
            server = start()
            wait_for(lambda: request(address, '/api/extensions', 200, auth), 10)
            wait_for(lambda: all(r['finished'] for r in jobs()) and len(jobs()) == 2, 10)
            assert panel('cleaner')[5]['label'] == 'keep.bin'
            params = dict(id=cleaner, automatic=True, confirmed=False)
            rule = dict(ratio=200, hours=168, ratio_enabled=True, hours_enabled=False, any=False, files=False)
            command('cleaner', 400, rule=dict(rule, ratio_enabled=False), **params)
            command('cleaner', 400, rule=dict(rule, files=True), **params)
            command('cleaner', rule=rule, **params)
            wait_for(lambda: len(jobs()) == 1, 12)
            params['confirmed'] = True
            command('cleaner', rule=dict(rule, files=True, ratio=100), **params)
            wait_for(lambda: not jobs(), 12)
            time.sleep(6)
            assert not jobs()
            assert (directory / 'downloads/keep.bin').read_bytes() == seed.files['/keep.bin']
            assert not (directory / 'downloads/delete.bin').exists()
            assert len(list(inbox.glob('*.torrent'))) == 2
            command('disable', id=cleaner)
            command('enable', id=cleaner)
            assert panel('cleaner')[0]['value'] == 'Preview'
            print('Dashboard, watch, restart, preview, cleanup and file retention passed')
        finally:
            if server.poll() is None:
                server.terminate()
                server.wait(timeout=10)
            seed.shutdown()


if __name__ == '__main__':
    check()
