#!/bin/sh
set -eu

root=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
if ! command -v python3 >/dev/null 2>&1; then
    printf '%s\n' 'Hypercoop requires Python 3.9 or newer.' >&2
    exit 1
fi
exec python3 -I "$root/internal/adapters/installer.py" "$@"
