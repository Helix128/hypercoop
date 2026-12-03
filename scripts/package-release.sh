#!/bin/sh
set -eu

root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
if [ "$#" -ne 1 ]; then
    printf 'Usage: %s RELEASE_DIR\n' "$0" >&2
    exit 2
fi
mkdir -p -- "$1"
release=$(CDPATH='' cd -- "$1" && pwd -P)
version=$(cat "$root/VERSION")
grep -Fqx "version=$version" "$root/scripts/install-release.sh"
cd "$root"
tar -czf "$release/hypercoop.tar.gz" LICENSE VERSION install.sh \
    bin/hypercoop bin/hypercoop_worktree.py internal/adapters/installer.py \
    internal/application/install_policy.py skills/hypercoop
cd "$release"
shasum -a 256 hypercoop.tar.gz > checksums.txt
