#!/usr/bin/env bash
# Run from backend after building the reviewhub binary. Only disposable loopback services.
set -euo pipefail
bin=./target/debug/reviewhub
test -x "$bin"
prefix="rh-retention-$(openssl rand -hex 6)"
pg=
cache=
first=
second=
cleanup() {
  for pid in "$first" "$second"; do
    if [[ -n "$pid" ]]; then
      kill "$pid" 2>/dev/null || true
      wait "$pid" || true
    fi
  done
  if [[ -n "$pg" ]]; then docker stop -t 1 "$pg" >/dev/null; fi
  if [[ -n "$cache" ]]; then docker stop -t 1 "$cache" >/dev/null; fi
}
trap cleanup EXIT
export POSTGRES_PASSWORD="$(openssl rand -hex 32)" REDIS_PASSWORD="$(openssl rand -hex 32)"
pg=$(docker run --rm -d --name "$prefix-pg" --tmpfs /var/lib/postgresql/data -e POSTGRES_PASSWORD -p 127.0.0.1::5432 postgres:16-alpine)
cache=$(docker run --rm -d --name "$prefix-redis" --tmpfs /data -e REDIS_PASSWORD -p 127.0.0.1::6379 redis:7.2-alpine sh -c 'exec redis-server --requirepass "$REDIS_PASSWORD"')
pg_addr=$(docker port "$pg" 5432/tcp)
cache_addr=$(docker port "$cache" 6379/tcp)
for i in {1..60}; do
  if docker exec "$pg" pg_isready -h 127.0.0.1 -U postgres >/dev/null; then break; fi
  sleep .25
done
sql() {
  docker exec "$pg" psql -U postgres -v ON_ERROR_STOP=1 -qtAc "$1"
}
export POSTGRES_USER=postgres POSTGRES_DB=postgres DB_HOST=127.0.0.1 REDIS_HOST=127.0.0.1
export DB_PORT="${pg_addr##*:}" REDIS_PORT="${cache_addr##*:}" REDIS_KEY_PREFIX="$prefix"
export APP_PROFILE=demo BIND_ADDR=127.0.0.1:0 PUBLIC_BASE_URL=http://127.0.0.1
export APP_MASTER_KEY="$(openssl rand -hex 32)" SESSION_SECRET="$(openssl rand -hex 32)"
unset HOOK_BASE_URL MODEL_BASE_URL MODEL_API_KEY SMTP_HOST SMTP_PASSWORD SMTP_USER
"$bin" migrate
sql "INSERT INTO verification_tokens(email,purpose,digest,expires_at)
     SELECT n||'@example.test','reset',n::text,now()-interval '8 days' FROM generate_series(1,501) n;
     INSERT INTO verification_tokens(email,purpose,digest,expires_at) VALUES
     ('valid@example.test','verify','valid',now()+interval '1 hour'),
     ('grace@example.test','verify','grace',now()-interval '6 days')"
"$bin" api & first=$!
"$bin" api & second=$!
sleep 9
kill -0 "$first" "$second"
count=$(sql 'SELECT count(*) FROM verification_tokens')
echo "After 9 seconds, rows remaining: $count"
test "$count" = 3
sleep 60
kill -0 "$first" "$second"
rows=$(sql "SELECT string_agg(digest,',' ORDER BY digest) FROM verification_tokens")
test "$rows" = grace,valid
echo "After 69 seconds, the grace-period and valid rows remain."
