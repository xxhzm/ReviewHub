#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
base=${1:-http://127.0.0.1:${WEB_PORT:-8080}}
for _ in {1..60}; do
  if curl -fs --max-time 5 "$base/health/ready" >/dev/null; then break; fi
  sleep 1
done
curl -fsS --max-time 6 "$base/health/live" | jq -e '.live'
curl -fsS --max-time 6 "$base/health/ready" | jq -e '.ready and .postgres and .migrations and .redis and (.paused|not)'
curl -fsS "$base/api/v1/openapi.json" | jq -e '.paths["/api/v1/dashboard"] and .paths["/api/v1/auth/login"] and .paths["/hooks/{provider}/{endpointId}"]'
test "$(curl -sS -o /dev/null --write-out '%{http_code}' "$base/api/v1/me")" = 401
curl -fsS "$base/" | grep -qi '<html'
echo 'ReviewHub smoke passed'
