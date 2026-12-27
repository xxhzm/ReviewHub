#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
[[ -f .env.demo ]] || bash scripts/init-demo.sh
grep -qx 'APP_PROFILE=demo' .env.demo
# The production .env and exported application secrets must never enter the demo.
demo() {
  env -i PATH="$PATH" HOME="$HOME" docker compose -p reviewhub-demo --env-file .env.demo -f compose.yaml -f deploy/demo.yaml --profile demo "$@"
}
demo config --quiet
demo up -d --build --wait --wait-timeout 180 --scale worker=2
demo ps
bash scripts/smoke.sh "http://127.0.0.1:$(sed -n 's/^WEB_PORT=//p' .env.demo)"
