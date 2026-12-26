"""Exercise a media panel and byte seeking over an isolated torrent web seed."""
import argparse
import hashlib
import http.client
import http.server
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import threading
import time
import wave
from contextlib import ExitStack

from arr_smoke import Seed, encode, stop, wait_for
from smoke import dist, port, request, root


class SlowSeed(Seed):
    def do_GET(self):
        time.sleep(.08)
        super().do_GET()


def check(browser=None, avkit=False, chromium=False):
    with ExitStack() as stack:
        folder = Path(stack.enter_context(tempfile.TemporaryDirectory()))
        video = folder / ('sample.mp4' if avkit else 'sample.webm')
        codec = ['libx264', '-movflags', '+faststart'] if avkit else ['libvpx', '-deadline', 'realtime']
        subprocess.run(['ffmpeg', '-loglevel', 'error', '-f', 'lavfi', '-i',
                        'testsrc2=size=480x270:rate=24:duration=20', '-c:v', *codec, '-b:v', '1500k', video], check=True)
        data = video.read_bytes()
        seed = stack.enter_context(http.server.ThreadingHTTPServer(('127.0.0.1', 0), SlowSeed))
        seed.files = {'/' + video.name: data}
        threading.Thread(target=seed.serve_forever, daemon=True).start()
        stack.callback(seed.shutdown)
        n = 65536
        pieces = b''.join(hashlib.sha1(data[i:i+n]).digest() for i in range(0, len(data), n))
        torrent = encode({'info': {'name': video.name, 'length': len(data), 'private': 1,
                                   'piece length': n, 'pieces': pieces},
                          'url-list': f'http://127.0.0.1:{seed.server_port}/{video.name}'})
        address = f'127.0.0.1:{port()}'
        token = secrets.token_hex(18)
        auth = {'Authorization': 'Bearer ' + token}
        env = {k: v for k, v in os.environ.items() if not k.startswith('ZT_')}
        env.update(ZT_DATA=str(folder), ZT_BIND=address, ZT_PASSWORD=token)
        prefs = dict(port=port(), dht=False, trackers=False, utp=False, pex=False, web_seeds=True,
                     auto_forward=False, download=0, upload=0, folder='', accent='#0876e2')
        (folder / 'settings.json').write_text(json.dumps(prefs))
        server = subprocess.Popen([root / 'target/debug/z-torrent-server'], env=env,
                                  cwd=root / 'apps/server')
        stack.callback(stop, server)
        api = '/api/extensions'
        wait_for(lambda: request(address, api, 200, auth), 10)
        request(address, api + '/package', 200, auth, (dist / 'media-player.zext').read_bytes())

        def command(action, **args):
            body = json.dumps(dict(action=action, id='dev.ztorrent.media', **args))
            return json.loads(request(address, api, 200, auth, body)[1])

        command('enable')
        request(address, '/api/torrents/file', 201, auth, torrent)
        audio = folder / 'silence.wav'
        with wave.open(str(audio), 'wb') as sound:
            sound.setparams((1, 2, 16000, 0, 'NONE', ''))
            sound.writeframes(bytes(32000 * 3))
        samples = audio.read_bytes()
        seed.files['/silence.wav'] = samples
        audio_info = {'name': audio.name, 'length': len(samples), 'private': 1,
                      'piece length': n, 'pieces': b''.join(hashlib.sha1(samples[i:i+n]).digest()
                                                           for i in range(0, len(samples), n))}
        request(address, '/api/torrents/file', 201, auth, encode({
            'info': audio_info, 'url-list': f'http://127.0.0.1:{seed.server_port}/silence.wav'}))
        panel = command('panel', language='en')
        track, sound_track = panel['tracks']
        assert sound_track['mime'] == 'audio/wav'
        assert track['mime'] == ('video/mp4' if avkit else 'video/webm')
        path = track['url']
        duration = '/api/media/duration'
        hint = dict(token=path.split('/')[-1], seconds=20)
        headers = {**auth, 'Content-Type': 'application/json'}
        request(address, duration, 401, {'Content-Type': 'application/json'}, json.dumps(hint))
        request(address, duration, 400, headers, json.dumps({**hint, 'seconds': 0}))

        connection = http.client.HTTPConnection(address, timeout=5)
        connection.request('HEAD', path)
        response = connection.getresponse()
        assert response.status == 200 and int(response.headers['Content-Length']) == len(data)
        assert not response.read()
        connection.close()
        for span, start, end in [('0-1023', 0, 1024), ('-512', len(data)-512, len(data)),
                                 ('131071-131074', 131071, 131075)]:
            headers, result = request(address, path, 206, {'Range': 'bytes=' + span})
            assert result == data[start:end]
            if start == 0:
                rows = json.loads(request(address, '/api/torrents', 200, auth)[1])['rows']
                assert any(row['name'] == video.name and not row['finished'] for row in rows)
            assert headers['Content-Range'] == f'bytes {start}-{end-1}/{len(data)}'
        assert request(address, sound_track['url'], 200)[1] == samples
        request(address, path, 416, {'Range': 'bytes=999999999-'})
        request(address, '/media/invalid', 404)
        if chromium:
            subprocess.run(['node', root / 'benchmarks/native/media-player.mjs'],
                           env=dict(os.environ, ZT_TEST_ADDRESS=address, ZT_TEST_PASSWORD=token),
                           timeout=70, check=True)
        request(address, duration, 204, {**auth, 'Content-Type': 'application/json'}, json.dumps(hint))
        movie_page = command('panel', language='en', kind='video')
        assert [t['mime'] for t in movie_page['tracks']] == [track['mime']]
        mp3 = folder / 'album.mp3'
        subprocess.run(['ffmpeg', '-loglevel', 'error', '-i', audio, '-f', 'lavfi', '-i',
                        'testsrc2=size=128x128:rate=1:duration=1', '-map', '0:a', '-map', '1:v',
                        '-c:v', 'mjpeg', '-id3v2_version', '3', '-disposition:v', 'attached_pic', mp3],
                       check=True)

        def add_media(path, *, wait=True):
            payload = path.read_bytes()
            seed.files['/' + path.name] = payload
            info = {'name': path.name, 'length': len(payload), 'private': 1,
                    'piece length': n, 'pieces': b''.join(hashlib.sha1(payload[i:i+n]).digest()
                                                           for i in range(0, len(payload), n))}
            request(address, '/api/torrents/file', 201, auth, encode({
                'info': info, 'url-list': f'http://127.0.0.1:{seed.server_port}/{path.name}'}))
            if not wait:
                return
            wait_for(lambda: any(row['name'] == path.name and row['finished']
                                 for row in json.loads(request(address, '/api/torrents', 200, auth)[1])['rows']), 15)

        add_media(mp3)
        album = command('panel', language='en', kind='audio')
        assert [t['mime'] for t in album['tracks']] == ['audio/mpeg', 'audio/wav']
        assert album['tracks'][0]['has_cover'] and not album['tracks'][1]['has_cover']
        assert request(address, album['tracks'][0]['url'] + '/cover', 200)[1].startswith(b'\xff\xd8')
        if avkit:
            flac = folder / 'silent.flac'
            subprocess.run(['ffmpeg', '-loglevel', 'error', '-i', audio, flac], check=True)
            add_media(flac)
            tracks = command('panel', language='en', kind='audio')['tracks']
            assert any(t['mime'] == 'audio/flac' for t in tracks)
            avi = folder / 'legacy.avi'
            subprocess.run(['ffmpeg', '-loglevel', 'error', '-i', video, '-f', 'lavfi', '-i',
                            'anullsrc=r=48000:cl=5.1', '-shortest', '-c:v', 'mpeg4', '-vtag', 'XVID',
                            '-c:a', 'ac3', avi], check=True)
            add_media(avi)
            mkv = folder / 'movie.mkv'
            subprocess.run(['ffmpeg', '-loglevel', 'error', '-stream_loop', '8', '-i', video,
                            '-f', 'lavfi', '-i',
                            'anullsrc=r=48000:cl=5.1', '-shortest', '-c:v', 'copy',
                            '-c:a', 'ac3', mkv], check=True)
            add_media(mkv, wait=False)
            videos = command('panel', language='en', kind='video')['tracks']
            legacy = next(t for t in videos if t['mime'] == 'video/x-msvideo')
            matroska = next(t for t in videos if t['mime'] == 'video/x-matroska')
            rows = json.loads(request(address, '/api/torrents', 200, auth)[1])['rows']
            assert any(row['name'] == mkv.name and not row['finished'] for row in rows)
            for stream in [matroska, legacy, track, *tracks]:
                subprocess.run([root / 'target/debug/examples/media_smoke'],
                               env=dict(os.environ, ZT_TEST_STREAM='http://' + address + stream['url'],
                                        **({'ZT_TEST_AUDIO': '1'} if stream in tracks else {}),
                                        ZT_TEST_MIME=stream['mime'],
                                        **({'ZT_TEST_DURATION': '180', 'ZT_TEST_RETRY': '1'}
                                           if stream == matroska else {})),
                               check=True, timeout=55)
        if browser:
            browser(address, token)
        elif not avkit:
            files = [{'length': 1024, 'path': [f'test{i:03d}.mp3']} for i in range(190)]
            payload = bytes(1024 * len(files))
            info = {'name': 'scroll-test', 'private': 1, 'files': files, 'piece length': n,
                    'pieces': b''.join(hashlib.sha1(payload[i:i+n]).digest()
                                       for i in range(0, len(payload), n))}
            request(address, '/api/torrents/file', 201, auth, encode({'info': info}))
            urls = set()
            for page in range(12):
                batch = command('panel', language='en', section='music', page=page)
                urls.update(t['url'] for t in batch['tracks'])
                assert batch['more'] == (page < 11)
            assert len(urls) == 192 and sound_track['url'] in urls
            assert request(address, sound_track['url'], 200)[1] == samples
        command('disable')
        request(address, duration, 400, {**auth, 'Content-Type': 'application/json'}, json.dumps(hint))
        request(address, path, 404)
        print('Media streaming and revocation passed')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument('--avkit', action='store_true')
    modes.add_argument('--chromium', action='store_true')
    check(**vars(parser.parse_args()))
