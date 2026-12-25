FROM node:current-bookworm-slim AS web
WORKDIR /web
RUN npm install -g pnpm@12.0.0-rc.8
COPY server/web/package.json server/web/pnpm*.yaml ./
RUN pnpm install --frozen-lockfile
COPY server/web/ .
RUN pnpm run build

FROM rust:bookworm AS backend
WORKDIR /app/server
COPY native/rust/ ../native/rust/
COPY extensions/automation.rs extensions/bridge.rs extensions/artwork.rs extensions/media.rs extensions/manager.rs ../extensions/
COPY extensions/sdk/src/panel.rs extensions/sdk/src/sidebar.rs ../extensions/sdk/src/
COPY desktop/src/ports.rs desktop/src/diagnostics.rs ../desktop/src/
COPY server/Cargo.* ./
COPY server/src/ src/
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/app/server/target cargo build --locked --release && cp target/release/z-torrent-server /app/server-bin

RUN set -eu; \
    strip /app/server-bin; \
    mkdir -p /runtime/data; \
    chown 1000:1000 /runtime/data; \
    ldd /app/server-bin > /tmp/libs; \
    awk '{for (i=1;i<=NF;i++) if (index($i, "/")==1) print $i}' /tmp/libs | \
      xargs cp -L --parents -t /runtime /etc/ssl/certs/ca-certificates.crt

FROM scratch
COPY --from=backend /runtime/ /
WORKDIR /app
COPY --from=backend /app/server-bin /app/server-bin
COPY --from=web /web/dist web/dist
USER 1000:1000
ENV ZT_DATA=/data ZT_BIND=0.0.0.0:8080
EXPOSE 8080 51413 51413/udp
ENTRYPOINT ["/app/server-bin"]
