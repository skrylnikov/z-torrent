import { build } from 'tsdown'

// The isolated registry only serves Native. Include the JS dependencies of the built adapter.
await build({
  config: false,
  entry: ['packages/node/dist/native.js'],
  outDir: process.argv[2],
  platform: 'node',
  fixedExtension: false,
  dts: false,
  deps: { alwaysBundle: [/.*/], onlyBundle: false },
})
