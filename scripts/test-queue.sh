#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -x "$PWD/.local/cargo/bin/cargo" ]]; then
  export RUSTUP_HOME="$PWD/.local/rustup" CARGO_HOME="$PWD/.local/cargo"
  export PATH="$CARGO_HOME/bin:$PATH"
fi
export POSTGRES_DB=rh_queue_fixture POSTGRES_USER=rh DB_HOST=127.0.0.1 REDIS_HOST=127.0.0.1
export APP_PROFILE=demo PUBLIC_BASE_URL=http://127.0.0.1 REGISTRATION_MODE=open
export MODEL_BASE_URL=http://mock-model:8000/v1 HOOK_BASE_URL=http://web:8080
POSTGRES_PASSWORD=$(openssl rand -hex 24)
REDIS_PASSWORD=$(openssl rand -hex 24)
APP_MASTER_KEY=$(openssl rand -hex 32)
SESSION_SECRET=$(openssl rand -hex 32)
REDIS_KEY_PREFIX=rh_queue_test_$(openssl rand -hex 6)
RH_HOOK_TEST_KEY=$(openssl rand -hex 32)
export POSTGRES_PASSWORD REDIS_PASSWORD APP_MASTER_KEY SESSION_SECRET REDIS_KEY_PREFIX RH_HOOK_TEST_KEY
pg= cache= api= worker=
cleanup() {
  if [[ -n "$cache" ]]; then docker unpause "$cache" >/dev/null 2>&1 || true; fi
  for pid in "$api" "$worker"; do if [[ -n "$pid" ]]; then kill -TERM "$pid" 2>/dev/null || true; wait "$pid" || true; fi; done
  for id in "$pg" "$cache"; do if [[ -n "$id" ]]; then docker stop -t 4 "$id" >/dev/null || true; fi; done
}
trap cleanup EXIT
pg=$(docker run --rm -d --name "${REDIS_KEY_PREFIX}_pg" -p 127.0.0.1::5432 --tmpfs /var/lib/postgresql/data -e POSTGRES_USER -e POSTGRES_DB -e POSTGRES_PASSWORD postgres:16-alpine@sha256:e7642ac3e515e24afb33f63eb6a21f3326e4c0ae6110129f5ef206ee48502c93)
redis_port=$(python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])')
cache=$(docker run --rm -d --name "${REDIS_KEY_PREFIX}_redis" -p "127.0.0.1:$redis_port:6379" -e REDIS_PASSWORD redis:7.2-alpine@sha256:2f66de68111e64c3927859f158f8e666066dae2b97d9f82770a6f37a5aa1c335 sh -ec 'exec redis-server --requirepass "$REDIS_PASSWORD" --appendonly yes --maxmemory-policy noeviction')
DB_PORT=$(docker port "$pg" 5432/tcp | cut -d: -f2)
REDIS_PORT=$(docker port "$cache" 6379/tcp | cut -d: -f2)
export DB_PORT REDIS_PORT
for _ in {1..40}; do
  if docker exec "$pg" pg_isready -h 127.0.0.1 -U rh -d "$POSTGRES_DB" >/dev/null; then break; fi
  sleep 0.5
done
cd backend
cargo test --locked -p reviewhub two_workers_recover -- --ignored --nocapture
cargo build --locked --bin reviewhub
bin=./target/debug/reviewhub
"$bin" migrate
"$bin" migrate
port=$(python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])')
export BIND_ADDR=127.0.0.1:$port
"$bin" api & api=$!
"$bin" worker & worker=$!
base=http://$BIND_ADDR
for _ in {1..50}; do if curl -fs "$base/health/ready" >/dev/null; then break; fi; sleep 0.2; done
curl -fsS "$base/health/ready" | jq -e '.ready and .redis and .migrations'
curl -fsS "$base/api/v1/openapi.json" | jq -e '.paths["/api/v1/dashboard"] and .paths["/api/v1/auth/login"]'
"$bin" pause
test "$(curl -s -o /dev/null --write-out '%{http_code}' "$base/health/ready")" = 503
test "$(curl -s -o /dev/null --write-out '%{http_code}' "$base/api/v1/auth/config")" = 503
"$bin" resume --reconciled
db() { docker exec "$pg" psql -U rh -d rh_queue_fixture -v ON_ERROR_STOP=1 -qAt -c "$1"; }
endpoint=$(db "SELECT id FROM webhooks")
docker pause "$cache" >/dev/null
test "$(curl -s -o /dev/null --write-out '%{http_code}' "$base/health/ready")" = 503
python3 -c '
import hashlib, hmac, json, os, sys, urllib.request
body = json.dumps(dict(repository=dict(id=5), sender=dict(id=2), action="created",
    comment=dict(id=19, user=dict(id=2), body="ordinary note"), pull_request=dict(number=2))).encode()
headers = {"X-Gitea-Event":"issue_comment", "X-Gitea-Delivery":"demo-repeated",
           "X-Gitea-Signature":hmac.new(os.environ["RH_HOOK_TEST_KEY"].encode(),body,hashlib.sha256).hexdigest()}
for i in range(2):
    with urllib.request.urlopen(urllib.request.Request(sys.argv[1], data=body, headers=headers),timeout=5) as reply:
        assert reply.status == 202
' "$base/hooks/gitea/$endpoint"
test "$(db 'SELECT count(*),sum(duplicates) FROM deliveries WHERE accepted')" = "1|1"
docker unpause "$cache" >/dev/null
docker restart -t 3 "$cache" >/dev/null
for _ in {1..50}; do if curl -fs "$base/health/ready" >/dev/null; then break; fi; sleep 0.2; done
curl -fsS "$base/health/ready" | jq -e '.ready and .redis'
for _ in {1..50}; do
  if [[ $(db "SELECT count(*) FROM outbox_events WHERE kind='events' AND status='done'") = 1 ]]; then break; fi
  sleep 0.5
done
test "$(db "SELECT count(*) FROM outbox_events WHERE kind='events' AND status='done'")" = 1
kill -TERM "$worker" "$api"
wait "$worker"; worker=
wait "$api"; api=
echo 'queue integration and CLI smoke passed'
