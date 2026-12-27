#!/usr/bin/env bash
# Run from backend/. No deployment credentials or networked test dependencies.
set -euo pipefail
id="rh-sms-$(openssl rand -hex 6)"
pg=
cache=
cleanup() {
  if [[ -n "$pg" ]]; then docker stop -t 1 "$pg" >/dev/null || true; fi
  if [[ -n "$cache" ]]; then docker stop -t 1 "$cache" >/dev/null || true; fi
}
trap cleanup EXIT
export POSTGRES_PASSWORD="$(openssl rand -hex 32)"
pg=$(docker run -d --rm --name "$id-pg" --tmpfs /var/lib/postgresql/data -e POSTGRES_PASSWORD -p 127.0.0.1::5432 postgres:16-alpine)
cache=$(docker run -d --rm --name "$id-redis" --tmpfs /data -p 127.0.0.1::6379 redis:7.2-alpine)
export RH_TEST_PG="$(docker port "$pg" 5432/tcp)"
export RH_TEST_REDIS="$(docker port "$cache" 6379/tcp)"
export APP_MASTER_KEY="$(openssl rand -hex 32)" SESSION_SECRET="$(openssl rand -hex 32)"
export APP_PROFILE=demo REGISTRATION_MODE=invite REDIS_KEY_PREFIX="$id"
export PUBLIC_BASE_URL=http://127.0.0.1 NO_PROXY=127.0.0.1
export RH_TEST_SMS_URL="http://127.0.0.1:$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')"
for i in {1..60}; do
  if docker exec "$pg" pg_isready -h 127.0.0.1 -U postgres >/dev/null; then break; fi
  sleep .25
done
docker exec "$pg" psql -U postgres -tAc 'select version()'
docker exec "$cache" redis-server --version
cargo test --locked -p foundation --test sms -- --ignored
