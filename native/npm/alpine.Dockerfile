FROM node:24-alpine3.23 AS node
FROM rust:1.95-alpine3.23
RUN apk add --no-cache bash build-base cmake linux-headers openssl-dev patchelf perl pkgconf python3
COPY --from=node /usr/local/ /usr/local/
ENV RUSTFLAGS="-C target-feature=-crt-static"
WORKDIR /work
