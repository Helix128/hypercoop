#!/bin/sh
set -eu

root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
. "$root/internal/application/install.sh"

skill_files_state() { printf '%s\n' "$fixture_state"; }
skill_files_match() { return "$match_status"; }
skill_files_write() { printf 'write\n'; }
skill_files_remove() { printf 'remove\n'; }

check() {
    fixture_state=$1
    match_status=$2
    expected_status=$4
    actual_status=0
    output=$(install_skill "$3") || actual_status=$?
    [ "$actual_status" -eq "$expected_status" ] && [ "$output" = "${5:-}" ] ||
        { printf 'Unexpected result for %s on %s\n' "$3" "$1" >&2; exit 1; }
}

check missing 1 install 0 write
check missing 1 uninstall 0
check unmanaged 1 update 3
check symlink 1 uninstall 4
check managed 0 install 0 write
check managed 1 install 5
check managed 1 update 0 write
check managed 1 uninstall 0 remove
printf 'Installer policy checks passed\n'
