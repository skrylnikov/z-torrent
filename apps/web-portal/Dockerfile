# syntax=docker/dockerfile:1
FROM node:26-bookworm AS build

WORKDIR /app
COPY . .
ENV PNPM_HOME=/pnpm
RUN --mount=type=cache,target=/pnpm/store \
    npm install -g "$(node -p 'require("./package.json").packageManager')" && \
    pnpm install --frozen-lockfile
RUN pnpm run build --filter=@z-torrent/browser
RUN cd apps/web-portal && pnpm run build

FROM nginx:alpine
COPY apps/web-portal/nginx.conf /etc/nginx/conf.d/default.conf
COPY --from=build /app/apps/web-portal/dist /usr/share/nginx/html
EXPOSE 80
CMD ["nginx", "-g", "daemon off;"]
