#!/bin/sh
set -eu

root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
test_root=$(mktemp -d)
trap 'rm -rf -- "$test_root"' EXIT
export HOME="$test_root/user home"
mkdir -p "$HOME"
unset CLAUDE_CONFIG_DIR
binary="$HOME/.local/bin/hypercoop"

for client in codex claude; do
    export HYPERCOOP_SKILLS_DIR="$test_root/$client"
    target=$("$root/install.sh" install "$client")
    cmp "$root/skills/hypercoop/SKILL.md" "$target/SKILL.md"
    "$binary" --version | grep -F "$(cat "$root/VERSION")" >/dev/null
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
    test ! -e "$binary"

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
unset HYPERCOOP_SKILLS_DIR
export CLAUDE_CONFIG_DIR="$test_root/Claude config"
legacy="$HOME/.agents/skills/hypercoop"
mkdir -p "$legacy/references"
touch "$legacy/.hypercoop-installed"
printf 'legacy\n' > "$legacy/SKILL.md"
"$root/install.sh" update both user >/dev/null 2>"$test_root/paths"
grep -F 'add its directory to PATH' "$test_root/paths" >/dev/null
test -x "$binary"
test -f "$CLAUDE_CONFIG_DIR/skills/hypercoop/SKILL.md"
cmp "$root/skills/hypercoop/SKILL.md" "$legacy/SKILL.md"
printf 'stale\n' > "$CLAUDE_CONFIG_DIR/skills/hypercoop/SKILL.md"
"$root/install.sh" update codex >/dev/null
cmp "$root/skills/hypercoop/SKILL.md" "$CLAUDE_CONFIG_DIR/skills/hypercoop/SKILL.md"
"$root/install.sh" uninstall claude
test -x "$binary"
test ! -e "$CLAUDE_CONFIG_DIR/skills/hypercoop"
test -f "$legacy/SKILL.md"
mkdir -p "$HOME/.local/state/hypercoop/runs"
printf 'history\n' > "$HOME/.local/state/hypercoop/runs/keep"
"$root/install.sh" uninstall codex
test ! -e "$binary"
test -f "$HOME/.local/state/hypercoop/runs/keep"

project="$test_root/project path"
mkdir "$project"
cd "$project"
mkdir -p .hypercoop/bin
printf 'external executable\n' > .hypercoop/bin/hypercoop
if "$root/install.sh" update both project >/dev/null 2>&1; then
    exit 1
fi
test ! -e .agents/skills/hypercoop
test "$(cat .hypercoop/bin/hypercoop)" = 'external executable'
rm .hypercoop/bin/hypercoop
"$root/install.sh" update both project >/dev/null
test -x .hypercoop/bin/hypercoop
test -f .agents/skills/hypercoop/SKILL.md
test -f .claude/skills/hypercoop/SKILL.md
printf 'user notes\n' > .claude/skills/hypercoop/notes
if "$root/install.sh" uninstall both project >/dev/null 2>&1; then
    exit 1
fi
test "$(cat .claude/skills/hypercoop/notes)" = 'user notes'
test -f .agents/skills/hypercoop/SKILL.md
rm .claude/skills/hypercoop/notes
"$root/install.sh" uninstall both project
test ! -e .hypercoop/bin/hypercoop
test ! -e .agents/skills/hypercoop
test ! -e .claude/skills/hypercoop
printf 'Installer checks passed\n'
