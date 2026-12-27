#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
src=${1:?supply a trusted backup directory}
project=${COMPOSE_PROJECT_NAME:?set COMPOSE_PROJECT_NAME=restore-<new-id>}
[[ "$project" =~ ^restore-[a-z0-9-]+$ ]] || { echo 'Only a new restore-* project is allowed' >&2; exit 1; }
(cd "$src" && shasum -a 256 -c SHA256SUMS && gzip -t reviewhub.sql.gz)
db() {
  docker compose -p "$project" exec -T postgres sh -ec 'exec psql -X -qAt -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "$POSTGRES_DB" "$@"' sh "$@"
}
if [[ -n "$(docker compose -p "$project" ps -q api worker web)" ]]; then echo 'Stop the destination application first' >&2; exit 1; fi
docker compose -p "$project" up -d --wait postgres
test "$(db -c "SELECT count(*) FROM pg_tables WHERE schemaname='public'")" = 0 || { echo 'Refusing nonempty destination' >&2; exit 1; }
# The restore and the pause flag commit together. A truncated dump cannot send COMMIT.
{
  printf 'BEGIN;\n'
  gzip -dc "$src/reviewhub.sql.gz" || exit 1
  printf '\nUPDATE public.rh_runtime SET paused=true,changed_at=now();\nCOMMIT;\n'
} | db
test "$(db -c 'SELECT paused FROM rh_runtime WHERE singleton')" = t
db -c "SELECT json_build_object('accounts',(SELECT count(*) FROM users),'repositories',(SELECT count(*) FROM repositories),'policies',(SELECT count(*) FROM policy_versions),'reports',(SELECT count(*) FROM review_runs),'audit',(SELECT count(*) FROM audit_events),'knowledge',(SELECT count(*) FROM review_resources))"
db -c 'SELECT status,count(*) FROM outbox_events GROUP BY status ORDER BY status'
echo 'Restored with application writes and workers paused. Reconcile remote state before enabling.'
