#!/bin/sh
set -eu

case "$#" in
    0)
        if [ ! -t 0 ]; then
            printf '%s\n' 'Pass codex or claude when running without a terminal.' >&2
            exit 2
        fi
        printf '\nHyperCoop setup\n\n  1  Install for Codex\n  2  Install for Claude Code\n  3  Update Codex\n  4  Update Claude Code\n  q  Quit\n\nChoose an option: '
        read -r choice || exit 1
        case "$choice" in
            1) set -- codex install ;;
            2) set -- claude install ;;
            3) set -- codex update ;;
            4) set -- claude update ;;
            q|Q) exit 0 ;;
            *) printf '%s\n' 'Invalid option.' >&2; exit 2 ;;
        esac ;;
    1|2) ;;
    *) printf '%s\n' 'Usage: install-release.sh [codex|claude [install|update]]' >&2; exit 2 ;;
esac
client=$1
action=${2:-install}
case "$client:$action" in
    codex:install|codex:update|claude:install|claude:update) ;;
    *) printf '%s\n' 'Usage: install-release.sh [codex|claude [install|update]]' >&2; exit 2 ;;
esac

base=https://github.com/Helix128/hypercoop/releases/download/v0.1.0-dev
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
trap 'exit 1' HUP INT TERM
cd "$stage"
for file in hypercoop.tar.gz checksums.txt; do
    curl -fLsS --proto '=https' --proto-redir '=https' "$base/$file" -o "$file"
done
expected=$(awk '$2 == "hypercoop.tar.gz" { print $1 }' checksums.txt)
if ! printf '%s\n' "$expected" | LC_ALL=C grep -Eq '^[0-9a-f]{64}$'; then
    printf '%s\n' 'Missing or invalid archive checksum.' >&2
    exit 1
fi
printf '%s  %s\n' "$expected" hypercoop.tar.gz | shasum -a 256 -c
tar -xzf hypercoop.tar.gz
sh ./install.sh "$action" "$client"
