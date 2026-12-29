import { defineConfig } from 'tsdown'

export default defineConfig({
  entry: {
    index: 'src/index.ts',
    create: 'src/create/index.ts',
    dht: 'src/dht/index.ts',
    discovery: 'src/discovery/index.ts',
    lsd: 'src/lsd/index.ts',
    tracker: 'src/tracker/index.ts',
    native: 'src/native.ts',
    'tracker/client': 'src/tracker/client.ts',
    'tracker/server': 'src/tracker/server.ts',
    'load-ip-set': 'src/load-ip-set.ts',
    'bin/create': 'src/bin/create.ts',
    'bin/parse': 'src/bin/parse.ts',
    'bin/tracker': 'src/bin/tracker.ts',
  },
  platform: 'node',
  format: 'esm',
  sourcemap: true,
  dts: true,
  deps: {
    dts: { alwaysBundle: ['ws'] },
    neverBundle: ['utp-native', 'node-datachannel', 'webrtc-polyfill'],
  },
  hash: false,
  outputOptions: { chunkFileNames: 'shared-[name].js' },
  fixedExtension: false,
})
