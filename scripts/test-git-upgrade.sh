#!/usr/bin/env bash
# Upgrade a populated 0004 schema in a disposable, networkless PostgreSQL.
set -euo pipefail
cd "$(dirname "$0")/.."
umask 077
image=$(awk '/image: postgres:16-alpine@sha256:/ {print $2; exit}' compose.yaml)
[[ "$image" =~ ^postgres:16-alpine@sha256:[a-f0-9]{64}$ ]]
[[ "$(docker context inspect --format '{{.Endpoints.docker.Host}}')" == unix://* ]]
export POSTGRES_PASSWORD="$(openssl rand -hex 32)"
cid=$(docker run --rm -d --network none --tmpfs /var/lib/postgresql/data \
  -e POSTGRES_DB=reviewhub_demo -e POSTGRES_PASSWORD "$image")
trap 'docker rm -fv "$cid" >/dev/null' EXIT
for i in {1..100}; do
  if docker exec "$cid" pg_isready -h 127.0.0.1 -U postgres >/dev/null; then break; fi
  sleep 0.25
done
cat backend/migrations/000[1-4]_*.sql deploy/restore-fixture.sql \
    tests/fixtures/git/before-upgrade.sql backend/migrations/000[56]_*.sql \
    tests/fixtures/git/after-upgrade.sql backend/migrations/000[789]_*.sql \
    backend/migrations/001[012]_*.sql tests/fixtures/git/after-saas-upgrade.sql |
  docker exec -i "$cid" psql -Xq -U postgres -d reviewhub_demo -v ON_ERROR_STOP=1
echo "Verified populated schema 0004 -> 0006 -> 0012, preserved hooks, reports and delivery constraints"
