#!/bin/sh
# Called only by the administrator's Git HTTPS sync job (LC_ALL=C).
set -eu
case "$1" in
    Username*) exec cat "$REVIEW_AUTH/username" ;;
    Password*) exec cat "$REVIEW_AUTH/password" ;;
    *) exit 1 ;;
esac
