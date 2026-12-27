#!/usr/bin/env bash
# From the repository root: bash scripts/test-all.sh
set -euo pipefail
cd "$(dirname "$0")/.."
umask 077
root=$(pwd -P)
if [[ -x "$root/.local/cargo/bin/cargo" ]]; then
  export RUSTUP_HOME="$root/.local/rustup" CARGO_HOME="$root/.local/cargo"
  export PATH="$CARGO_HOME/bin:$PATH"
fi
# Never pass deployment variables, ambient test URLs or credentials to fixtures.
if [[ "${1:-}" != --clean ]]; then
  exec env -i PATH="$PATH" HOME="$HOME" LANG="${LANG:-en_US.UTF-8}" \
    RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" \
    GITHUB_ACTIONS="${GITHUB_ACTIONS:-}" GITHUB_STEP_SUMMARY="${GITHUB_STEP_SUMMARY:-}" \
    bash scripts/test-all.sh --clean
fi

for tool in python3 git docker cargo rustc node npm jq curl openssl shasum gzip; do
  command -v "$tool" >/dev/null || { echo "Missing required executable: $tool" >&2; exit 1; }
done
python3 -c 'import sys; sys.exit("Python 3.11+ required" if sys.version_info < (3, 11) else 0)'
export CARGO_TERM_COLOR=never CI=true
export NO_PROXY=localhost,127.0.0.1 PYTHONDONTWRITEBYTECODE=1
summary=${GITHUB_STEP_SUMMARY:-}
unset GITHUB_STEP_SUMMARY
scratch=$(mktemp -d "${TMPDIR:-/tmp}/rh-test.XXXXXXXX")
scratch=$(cd "$scratch" && pwd -P)
network="rh-test-$(openssl rand -hex 10)"
created=false
cleanup() {
  local code=$?
  cd "$root"
  if [[ $created == true ]]; then
    # Only containers labelled with this invocation's random identifier.
    for id in $(docker ps -aq --no-trunc --filter "label=reviewhub.test=$network"); do
      docker rm -fv "$id" >/dev/null || true
    done
    docker network rm "$network" >/dev/null || code=1
  fi
  rm -rf "$scratch"
  exit "$code"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
mkdir -p "$scratch"/{bin,.local,deploy,backend,frontend,log,scripts}
ln -s "$scratch/scripts/e2e-docker.py" "$scratch/bin/docker"
# forge-probe.py resolves both toolchain homes relative to its working directory.
ln -s "$CARGO_HOME" "$scratch/.local/cargo"
ln -s "$RUSTUP_HOME" "$scratch/.local/rustup"
export CARGO_HOME="$scratch/.local/cargo" RUSTUP_HOME="$scratch/.local/rustup"
export CARGO_TARGET_DIR="$scratch/backend/target"
# Snapshot the inputs once. Do not share build targets, npm settings, live env
# files, Compose overrides or generated reports with another checkout or run.
cp -R compose.yaml .env.demo.example tests "$scratch/"
cp deploy/{demo.yaml,mock.py,restore-fixture.sql} "$scratch/deploy/"
cp scripts/{backup.sh,restore.sh,init-demo.sh,test-restore.sh,test-queue.sh,forge-probe.py,e2e-*.py} "$scratch/scripts/"
cp scripts/{git-bridge.py,git-mirror-*.sh,verify-bridge.py,verify-demo.py,gogs-verify.py,test-git-upgrade.sh} "$scratch/scripts/"
cp scripts/verify-{companies,alipay,models,saas}.py "$scratch/scripts/"
# Preserve source modes in the private tree so Dockerfile COPY can reuse build caches.
cp -Rp backend/{Cargo.lock,Cargo.toml,crates,migrations,rust-toolchain.toml,Dockerfile,.dockerignore} "$scratch/backend/"
cp -R frontend/{package.json,package-lock.json,src,public,index.html,tsconfig*.json,vite.config.*,playwright.config.*,e2e} "$scratch/frontend/"
cd "$scratch"
[[ $(docker context inspect --format '{{.Endpoints.docker.Host}}') == unix://* ]] || {
  echo "A local Docker socket is required" >&2; exit 1;
}
docker version --format 'Docker {{.Server.Version}}'
docker compose version
docker network create "$network" >/dev/null
created=true
(cd backend && rustc --version && cargo --version)
node --version
npm --version

backend() { cd "$scratch/backend"; "$@"; }
frontend() { cd "$scratch/frontend"; "$@"; }
companies() {
  local mail_image
  mail_image=$(awk '/image: axllent\/mailpit:.*@sha256:/ {print $2; exit}' deploy/demo.yaml)
  [[ "$mail_image" =~ ^axllent/mailpit:[^@]+@sha256:[a-f0-9]{64}$ ]]
  docker image inspect "$mail_image" >/dev/null 2>&1 || docker pull "$mail_image"
  python3 scripts/verify-companies.py
}
fixture() {
  export RH_DOCKER="$(command -v docker)" RH_NETWORK="$network" RH_SCRATCH="$scratch"
  export PATH="$scratch/bin:$PATH"
  "$@"
}
browser() {
  cd "$scratch/frontend"
  if [[ ! -d '/Applications/Google Chrome.app' ]]; then
    if [[ ${GITHUB_ACTIONS:-} == true ]]; then
      node_modules/.bin/playwright install --with-deps chromium
    else
      node_modules/.bin/playwright install chromium
    fi
  fi
  export PLAYWRIGHT_JSON_OUTPUT_FILE="$scratch/log/playwright.json"
  fixture npm run test:e2e -- --reporter=json
}

# Keep running independent stages after a failure. Suppress raw fixture logs, which
# can include test credentials in subprocess errors or browser failure contexts.
stage() {
  local name=$1 code
  shift
  printf '\n==> %s\n' "$name"
  set +e
  (set -e; "$@") >"$scratch/log/$name.log" 2>&1
  code=$?
  set -e
  printf '%s\t%d\n' "$name" "$code" >> "$scratch/log/status"
  case "$name" in
    help) cat "$scratch/log/$name.log" ;;
    webhook) grep '^Webhook ' "$scratch/log/$name.log" || true ;;
    fmt|clippy|workspace|release|debug|typecheck|build)
      if [[ $code != 0 ]]; then tail -60 "$scratch/log/$name.log"; fi ;;
  esac
  if [[ $code != 0 ]]; then echo "FAILED $name (exit $code)" >&2; fi
}

# Parse the entire sequence up front so edits during a run cannot splice stages.
acceptance() {
  stage fmt backend cargo fmt --all -- --check
  stage clippy backend cargo clippy --locked --workspace --all-targets -- -D warnings
  stage workspace backend cargo test --locked --workspace
  stage release backend cargo build --locked --release --bin reviewhub
  stage help backend ./target/release/reviewhub --help
  stage debug backend cargo build --locked --bin reviewhub
  stage foundation fixture backend bash crates/foundation/tests/isolated.sh
  stage sms fixture backend bash crates/foundation/tests/sms.sh
  stage github-login fixture backend bash crates/foundation/tests/github.sh
  stage retention fixture backend bash crates/foundation/tests/retention_scheduler.sh
  stage git-upgrade bash scripts/test-git-upgrade.sh
  stage forge fixture env FORGE_INTEGRATION=1 python3 scripts/forge-probe.py
  # These fixtures use their own short-lived services, Docker environments and cleanup.
  stage gogs python3 scripts/gogs-verify.py
  stage bridge-unit python3 tests/fixtures/bridge/test_bridge.py
  stage bridge python3 scripts/verify-bridge.py
  stage companies companies
  stage alipay python3 scripts/verify-alipay.py
  stage models python3 scripts/verify-models.py
  stage saas python3 scripts/verify-saas.py
  stage reviews fixture python3 tests/fixtures/reviews/integration.py
  stage queue fixture bash scripts/test-queue.sh
  stage restore bash scripts/test-restore.sh
  stage webhook fixture python3 scripts/e2e-webhook.py
  stage npm-ci frontend npm ci --no-audit --no-fund
  stage typecheck frontend npm run typecheck
  stage build frontend npm run build
  stage playwright browser
  python3 scripts/e2e-report.py "$scratch/log" "$summary"
}
acceptance
