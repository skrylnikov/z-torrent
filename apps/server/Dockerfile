FROM node:current-bookworm-slim AS web
WORKDIR /web
COPY package.json /tmp/root-package.json
RUN npm install -g "$(node -p "require('/tmp/root-package.json').packageManager")"
COPY pnpm-lock.yaml pnpm-workspace.yaml ./
COPY apps/server/web/package.json apps/server/web/
RUN pnpm --filter @z-torrent/server-web install --frozen-lockfile
COPY apps/server/web/ apps/server/web/
RUN pnpm --filter @z-torrent/server-web run typecheck && pnpm --filter @z-torrent/server-web run build

FROM rust:bookworm AS backend
WORKDIR /app
COPY rust-toolchain.toml ./
RUN rustup show active-toolchain
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
COPY extensions/sdk/ extensions/sdk/
COPY extensions/catalog.json extensions/
COPY apps/desktop/Cargo.toml apps/desktop/
COPY apps/server/Cargo.toml apps/server/
COPY apps/server/src/ apps/server/src/
# Cargo discovers every workspace member before selecting the server package.
RUN mkdir -p apps/desktop/src && touch apps/desktop/src/main.rs
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/app/target cargo build --locked --release -p z-torrent-server && cp target/release/z-torrent-server /app/server-bin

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
COPY --from=web /web/apps/server/web/dist web/dist
USER 1000:1000
ENV ZT_DATA=/data ZT_BIND=0.0.0.0:8080
EXPOSE 8080 51413 51413/udp
ENTRYPOINT ["/app/server-bin"]
