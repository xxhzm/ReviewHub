#!/bin/bash
# Run only as the dedicated mirror owner. No URLs or credentials from the bridge.
set -euo pipefail
umask 027
fail() { printf '%s\n' "$1" >&2; exit 1; }
[[ $# == 4 ]] || fail "usage: git-mirror-sync.sh HTTPS_OR_SSH_URL /absolute/new.git sha1|sha256 /absolute/auth"
source_url=$1
mirror=$2
format=$3
auth=$4
[[ $format == sha1 || $format == sha256 ]] || fail "invalid object format"
[[ $auth =~ ^/[a-zA-Z0-9_./-]+$ && -d $auth && ! -L $auth ]] || fail "invalid auth directory"
[[ $mirror == /*.git && ! -L $mirror ]] || fail "invalid mirror directory"
[[ $source_url != *"/../"* && $source_url != *"/./"* ]] || fail "invalid remote"

# Only trusted executable directories belong on PATH. Wipe inherited Git/SSH,
# credential, proxy, tracing and config variables for every Git invocation.
tools_dir=$(cd "$(dirname "$0")" && pwd -P)
clean=(env -i "PATH=$PATH" HOME=/dev/null LC_ALL=C GIT_CONFIG_NOSYSTEM=1
       GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0 GIT_ATTR_NOSYSTEM=1
       GIT_NO_REPLACE_OBJECTS=1 GIT_NO_LAZY_FETCH=1 GIT_TEMPLATE_DIR=)
if [[ $source_url =~ ^https://[a-zA-Z0-9.-]+(:[0-9]+)?/[a-zA-Z0-9._%+/-]+$ ]]; then
    [[ -s $auth/username && -s $auth/password ]] || fail "missing HTTPS credentials"
    clean+=(GIT_ALLOW_PROTOCOL=https "REVIEW_AUTH=$auth" "GIT_ASKPASS=$tools_dir/git-mirror-askpass.sh")
    if [[ -s $auth/ca.pem ]]; then
        clean+=("GIT_SSL_CAINFO=$auth/ca.pem")
    fi
elif [[ $source_url =~ ^ssh://[a-zA-Z0-9._-]+@[a-zA-Z0-9.-]+(:[0-9]+)?/[a-zA-Z0-9._+/-]+$ ]]; then
    [[ -s $auth/identity && -s $auth/known_hosts ]] || fail "missing SSH identity or pinned host key"
    clean+=(GIT_ALLOW_PROTOCOL=ssh GIT_SSH_VARIANT=ssh
        "GIT_SSH_COMMAND=ssh -F /dev/null -i $auth/identity -o IdentitiesOnly=yes -o BatchMode=yes -o StrictHostKeyChecking=yes -o GlobalKnownHostsFile=/dev/null -o UserKnownHostsFile=$auth/known_hosts -o ConnectTimeout=15")
else
    fail "use a canonical HTTPS URL without userinfo or an ssh://user@host/path URL"
fi

cd /
# Refuse unrelated existing repositories. Compare the local config to a fresh
# bare repository before use so local URL rewrites and helpers cannot take over.
stage=$(mktemp -d "$mirror.init.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
run_git() {
    local directory=$1
    shift
    "${clean[@]}" git --git-dir="$directory" -c core.hooksPath=/dev/null \
        -c core.fsmonitor=false -c credential.helper= -c http.followRedirects=false \
        -c http.sslVerify=true -c fetch.fsckObjects=true -c transfer.fsckObjects=true \
        -c gc.auto=0 -c fetch.writeCommitGraph=false -c http.lowSpeedLimit=1 \
        -c http.lowSpeedTime=30 "$@"
}
run_git "$stage" init --quiet --bare --template= --object-format="$format" --initial-branch=main
printf '%s\n' "$source_url" > "$stage/reviewhub-source"
refresh_heads() {
    # No checkout, submodules, remote persistence, tags, arbitrary refs or pushes.
    run_git "$1" fetch --atomic --prune --no-tags --no-write-fetch-head \
        --no-recurse-submodules --no-auto-maintenance --quiet -- "$source_url" '+refs/heads/*:refs/heads/*'
}
if [[ ! -e $mirror ]]; then
    # Do not expose an empty initial baseline when authentication fails.
    refresh_heads "$stage"
    mkdir "$mirror" || fail "another job created this mirror"
    mv "$stage"/* "$mirror"/
else
    [[ -d $mirror && ! -L $mirror/config && ! -e $mirror/commondir &&
       ! -e $mirror/objects/info/alternates && ! -e $mirror/shallow ]] ||
        fail "not a managed complete mirror"
    cmp -s "$stage/config" "$mirror/config" &&
        cmp -s "$stage/reviewhub-source" "$mirror/reviewhub-source" ||
        fail "mirror config, object format or remote changed; provision a new directory"
    refresh_heads "$mirror"
fi
