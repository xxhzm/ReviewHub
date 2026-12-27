#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
umask 077
file=${1:-.env.demo}
[[ "$(basename "$file")" == .env.demo* && "$file" != .env.demo.example && ! -e "$file" && ! -L "$file" ]] || { echo 'Choose a new .env.demo* file' >&2; exit 1; }
set -C
while IFS= read -r line; do
  case "$line" in
    APP_MASTER_KEY=|SESSION_SECRET=|POSTGRES_PASSWORD=|REDIS_PASSWORD=|MODEL_API_KEY=)
      printf '%s%s\n' "$line" "$(openssl rand -hex 32)" ;;
    *) printf '%s\n' "$line" ;;
  esac
done < .env.demo.example > "$file"
chmod 600 "$file"
