#!/bin/sh
set -eu
root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
python3 -I -B - "$root" <<'PY'
import sys
sys.path.insert(0, sys.argv[1] + "/internal/application")
from install_policy import InstallError, check_skill, desired_clients

assert desired_clients("update", {"claude": "claude"}, {"codex": "codex"}) == {
    "claude": "claude", "codex": "codex",
}
assert desired_clients("uninstall", {"claude": "claude"}, {"codex": "codex"}) == {"codex": "codex"}
assert desired_clients("uninstall", {"codex": "codex"}, {"codex": "codex"}) == {}


def check(action, contents, managed, historical, expected=None):
    try:
        check_skill(
            action, "/skill", contents, {"SKILL.md": "new"}, managed=managed,
            historical=historical, permitted={"SKILL.md"},
        )
    except InstallError as error:
        assert expected and expected in str(error), str(error)
    else:
        assert expected is None, expected


check("install", None, False, False)
check("uninstall", None, False, False)
check("update", {"SKILL.md": "old"}, False, False, "unmanaged")
check("update", {"secret": "data"}, True, False, "Unexpected files")
check("install", {"SKILL.md": "new"}, True, False)
check("install", {"SKILL.md": "old"}, True, False, "Use update")
check("update", {"SKILL.md": "old"}, True, False)
check("update", {"SKILL.md": "old"}, False, True)
check("uninstall", {"SKILL.md": "old"}, True, False)
PY
printf 'Installer policy checks passed\n'
