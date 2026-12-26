# Z-Torrent landing page

The build generates English `index.html` and Russian `ru.html`. Keep translated text and accessible labels in `ru.json` in sync with the English template. Both pages use the English Desktop and Server screenshots.
After publishing a stable Desktop release, update the download link in `index.html` to its exact `desktop-v` tag. The repository also publishes libraries, so the latest GitHub release can be unrelated to Desktop.

Build from the repository root with Node.js 24.11 or newer.

```sh
pnpm run build --filter=@z-torrent/browser
pnpm run build:site
python3 -m http.server 8080 --bind 127.0.0.1 --directory apps/site/dist
```

Open http://127.0.0.1:8080/. Playback needs localhost or HTTPS. The preview loads only the poster from the Sintel directory. Clicking **Play Sintel** loads the browser bundle, registers its service worker and starts a torrent session. **Stop demo** closes the client. The swarm view shows up to eight connections on the map and all connections in the scrollable list. Green dots travel towards the viewer and blue dots travel towards peers. The table shows current rates and totals for active connections. Session totals include disconnected sources.

The demo starts with WebRTC alone. The HTTP seed joins after five seconds without a first peer block or seven seconds without another peer block. A new peer block disconnects the HTTP seed. This policy applies only to the demo. Keep the metadata’s URL list empty so the client does not register a web seed immediately.

The builder reads [benchmark reports](../../benchmarks/native/README.md#release-comparison), checks the expected file size, piece size and round count, and computes medians and ranges from individual samples. It copies each report into the output for download. Register new reports in `runs` in [build.mjs](build.mjs).

The environment selector separates Linux tmpfs, Linux disk and macOS disk results. The tmpfs runs keep both files in RAM while preserving normal filesystem calls. The tabs show throughput, combined sender and receiver CPU cost, or seed preparation plus transfer time. The horizontal bars use a separate linear scale for each environment and metric. Switch runtimes under **Quick start** to get the matching install command and sample.

## Production

[Z-Torrent](https://z-torrent.xyz/) serves the site and player together. The [Dockerfile](../../examples/sintel-landing/Dockerfile) builds the same static files. The current server mounts a release directory and nginx config read-only over that image. To update it, stage a new directory, preserve the web seed and legacy sintel.torrent, change the two bind mounts in the landing stack, and recreate only sintel-landing. Restore the previous mounts to roll back.

The [Sintel](https://durian.blender.org/) demo uses [WebTorrent metadata](https://webtorrent.io/torrents/sintel.torrent) with updated WebSocket trackers. The info hash is `08ada5a7a6183aae1e09d831df6748d566095a10`. Serve the verified torrent directory at `/webseed/Sintel/` with HTTP range support. Include all subtitle files and poster.jpg because pieces span files. Mount only that directory read-only. The film is © Blender Foundation, [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/). Media files are outside the build.

The five release series keep the JS and Rust versions in the environment selector. The new Apple M3 Pro series also shows receiver peak RSS. The other series did not collect process peaks. The detailed scenario tables in `scenarios.mjs` use independent Linux and WAN datasets and link to their underlying JSON. Rebuild the site after changing a report.
