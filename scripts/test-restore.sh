#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
umask 077
# All runtime variables below are isolated from an existing .env or caller's exported credentials.
if [[ "${1:-}" != --isolated ]]; then
  exec env -i HOME="$HOME" PATH="$PATH" bash scripts/test-restore.sh --isolated
fi
id=$(openssl rand -hex 8)
src=rhbackup-$id
dst=restore-$id
work=$(mktemp -d "$PWD/deploy/.restore.XXXXXXXX")
export COMPOSE_ENV_FILES="$work/.env.demo" COMPOSE_PROJECT_NAME="$src"
export REVIEWHUB_IMAGE="rh-backup-$id:0.1"
bash scripts/init-demo.sh "$COMPOSE_ENV_FILES"
cleanup() {
  for project in "$src" "$dst"; do
    docker compose -p "$project" down >/dev/null || continue
    for suffix in pgdata redisdata; do
      volume="${project}_${suffix}"
      if [[ $(docker volume inspect --format '{{ index .Labels "com.docker.compose.project" }}' "$volume" 2>/dev/null) == "$project" ]]; then
        docker volume rm "$volume" >/dev/null
      fi
    done
  done
  docker image rm "$REVIEWHUB_IMAGE" >/dev/null || true
  rm -f "$COMPOSE_ENV_FILES" "$work"/backup/{SHA256SUMS,images.txt,settings.json,reviewhub.sql.gz}
  rmdir "$work/backup" "$work" 2>/dev/null || true
}
trap cleanup EXIT
db() {
  docker compose exec -T postgres sh -ec 'exec psql -X -qAt -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "$POSTGRES_DB" "$@"' sh "$@"
}
docker compose config --quiet
docker compose build migrate
docker compose up --wait --wait-timeout 100 -d postgres
docker compose run --rm --no-deps migrate
db < deploy/restore-fixture.sql
docker compose down
docker compose up -d --wait postgres
docker compose run --rm --no-deps migrate
counts="SELECT (SELECT count(*) FROM users),(SELECT count(*) FROM repositories),(SELECT count(*) FROM policy_versions),(SELECT count(*) FROM review_runs WHERE decision='FAIL'),(SELECT count(*) FROM audit_events),(SELECT count(*) FROM review_resources WHERE config->>'text'='sample'),(SELECT count(*) FROM outbox_events WHERE status='pending' AND attempt=0)"
test "$(db -c "$counts")" = '1|1|1|1|1|1|1'
bash scripts/backup.sh "$work/backup"
export COMPOSE_PROJECT_NAME="$dst"
bash scripts/restore.sh "$work/backup"
docker compose up -d --no-build --scale worker=2 worker api
docker compose exec -T api reviewhub migrate
sleep 3
test "$(db -c 'SELECT paused FROM rh_runtime')" = t
test "$(db -c "$counts")" = '1|1|1|1|1|1|1'
if docker compose exec -T api reviewhub health >/dev/null 2>&1; then echo 'unexpected readiness during restore' >&2; exit 1; fi
echo 'A01 and A23 passed with the restored deployment paused.'
