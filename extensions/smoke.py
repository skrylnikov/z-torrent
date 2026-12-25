"""Exercise the real server, child process and packaged Wasm without public peers."""
import base64
import http.client
import json
import os
from pathlib import Path
import secrets
import socket
import signal
import subprocess
import tempfile
import time

root = Path(__file__).resolve().parents[1]
dist = root / 'extensions/target/release'


def port():
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        return sock.getsockname()[1]


def request(address, path, status, headers=None, body=None):
    connection = http.client.HTTPConnection(address, timeout=5)
    connection.request('GET' if body is None else 'POST', path, body, headers or {})
    response = connection.getresponse()
    content = response.read()
    connection.close()
    assert response.status == status, (path, response.status, content)
    return response.headers, content


def check():
    api = '127.0.0.1:%d' % port()
    rpc = '127.0.0.1:%d' % port()
    token = secrets.token_hex(20)
    password = secrets.token_hex(20)
    auth = {'Authorization': 'Bearer ' + token}
    basic = base64.b64encode(('ztorrent:' + password).encode()).decode()
    headers = {'Authorization': 'Basic ' + basic}
    endpoint = '/transmission/rpc'

    def call(method, args=None):
        data = json.dumps(dict(method=method, arguments=args or {}, tag=42))
        reply = json.loads(request(rpc, endpoint, 200, headers, data)[1])
        assert reply['tag'] == 42
        return reply

    with tempfile.TemporaryDirectory() as folder:
        settings = dict(port=port(), dht=False, trackers=True, utp=False, pex=False,
                        web_seeds=False, auto_forward=False, download=0, upload=0,
                        folder='', accent='#0876e2')
        Path(folder, 'settings.json').write_text(json.dumps(settings))
        env = dict(os.environ, ZT_BIND=api, ZT_DATA=folder, ZT_PASSWORD=token,
                   ZT_DOWNLOAD_SLOTS="1", ZT_EXTENSION_DELETE="0", ZT_EXTENSION_WRITE="0", ZT_EXTENSION_BIND=rpc, ZT_EXTENSION_PASSWORD=password,
                   ZT_EXTENSION_HOST=str(dist / 'ztorrent-extension-host'),
                   ZT_EXTENSION_PACKAGE=str(dist / 'transmission.zext'))
        def start():
            return subprocess.Popen([root / 'server/target/debug/z-torrent-server'], env=env)

        def connect():
            headers.pop('X-Transmission-Session-Id', None)
            for _ in range(100):
                try:
                    request(rpc, endpoint, 401)
                    break
                except ConnectionRefusedError:
                    assert server.poll() is None
                    time.sleep(.05)
            session = 'X-Transmission-Session-Id'
            headers[session] = request(rpc, endpoint, 409, headers)[0][session]

        server = start()
        try:
            connect()
            assert call('session-stats')['arguments']['torrentCount'] == 0
            assert call('session-get')['arguments']['rpc-version'] == 17
            fixture = root / 'packages/fixtures/fixtures/numbers.torrent'
            add = dict(metainfo=base64.b64encode(fixture.read_bytes()).decode(),
                       labels=['sonarr'], paused=True)
            assert call('torrent-add', add)['result'] == 'extension writes disabled'
            server.terminate()
            server.wait(timeout=10)
            env['ZT_EXTENSION_WRITE'] = '1'
            server = start()
            connect()
            with socket.socket() as slow:
                slow.bind(('127.0.0.1', 0))
                slow.listen()
                slow.settimeout(4)
                magnet = 'magnet:?xt=urn:btih:' + 'a' * 40 + '&tr=http://127.0.0.1:%d/announce' % slow.getsockname()[1]
                pending = call('torrent-add', dict(filename=magnet))['arguments']['torrent-added']
                with slow.accept()[0]:
                    assert call('torrent-add', dict(filename=magnet))['arguments']['torrent-duplicate'] == pending
                    assert call('session-stats')['arguments']['torrentCount'] == 1
                    target = dict(ids=[pending['id']])
                    assert call('torrent-set', dict(target, labels=['pending']))['result'] == 'success'
                    assert call('queue-move-top', target)['result'] == 'success'
                    row = call('torrent-get')['arguments']['torrents'][0]
                    assert row['metadataPercentComplete'] == 0 and row['labels'] == ['pending']
                    assert call('torrent-remove', target)['result'] == 'success'
            assert call('torrent-add', dict(add, **{'download-dir': '/'}))['result'] != 'success'
            assert call('torrent-add', {'filename': 'file:///tmp/no'})['result'] != 'success'
            parent = Path(folder).resolve() / 'downloads'
            for invalid in [parent / '..', parent / 'nested/child', parent / '.hidden']:
                assert call('torrent-add', dict(add, **{'download-dir': str(invalid)}))['result'] != 'success'
            if os.name == 'posix':
                (parent / 'redirect').symlink_to(parent.parent)
                assert call('torrent-add', dict(add, **{'download-dir': str(parent / 'redirect')}))['result'] != 'success'
            add['download-dir'] = str(parent / 'sonarr')
            reply = call('torrent-add', add)
            assert reply['result'] == 'success', reply
            item = reply['arguments']['torrent-added']
            key = item['hashString']
            assert call('torrent-add', dict(add, labels=[]))['arguments']['torrent-duplicate'] == item
            args = dict(ids=[key.upper()], fields=['status', 'hashString', 'labels'])
            rows = call('torrent-get', args)['arguments']['torrents']
            assert rows == [{'status': 0, 'hashString': key, 'labels': ['sonarr']}], rows
            assert call('torrent-start', {'ids': item['id']})['result'] == 'success'
            assert call('torrent-get', args)['arguments']['torrents'][0]['status'] == 4
            assert call('torrent-stop', {'ids': [key]})['result'] == 'success'
            limits = dict(ids=[key], labels=['imported'], seedRatioMode=1, seedRatioLimit=1.5,
                          seedIdleMode=1, seedIdleLimit=5)
            assert call('torrent-set', dict(limits, seedRatioLimit=-1))['result'] != 'success'
            assert call('torrent-set', limits)['result'] == 'success'
            server.terminate()
            server.wait(timeout=10)
            server = start()
            connect()
            rows = call('torrent-get', args)['arguments']['torrents']
            assert rows == [{'status': 0, 'hashString': key, 'labels': ['imported']}], rows
            restored = call('torrent-get')['arguments']['torrents'][0]
            assert Path(restored['downloadDir']) == parent / 'sonarr'
            for field in ('seedRatioMode', 'seedRatioLimit', 'seedIdleMode', 'seedIdleLimit'):
                assert restored[field] == limits[field]
            assert call('torrent-remove')['result'] != 'success'
            assert call('torrent-remove', {'ids': [key], 'delete-local-data': True})['result'] != 'success'
            assert call('session-stats')['arguments']['torrentCount'] == 1
            assert call('torrent-remove', {'ids': [key]})['result'] == 'success'
            assert json.loads(request(api, '/api/torrents', 200, auth)[1])['rows'] == []
            assert (parent / 'sonarr/numbers/1.txt').exists()
            second = fixture.read_bytes().replace(b'7:numbers', b'7:another', 1)
            request(api, '/api/torrents/file', 201, auth, second)
            key = json.loads(request(api, '/api/torrents', 200, auth)[1])['rows'][0]['id']
            server.terminate()
            server.wait(timeout=10)
            env['ZT_EXTENSION_DELETE'] = '1'
            server = start()
            connect()
            third = second.replace(b'7:another', b'7:example', 1)
            item = call('torrent-add', dict(metainfo=base64.b64encode(third).decode()))['arguments']['torrent-added']
            target = dict(ids=[item['hashString']])

            def order():
                return [(r['hashString'], r['status']) for r in call('torrent-get')['arguments']['torrents']]

            assert order() == [(key, 4), (item['hashString'], 3)], order()
            for direction in ('top', 'bottom', 'up', 'down', 'top'):
                assert call('queue-move-' + direction, target)['result'] == 'success'
                first = item['hashString'] if direction in ('top', 'up') else key
                assert order()[0] == (first, 4) and order()[1][1] == 3, order()
            server.terminate()
            server.wait(timeout=10)
            server = start()
            connect()
            assert order() == [(item['hashString'], 4), (key, 3)], order()
            directory = parent / 'example'
            extra = directory / 'unrelated.txt'
            extra.write_text('keep')
            payload = directory / '2.txt'
            original = directory / 'original'
            payload.rename(original)
            payload.write_text('replacement')
            delete = dict(target, **{'delete-local-data': True})
            assert call('torrent-remove', delete)['result'] != 'success'
            assert payload.read_text() == 'replacement' and (directory / '1.txt').exists()
            original.replace(payload)
            assert call('torrent-remove', delete)['result'] == 'success'
            assert list(directory.iterdir()) == [extra]
            assert order() == [(key, 4)]
            request(api, '/api/torrents/' + key + '/pause', 204, auth, b'')
            if os.name == 'posix':
                children = subprocess.check_output(['pgrep', '-P', str(server.pid)]).split()
                assert len(children) == 1
                os.kill(int(children[0]), signal.SIGKILL)
                for _ in range(100):
                    with socket.socket() as probe:
                        if probe.connect_ex(('127.0.0.1', int(rpc.split(':')[1]))) != 0:
                            break
                    time.sleep(.01)
                else:
                    raise AssertionError('Host still running')
                request(api, '/api/torrents/' + key + '/resume', 204, auth, b'')
                row = json.loads(request(api, '/api/torrents', 200, auth)[1])['rows'][0]
                assert row['id'] == key and not row['paused']
            print('Extension smoke passed')
        finally:
            if server.poll() is None:
                server.terminate()
                server.wait(timeout=10)


if __name__ == '__main__':
    check()
