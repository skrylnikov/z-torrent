# syntax=docker/dockerfile:1
# Build context: repository root (docker build -f packages/tracker/Dockerfile .)
FROM node:26-bookworm AS builder

WORKDIR /app

COPY . .

ENV PNPM_HOME=/pnpm
RUN --mount=type=cache,target=/pnpm/store \
    npm install -g "$(node -p 'require("./package.json").packageManager')" && \
    pnpm install --frozen-lockfile
RUN --mount=type=cache,target=/pnpm/store \
    pnpm run build --filter=@z-torrent/tracker && \
    pnpm --filter @z-torrent/tracker deploy --prod /out

FROM node:26-bookworm-slim

WORKDIR /app/packages/tracker
COPY --from=builder /out/ ./

EXPOSE 8000

ENV PORT=8000

CMD ["node", "dist/bin/cmd.js", "-p", "8000"]
