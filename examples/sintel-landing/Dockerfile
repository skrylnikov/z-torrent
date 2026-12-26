# syntax=docker/dockerfile:1
# Build context: repository root (docker build -f examples/sintel-landing/Dockerfile .)
FROM node:26-bookworm AS builder

WORKDIR /app

COPY . .

ENV PNPM_HOME=/pnpm
RUN --mount=type=cache,target=/pnpm/store \
    npm install -g "$(node -p 'require("./package.json").packageManager')" && \
    pnpm install --frozen-lockfile
RUN pnpm run build --filter=@z-torrent/browser && pnpm run build:site

# --- Runtime stage ---
FROM nginx:alpine

COPY --from=builder /app/apps/site/dist /usr/share/nginx/html
COPY examples/sintel-landing/nginx.conf /etc/nginx/conf.d/default.conf

EXPOSE 80

CMD ["nginx", "-g", "daemon off;"]
