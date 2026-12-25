"""Docker Desktop/OrbStack integration test. Only synthetic videos are served."""
import base64
import datetime
import hashlib
import http.server
import json
import os
from pathlib import Path
import re
import secrets
import subprocess as sp
import tempfile
import threading
import time
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET
from contextlib import ExitStack

from smoke import port, request, root


def encode(value):
    if isinstance(value, list):
        return b"l" + b"".join(map(encode, value)) + b"e"
    if isinstance(value, int):
        return b'i%d' % value + b'e'
    if isinstance(value, dict):
        return b'd' + b''.join(encode(k) + encode(value[k]) for k in sorted(value)) + b'e'
    if isinstance(value, str):
        value = value.encode()
    return b'%d:' % len(value) + value


def fixture(folder, app, title, seed_port):
    path = folder / (app + '.mkv')
    duration = 2700 if app == 'sonarr' else 5500
    sp.run(['ffmpeg', '-loglevel', 'error', '-f', 'lavfi', '-i',
            f'testsrc2=size=320x180:rate=1:duration={duration}',
            '-f', 'lavfi', '-i', 'anullsrc=r=16000:cl=mono', '-shortest',
            '-c:a', 'aac', '-metadata:s:a:0', 'language=eng', '-c:v', 'libx264',
            '-preset', 'ultrafast', '-crf', '28', path], check=True)
    data = path.read_bytes()
    n = 256 * 1024
    pieces = b''.join(hashlib.sha1(data[i:i+n]).digest() for i in range(0, len(data), n))
    info = {'name': title + '.mkv', 'length': len(data), 'private': 1,
            'piece length': n, 'pieces': pieces}
    torrent = encode({'info': info, 'url-list': f'http://127.0.0.1:{seed_port}/{app}.mkv'})
    return {'/' + app + '.torrent': torrent, '/' + app + '.mkv': data}


class Seed(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        data = self.server.files.get(self.path.split('?')[0])
        if data is None:
            return self.send_error(404)
        start, end = 0, len(data) - 1
        if 'Range' in self.headers:
            span = re.fullmatch(r'bytes=(\d+)-(\d+)', self.headers['Range'])
            if not span:
                return self.send_error(416)
            start, end = map(int, span.groups())
            if not 0 <= start <= end < len(data):
                return self.send_error(416)
            self.send_response(206)
            self.send_header('Content-Range', f'bytes {start}-{end}/{len(data)}')
        else:
            self.send_response(200)
        self.send_header('Content-Type', 'application/x-bittorrent' if self.path.endswith('.torrent')
                         else 'application/octet-stream')
        self.send_header('Content-Length', str(end - start + 1))
        self.end_headers()
        self.wfile.write(data[start:end+1])


def wait_for(check, seconds=90):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        try:
            if value := check():
                return value
        except (ConnectionError, FileNotFoundError, ET.ParseError, urllib.error.URLError) as exc:
            if isinstance(exc, urllib.error.HTTPError):
                raise
        time.sleep(1)
    raise TimeoutError(check)


def start_app(stack, folder, app, image):
    config = folder / app
    config.mkdir()
    downloads = folder / 'state/downloads'
    directory = folder / 'library' / app
    directory.mkdir(parents=True)
    internal = 8989 if app == 'sonarr' else 7878
    external = port()
    cid = sp.check_output([
        'docker', 'run', '--rm', '-d', '-p', f'127.0.0.1:{external}:{internal}',
        '-e', f'PUID={os.getuid()}', '-e', f'PGID={os.getgid()}',
        '-v', f'{config}:/config', '-v', f'{directory}:/library/{app}',
        '-v', f'{downloads}:{downloads}', image], text=True).strip()
    stack.callback(sp.run, ['docker', 'stop', cid], check=True, stdout=sp.DEVNULL)

    def api(path, body=None):
        token = ET.parse(config / 'config.xml').findtext('ApiKey')
        req = urllib.request.Request(f'http://127.0.0.1:{external}/api/v3/{path}',
                                     headers={'X-Api-Key': token, 'Content-Type': 'application/json'},
                                     data=None if body is None else json.dumps(body).encode())
        with urllib.request.urlopen(req, timeout=60) as response:
            return json.loads(response.read() or 'null')

    status = wait_for(lambda: api('system/status'))
    print(app, status['version'], flush=True)
    return api


def configure(api, app, rpc_port, password):
    tv = app == 'sonarr'
    client = next(c for c in api('downloadclient/schema') if c['implementation'] == 'Transmission')
    client.update(name='Z-Torrent', enable=True, removeCompletedDownloads=False,
                  removeFailedDownloads=False)
    fields = dict(host='host.docker.internal', port=rpc_port, username='ztorrent',
                  password=password, urlBase='/transmission/', tvCategory=app, movieCategory=app,
                  tvImportedCategory='tv-done', movieImportedCategory='movie-done')
    for field in client['fields']:
        if field['name'] in fields:
            field['value'] = fields[field['name']]
    api('downloadclient/test', client)
    api('downloadclient', client)
    api('rootfolder', {'path': '/library/' + app})
    kind = 'series' if tv else 'movie'
    lookup = 'series/lookup?term=tvdb:81189' if tv else 'movie/lookup?term=tmdb:603'
    item = api(lookup)[0]
    item.update(qualityProfileId=api('qualityprofile')[0]['id'], rootFolderPath='/library/' + app,
                monitored=True, addOptions={'searchForMovie': False, 'searchForMissingEpisodes': False,
                                            'monitor': 'all' if tv else 'movieOnly'})
    if tv:
        item['seasonFolder'] = True
        for season in item['seasons']:
            season['monitored'] = season['seasonNumber'] == 1
    else:
        item['minimumAvailability'] = 'released'
    added = api(kind, item)
    if tv:
        wait_for(lambda: api('episode?seriesId=' + str(added['id'])))


def push(api, app, title, seed_port):
    release = dict(title=title, downloadUrl=f'http://host.docker.internal:{seed_port}/{app}.torrent',
                   protocol='torrent', publishDate=datetime.datetime.now(datetime.timezone.utc).isoformat(),
                   size=1600000000, seeders=1, leechers=0, downloadClient='Z-Torrent', indexer='Local')
    result = api('release/push', release)
    for decision in result:
        if decision.get('rejections'):
            raise RuntimeError(decision['rejections'])


def rpc(port, password, method, args):
    url = f'http://127.0.0.1:{port}/transmission/rpc'
    encoded = base64.b64encode(('ztorrent:' + password).encode()).decode()
    headers = {'Authorization': 'Basic ' + encoded}
    try:
        urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=5).close()
    except urllib.error.HTTPError as error:
        if error.code != 409:
            raise
        key = 'X-Transmission-Session-Id'
        headers[key] = error.headers[key]
        error.close()
    body = json.dumps(dict(method=method, arguments=args)).encode()
    req = urllib.request.Request(url, headers=headers, data=body)
    with urllib.request.urlopen(req, timeout=10) as response:
        reply = json.load(response)
        assert reply['result'] == 'success', reply
        return reply['arguments']


def torrents(port, password):
    return rpc(port, password, 'torrent-get', {})['torrents']


def stop(server):
    if server.poll() is None:
        server.terminate()
        server.wait(timeout=15)


def run(folder, stack):
    downloads = folder / 'state/downloads'
    downloads.mkdir(parents=True)
    settings = dict(port=port(), dht=False, trackers=False, utp=False, pex=False, web_seeds=True,
                    auto_forward=False, download=0, upload=0, folder='', accent='#0876e2')
    (folder / 'state/settings.json').write_text(json.dumps(settings))
    rpc_port = port()
    env = {k: v for k, v in os.environ.items() if not k.startswith('ZT_')}
    env.update(ZT_BIND=f'127.0.0.1:{port()}', ZT_DATA=str(folder / 'state'),
               ZT_PASSWORD=secrets.token_hex(18))
    server = sp.Popen([root / 'server/target/debug/z-torrent-server'], env=env)
    stack.callback(stop, server)
    auth = {'Authorization': 'Bearer ' + env['ZT_PASSWORD']}
    endpoint = '/api/extensions'
    wait_for(lambda: request(env['ZT_BIND'], endpoint, 200, auth))

    def command(action, **args):
        body = json.dumps(dict(action=action, **args))
        return json.loads(request(env['ZT_BIND'], endpoint, 200, auth, body)[1])

    package = 'dev.ztorrent.transmission'
    command('install_transmission')
    command('configure', id=package, port=rpc_port, writable=True, delete=True)
    command('enable', id=package)
    password = command('password', id=package)['password']
    seed = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Seed)
    stack.callback(seed.server_close)
    seed.files = {}
    threading.Thread(target=seed.serve_forever, daemon=True).start()
    stack.callback(seed.shutdown)
    apps = {}
    for app, title in [('sonarr', 'Breaking.Bad.S01E01.720p.WEB-DL.x264-ZTest'),
                       ('radarr', 'The.Matrix.1999.720p.WEB-DL.x264-ZTest')]:
        seed.files.update(fixture(folder, app, title, seed.server_port))
        api = start_app(stack, folder, app, f'lscr.io/linuxserver/{app}:latest')
        configure(api, app, rpc_port, password)
        push(api, app, title, seed.server_port)
        apps[app] = api
    for app, api in apps.items():
        library = folder / 'library' / app
        expected = seed.files['/' + app + '.mkv']
        wait_for(lambda: any(p.stat().st_size == len(expected) for p in library.rglob('*.mkv')), 180)
        imported, = library.rglob('*.mkv')
        assert imported.read_bytes() == expected
        source, = downloads.rglob(imported.name)
        assert source.read_bytes() == expected
        print(app, 'imported', imported.relative_to(library), flush=True)


    def imported_labels():
        rows = torrents(rpc_port, password)
        return len(rows) == 2 and all(r['status'] == 6 for r in rows) and {
            tuple(r['labels']) for r in rows
        } == {('tv-done',), ('movie-done',)}

    try:
        wait_for(imported_labels, 45)
    finally:
        print('Queue after import:', [(r['labels'], r['status']) for r in torrents(rpc_port, password)])


    ids = [row['hashString'] for row in torrents(rpc_port, password)]
    rpc(rpc_port, password, 'torrent-set', dict(ids=ids[:1], seedRatioLimit=0, seedRatioMode=1))
    rpc(rpc_port, password, 'torrent-set', dict(ids=ids[1:], seedIdleLimit=1, seedIdleMode=1))
    wait_for(lambda: [r['status'] for r in torrents(rpc_port, password)] == [0, 6], 10)
    print('First torrent stopped at configured ratio')
    wait_for(lambda: [r['status'] for r in torrents(rpc_port, password)] == [0, 0], 80)
    assert torrents(rpc_port, password)[1]['secondsSeeding'] >= 60
    print('Second torrent stopped at idle limit')
    rpc(rpc_port, password, 'torrent-remove', {'ids': ids, 'delete-local-data': True})
    assert not torrents(rpc_port, password)
    assert not list(downloads.rglob('*.mkv'))
    for app in apps:
        imported, = (folder / 'library' / app).rglob('*.mkv')
        assert imported.read_bytes() == seed.files['/' + app + '.mkv']
    print('Removed both downloads and verified retained library copies')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as temp, ExitStack() as stack:
        run(Path(temp).resolve(), stack)
