# syntax=docker/dockerfile:1
# Build context: repository root (docker build -f examples/seed-server/Dockerfile .)
FROM node:26-bookworm AS builder

WORKDIR /app

COPY . .

ENV PNPM_HOME=/pnpm
RUN --mount=type=cache,target=/pnpm/store \
    npm install -g "$(node -p 'require("./package.json").packageManager')" && \
    pnpm install --frozen-lockfile
RUN --mount=type=cache,target=/pnpm/store \
    pnpm run build --filter=seed-server && \
    pnpm --filter seed-server deploy --prod /out

FROM node:26-bookworm-slim

WORKDIR /app/examples/seed-server
COPY --from=builder /out/ ./

EXPOSE 3000

CMD ["node", "dist/index.js"]
