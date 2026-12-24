#!/usr/bin/env bash
set -euo pipefail

export ZT_PASSWORD
ZT_PASSWORD=$(openssl rand -hex 24)
docker compose -f server/compose.yaml config --quiet
id=$(docker run --rm -d -e ZT_PASSWORD -v /data -p 127.0.0.1::8080 "$1")
trap 'docker logs "$id"; docker stop "$id" >/dev/null' EXIT

connect() {
  base="http://$(docker port "$id" 8080/tcp)"
  curl -fsS --retry 5 --retry-all-errors "$base/" | grep -q 'Z-Torrent'
  api="$base/api/torrents"
}
request() {
  curl -fsS -H "Authorization: Bearer $ZT_PASSWORD" "$@"
}
connect
[[ "$(curl -s -o /dev/null -w '%{http_code}' "$api")" == 401 ]]
request --data-binary @packages/fixtures/fixtures/numbers.torrent "$api/file"
hash=$(request "$api" | jq -er '.rows[0].id')
request -X POST "$api/$hash/pause"
docker restart "$id"
connect
request "$api" | jq -e --arg hash "$hash" '.rows[0] | .paused and .id == $hash'
request -X POST "$api/$hash/remove"
request "$api" | jq -e '.rows == []'
