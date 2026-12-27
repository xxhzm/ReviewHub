#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
umask 077
dest=${1:-backups/$(date -u +%Y%m%dT%H%M%SZ)}
mkdir -p "$(dirname "$dest")"
mkdir "$dest"
# All review knowledge, documents and encrypted credential references are in PG.
docker compose exec -T postgres sh -ec 'exec pg_dump -U "$POSTGRES_USER" -d "$POSTGRES_DB" --no-owner --no-privileges' | gzip > "$dest/reviewhub.sql.gz.partial"
mv "$dest/reviewhub.sql.gz.partial" "$dest/reviewhub.sql.gz"
docker compose config --images > "$dest/images.txt"
# Allow-list non-secret configuration. Keep the full env file in separate escrow.
docker compose config --format json | jq '.services.api.environment | {APP_PROFILE,PUBLIC_BASE_URL,HOOK_BASE_URL,FORGE_ALLOWED_URLS,REGISTRATION_MODE,SMTP_HOST,SMTP_PORT,SMTP_FROM,MODEL_BASE_URL,MODEL_NAME,MODEL_ALLOW_PRIVATE,WORKER_CONCURRENCY,TASK_TIMEOUT_SECONDS,MAX_RETRIES,EXCEPTION_TTL_HOURS,DB_POOL_SIZE}' > "$dest/settings.json"
(cd "$dest" && shasum -a 256 reviewhub.sql.gz images.txt settings.json > SHA256SUMS)
echo "Backup complete at $dest. Retain the matching key versions in separate protected storage."
