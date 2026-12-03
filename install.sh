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
source_skill="$root/skills/hypercoop"
target="$skills/hypercoop"
marker=.hypercoop-installed
if [ -L "$target" ] || { [ -e "$target" ] && [ ! -f "$target/$marker" ]; }; then
    printf 'Existing unmanaged skill at %s\n' "$target" >&2
    exit 1
fi

if [ -L "$target/$marker" ] || [ -L "$target/references" ] ||
    [ -L "$target/SKILL.md" ] || [ -L "$target/references/clients.md" ]; then
    printf 'Unexpected symlink in %s\n' "$target" >&2
    exit 1
fi

if [ "$1" = uninstall ]; then
    if [ -f "$target/$marker" ]; then
        rm -f -- "$target/SKILL.md" "$target/references/clients.md" "$target/$marker"
        rmdir -- "$target/references" "$target"
    fi
    exit
fi

if [ -f "$target/$marker" ]; then
    if [ "$1" = install ] && ! diff -qr -x "$marker" "$source_skill" "$target"; then
        printf 'Use update to replace the managed skill at %s\n' "$target" >&2
        exit 1
    fi
fi
mkdir -p -- "$skills"
staging=$(mktemp -d "$skills/.hypercoop.XXXXXX")
trap 'rm -rf -- "$staging"' EXIT
cp -R -- "$source_skill/." "$staging/"
touch "$staging/$marker"
if [ -d "$target" ]; then
    # Stage beside each destination so a reader never sees a truncated file.
    mv -- "$staging/references/clients.md" "$target/references/clients.md"
    mv -- "$staging/SKILL.md" "$target/SKILL.md"
else
    mv -T -- "$staging" "$target"
fi
printf '%s\n' "$target"
