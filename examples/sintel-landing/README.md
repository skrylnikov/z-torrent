# Sintel demo

The [production landing page](https://z-torrent.xyz/) embeds the demo. This directory's Dockerfile builds [the unified site](../../apps/site/README.md). Run from the repository root with a verified Sintel folder containing the MP4, subtitles and poster.

```sh
docker build -f examples/sintel-landing/Dockerfile -t z-torrent-sintel-landing .
docker run --rm -p 127.0.0.1:3000:80 -v "$SINTEL_DIR:/usr/share/nginx/html/webseed/Sintel:ro" z-torrent-sintel-landing
```

## Standalone Astro example

The original example remains available for development. It uses a magnet link. The older 4K torrent in `public/` belongs to a different swarm.

```sh
pnpm run build --filter=@z-torrent/browser
cd examples/sintel-landing
pnpm run dev
```
