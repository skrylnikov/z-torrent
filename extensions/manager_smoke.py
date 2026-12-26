"""Install and control a real host exclusively through the authenticated settings API."""
import base64
import json
from io import BytesIO
from zipfile import ZipFile
import os
from pathlib import Path
import secrets
import socket
import subprocess
import tempfile
import time

from smoke import dist, port, request, root


def check():
    address = f'127.0.0.1:{port()}'
    token = secrets.token_hex(18)
    auth = {'Authorization': 'Bearer ' + token}
    endpoint = '/api/extensions'
    package = 'dev.ztorrent.transmission'
    rpc_port = port()
    rpc = f'127.0.0.1:{rpc_port}'
    rpc_path = '/transmission/rpc'

    def state():
        return json.loads(request(address, endpoint, 200, auth)[1])

    def command(action, expected=200, **args):
        body = json.dumps(dict(action=action, **args))
        response = request(address, endpoint, expected, auth, body)[1]
        if expected == 200:
            return json.loads(response)

    def verify_rpc(password):
        login = base64.b64encode(('ztorrent:' + password).encode()).decode()
        headers = {'Authorization': 'Basic ' + login}
        key = 'X-Transmission-Session-Id'
        headers[key] = request(rpc, rpc_path, 409, headers)[0][key]
        reply = request(rpc, rpc_path, 200, headers, '{"method":"session-get"}')
        assert json.loads(reply[1])['result'] == 'success'

    with tempfile.TemporaryDirectory() as folder:
        env = {k: v for k, v in os.environ.items() if not k.startswith('ZT_')}
        env.update(ZT_DATA=folder, ZT_BIND=address, ZT_PASSWORD=token)
        prefs = dict(port=port(), dht=False, trackers=False, utp=False, pex=False, web_seeds=False,
                     auto_forward=False, download=0, upload=0, folder='', accent='#0876e2')
        Path(folder, 'settings.json').write_text(json.dumps(prefs))

        def start():
            return subprocess.Popen([root / 'target/debug/z-torrent-server'], env=env)

        def ready():
            for _ in range(100):
                try:
                    request(address, endpoint, 401)
                    return
                except ConnectionRefusedError:
                    time.sleep(.05)
            raise TimeoutError('Server startup')

        server = start()
        try:
            ready()
            assert not state()['runtime'] and not state()['packages']
            request(address, endpoint, 401, body='{"action":"install_runtime"}')
            assert not Path(folder, 'extensions').exists()
            assert package in [entry['id'] for entry in state()['catalog']]
            command('install', 400, id='unknown')
            assert not state()['runtime']
            command('install', id=package)
            assert state()['runtime']
            item, = state()['packages']
            assert item['id'] == package and not item['enabled'] and not item['writable']
            command('remove_runtime', 400)
            command('configure', 400, id=package, port=rpc_port, writable=False, delete=True)
            command('configure', id=package, port=rpc_port, writable=True, delete=False)
            with socket.socket() as blocked:
                blocked.bind(('127.0.0.1', rpc_port))
                blocked.listen()
                command('enable', 400, id=package)
                assert not state()['packages'][0]['enabled']
            command('enable', id=package)
            assert state()['packages'][0]['running']
            command('remove', 400, id=package)
            password = command('password', id=package)['password']
            assert password not in json.dumps(state())
            verify_rpc(password)
            server.terminate()
            server.wait(timeout=10)
            server = start()
            ready()
            verify_rpc(password)
            command('disable', id=package)
            assert not state()['packages'][0]['running']
            command('remove', id=package)
            request(address, endpoint + '/package', 400, auth, b'not a package')
            assert not state()['packages']
            data = (dist / 'transmission.zext').read_bytes()
            request(address, endpoint + '/package', 200, auth, data)
            assert command('password', id=package)['password'] != password
            installed, = Path(folder, 'extensions').glob('*.zext')
            installed.write_bytes(b'changed')
            command('enable', 400, id=package)
            command('remove', id=package)
            panel = 'dev.ztorrent.queue'
            data = (dist / 'queue-panel.zext').read_bytes()
            with ZipFile(BytesIO(data)) as archive:
                manifest = json.loads(archive.read('manifest.json'))
                module = archive.read('extension.wasm')

            def custom(sections):
                package = BytesIO()
                with ZipFile(package, 'w') as archive:
                    archive.writestr('manifest.json', json.dumps(dict(
                        manifest, id='example.custom', sidebar=sections)))
                    archive.writestr('extension.wasm', module)
                return package.getvalue()

            slot = dict(id='queue', title=dict(en='My jobs'), icon='star')
            for invalid in ([slot, slot], [dict(slot, icon='unknown')], [dict(slot, view='video')],
                            [dict(slot, title=dict(en=''))], [dict(slot, id='../queue')]):
                request(address, endpoint + '/package', 400, auth, custom(invalid))
            assert not state()['packages']
            request(address, endpoint + '/package', 200, auth, data)
            assert state()['packages'][0]['panel'] and not state()['sidebar']
            command('panel', 400, id=panel, language='en')
            command('configure', 400, id=panel, port=rpc_port, writable=True, delete=False)
            command('configure', 400, id=panel, port=rpc_port, writable=False, delete=False)
            command('password', 400, id=panel)
            assert state()['packages'][0]['port'] == 0
            command('enable', id=panel)
            assert state()['sidebar'][0]['section']['id'] == 'queue'
            command('panel', 400, id=panel, language='en', section='missing')
            reply = command('panel', id=panel, language='en', section='queue')
            assert reply['panel']['title'] == 'Download queue' and reply['password'] is None
            command('panel', 400, id=panel, language='invalid')
            request(address, endpoint + '/package', 200, auth, custom([slot]))
            command('enable', id='example.custom')
            assert len(state()['sidebar']) == 2
            command('install_transmission')
            assert next(p for p in state()['packages'] if p['id'] == package)['port'] == 9091
            command('configure', id=package, port=rpc_port, writable=False, delete=False)
            command('enable', id=package)
            for name in ('example.custom', panel, 'example.custom'):
                assert command('panel', id=name, language='en')['panel']['title'] == 'Download queue'
            verify_rpc(command('password', id=package)['password'])
            command('disable', id=package)
            command('remove', id=package)
            server.terminate()
            server.wait(timeout=10)
            server = start()
            ready()
            assert len(state()['sidebar']) == 2
            command('disable', id=panel)
            remaining, = state()['sidebar']
            assert remaining['package'] == 'example.custom'
            assert remaining['section']['title']['en'] == 'My jobs'
            command('disable', id='example.custom')
            assert not state()['sidebar']
            command('remove', id='example.custom')
            command('remove', id=panel)
            command('remove_runtime')
            assert not state()['runtime'] and not state()['packages']
            print('Extension manager smoke passed')
        finally:
            server.terminate()
            server.wait(timeout=10)


if __name__ == '__main__':
    check()
