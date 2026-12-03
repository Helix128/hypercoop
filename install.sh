#!/bin/sh
set -eu

usage() {
    printf 'Usage: %s install|update|uninstall codex|claude\n' "$0" >&2
    exit 2
}

[ "$#" -eq 2 ] || usage
case "$1" in install|update|uninstall) ;; *) usage ;; esac
case "$2" in
    codex) skills="${HYPERCOOP_SKILLS_DIR:-$HOME/.agents/skills}" ;;
    claude) skills="${HYPERCOOP_SKILLS_DIR:-${CLAUDE_CONFIG_DIR:-$HOME/.claude}/skills}" ;;
    *) usage ;;
esac

root=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
. "$root/internal/application/install.sh"
. "$root/internal/adapters/skill-files.sh"

source_skill="$root/skills/hypercoop"
target="$skills/hypercoop"
marker=.hypercoop-installed

status=0
install_skill "$1" || status=$?
case "$status" in
    3) printf 'Existing unmanaged skill at %s\n' "$target" >&2 ;;
    4) printf 'Unexpected symlink in %s\n' "$target" >&2 ;;
    5) printf 'Use update to replace the managed skill at %s\n' "$target" >&2 ;;
    *) exit "$status" ;;
esac
exit 1
