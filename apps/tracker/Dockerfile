# syntax=docker/dockerfile:1
# Build context: repository root (docker build -f apps/tracker/Dockerfile .)
FROM node:26-bookworm AS builder

WORKDIR /app

COPY . .

ENV PNPM_HOME=/pnpm
RUN --mount=type=cache,target=/pnpm/store \
    npm install -g "$(node -p 'require("./package.json").packageManager')" && \
    pnpm install --frozen-lockfile
RUN --mount=type=cache,target=/pnpm/store \
    pnpm run build --filter=@z-torrent/node && \
    pnpm --filter @z-torrent/node deploy --prod /out

FROM node:26-bookworm-slim

WORKDIR /app/packages/node
COPY --from=builder /out/ ./

EXPOSE 8000

ENV PORT=8000

CMD ["node", "dist/bin/tracker.js", "-p", "8000"]
