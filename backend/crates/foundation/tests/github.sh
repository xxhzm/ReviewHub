#!/usr/bin/env bash
# From backend/. Run only against a fresh loopback pair, never a deployment.
set -euo pipefail
umask 077
[[ -z "${DOCKER_HOST:-}" && $(docker context inspect --format '{{.Endpoints.docker.Host}}') == unix://* ]] || {
  echo "A local Docker socket is required" >&2
  exit 1
}
pg=
cache=
cleanup() {
  if [[ -n "$cache" ]]; then docker stop -t 1 "$cache" >/dev/null || true; fi
  if [[ -n "$pg" ]]; then docker stop -t 1 "$pg" >/dev/null || true; fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
export POSTGRES_PASSWORD="$(openssl rand -hex 32)"
pg=$(docker run -d --rm --tmpfs /var/lib/postgresql/data -e POSTGRES_PASSWORD -p 127.0.0.1::5432 postgres:16-alpine)
cache=$(docker run -d --rm --tmpfs /data -p 127.0.0.1::6379 redis:7.2-alpine)
for i in {1..60}; do
  if docker exec "$pg" pg_isready -h 127.0.0.1 -U postgres >/dev/null &&
     docker exec "$cache" redis-cli ping | grep -q PONG; then break; fi
  sleep .25
done
docker exec "$pg" psql -U postgres -tAc 'select version()'
docker exec "$cache" redis-server --version
port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
export RH_GITHUB_PG="$(docker port "$pg" 5432/tcp)" RH_GITHUB_REDIS="$(docker port "$cache" 6379/tcp)"
export APP_PROFILE=demo REGISTRATION_MODE=invite REDIS_KEY_PREFIX="rh-github-$(openssl rand -hex 6)"
export APP_MASTER_KEY="$(openssl rand -hex 32)" SESSION_SECRET="$(openssl rand -hex 32)"
export RH_TEST_GITHUB_URL="http://127.0.0.1:$port" PUBLIC_BASE_URL="http://127.0.0.1"
export NO_PROXY=127.0.0.1 no_proxy=127.0.0.1
unset FORGE_ALLOWED_URLS DATABASE_URL REDIS_URL SMTP_HOST SMTP_USER SMTP_PASSWORD
cargo test --locked -p foundation --test github -- --ignored
