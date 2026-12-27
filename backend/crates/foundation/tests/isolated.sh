#!/usr/bin/env bash
# From backend/. No inherited deployment credentials or external databases.
set -euo pipefail
id="rh-foundation-$(openssl rand -hex 6)"
pg=
cache=
cleanup() {
  if [[ -n "$pg" ]]; then docker stop -t 1 "$pg" >/dev/null; fi
  if [[ -n "$cache" ]]; then docker stop -t 1 "$cache" >/dev/null; fi
}
trap cleanup EXIT
export POSTGRES_PASSWORD="$(openssl rand -hex 32)"
pg=$(docker run -d --rm --name "$id-pg" --tmpfs /var/lib/postgresql/data -e POSTGRES_PASSWORD -p 127.0.0.1::5432 postgres:16-alpine)
cache=$(docker run -d --rm --name "$id-redis" --tmpfs /data -p 127.0.0.1::6379 redis:7.2-alpine)
export RH_TEST_PG="$(docker port "$pg" 5432/tcp)"
export RH_TEST_REDIS="$(docker port "$cache" 6379/tcp)"
export APP_MASTER_KEY="$(openssl rand -hex 32)" SESSION_SECRET="$(openssl rand -hex 32)"
export APP_PROFILE=demo DEMO_GITEA_PORT=23123 REGISTRATION_MODE=invite REDIS_KEY_PREFIX="$id"
export SMTP_HOST=127.0.0.1 SMTP_USER='' SMTP_PASSWORD='' SMTP_FROM='review@example.test'
export SMTP_PORT="$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')"
export PUBLIC_BASE_URL=http://127.0.0.1 NO_PROXY=127.0.0.1
for i in {1..60}; do
  if docker exec "$pg" pg_isready -h 127.0.0.1 -U postgres >/dev/null; then break; fi
  sleep .25
done
docker exec "$pg" psql -U postgres -tAc 'select version()'
docker exec "$cache" redis-server --version
cargo test --locked -p foundation --test isolated -- --ignored
