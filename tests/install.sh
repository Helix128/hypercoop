#!/bin/sh
set -eu

root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
test_root=$(mktemp -d)
trap 'rm -rf -- "$test_root"' EXIT

for client in codex claude; do
    export HYPERCOOP_SKILLS_DIR="$test_root/$client"
    target=$("$root/install.sh" install "$client")
    cmp "$root/skills/hypercoop/SKILL.md" "$target/SKILL.md"
    "$root/install.sh" install "$client" >/dev/null
    printf '\nold\n' >> "$target/SKILL.md"
    if "$root/install.sh" install "$client" >/dev/null 2>&1; then
        exit 1
    fi
    "$root/install.sh" update "$client" >/dev/null
    cmp "$root/skills/hypercoop/references/clients.md" "$target/references/clients.md"
    cmp "$root/skills/hypercoop/SKILL.md" "$target/SKILL.md"
    mv "$target/references" "$test_root/$client-references"
    ln -s "$test_root/$client-references" "$target/references"
    if "$root/install.sh" uninstall "$client" >/dev/null 2>&1; then
        exit 1
    fi
    test -f "$test_root/$client-references/clients.md"
    rm "$target/references"
    mv "$test_root/$client-references" "$target/references"
    "$root/install.sh" uninstall "$client"
    test ! -e "$target"

    mkdir -p "$target"
    printf 'unmanaged\n' > "$target/SKILL.md"
    if "$root/install.sh" update "$client" >/dev/null 2>&1; then
        exit 1
    fi
    test "$(cat "$target/SKILL.md")" = unmanaged
done

if "$root/install.sh" install antigravity >/dev/null 2>&1; then
    exit 1
fi
printf 'Installer checks passed\n'
