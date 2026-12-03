#!/bin/sh
set -eu

exec bash -c "$(cat <<'HYPERCOOP_INSTALLER'
set -eu

version=0.2.0-dev
project=$(pwd -P)
interactive=0
scope=user
clients=()
if [[ $# -eq 0 ]]; then
    if [[ ! -t 1 ]] || ! { exec 3</dev/tty; } 2>/dev/null; then
        printf '%s\n' 'Usage: install-release.sh codex|claude|both [user|project]' >&2
        exit 2
    fi
    interactive=1
    cursor=0
    codex=0
    claude=0
    if command -v codex >/dev/null; then codex=1; fi
    if command -v claude >/dev/null; then claude=1; fi
    reset=$'\e[0m'
    dim=$'\e[90m'
    mint=$'\e[1;38;5;48m'
    white=$'\e[1;37m'
    border='──────────────────────────────────────────────────────────────────'
    row() {
        local label=$1 styled=${2:-$1}
        printf '%s│%s %s%*s %s│%s\n' "$dim" "$reset" "$styled" "$((64 - ${#label}))" '' "$dim" "$reset"
    }
    skill_row() {
        local index=$1 enabled=$2 client=$3 pointer='  ' box='[ ]' style=$dim
        if [[ $cursor -eq $index ]]; then pointer='▸ '; fi
        if [[ $enabled -eq 1 ]]; then box='[x]'; style=$mint; fi
        row "$pointer$box $client" "$mint$pointer$style$box$reset $white$client$reset"
    }
    restore_cursor() { printf '\e[?25h'; }
    trap restore_cursor EXIT
    trap 'exit 1' HUP INT TERM
    printf '\e[?25l'
    while :; do
        printf '\e[2J\e[H%s╭%s╮%s\n' "$dim" "$border" "$reset"
        row '◆ hypercoop' "${mint}◆ hypercoop$reset"
        printf '%s├%s┤%s\n' "$dim" "$border" "$reset"
        row "Skill and CLI · $version" "${white}Skill and CLI$reset ${dim}· $version$reset"
        skill_row 0 "$codex" Codex
        skill_row 1 "$claude" 'Claude Code'
        pointer='  '
        if [[ $cursor -eq 2 ]]; then pointer='▸ '; fi
        row "${pointer}Scope: $scope" "$mint$pointer${white}Scope:$reset $mint$scope$reset"
        printf '%s├%s┤%s\n' "$dim" "$border" "$reset"
        row '↑↓ move · space toggle · a all · enter review · q quit' "${dim}↑↓ move · space toggle · a all · enter review · q quit$reset"
        printf '%s╰%s╯%s\n' "$dim" "$border" "$reset"
        IFS= read -rsn1 key <&3 || exit 1
        case "$key" in
            $'\e')
                IFS= read -rsn2 -t 0.2 key <&3 || continue
                case "$key" in
                    '[A') cursor=$(((cursor + 2) % 3)) ;;
                    '[B') cursor=$(((cursor + 1) % 3)) ;;
                esac ;;
            ' ')
                case "$cursor" in
                    0) codex=$((1 - codex)) ;;
                    1) claude=$((1 - claude)) ;;
                    2) if [[ $scope == user ]]; then scope=project; else scope=user; fi ;;
                esac ;;
            a) codex=1; claude=1 ;;
            '')
                if [[ $codex -eq 1 ]]; then clients+=(codex); fi
                if [[ $claude -eq 1 ]]; then clients+=(claude); fi
                if [[ ${#clients[@]} -gt 0 ]]; then break; fi ;;
            q|Q) printf '%s\n' 'Installation cancelled.'; exit 0 ;;
        esac
    done
    restore_cursor
    trap - EXIT
elif [[ $# -le 2 && ( $1 == codex || $1 == claude || $1 == both ) && ( ${2:-user} == user || ${2:-user} == project ) ]]; then
    clients=("$1")
    scope=${2:-user}
else
    printf '%s\n' 'Usage: install-release.sh codex|claude|both [user|project]' >&2
    exit 2
fi

if ! python3 -I -c 'import sys; sys.exit(sys.version_info < (3, 9))'; then
    printf '%s\n' 'Hypercoop requires Python 3.9 or newer.' >&2
    exit 1
fi
if [[ ${#clients[@]} -gt 1 ]]; then client=both; else client=${clients[0]}; fi
base=https://github.com/Helix128/hypercoop/releases/download/v$version
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
trap 'exit 1' HUP INT TERM
for file in hypercoop.tar.gz checksums.txt; do
    curl -fLsS --max-filesize 16777216 --proto '=https' --proto-redir '=https' "$base/$file" -o "$stage/$file"
done
python3 -I - "$stage" "$version" <<'PYTHON'
import hashlib
from pathlib import Path, PurePosixPath
import re
import sys
import tarfile

stage = Path(sys.argv[1])
release = sys.argv[2]
checksum = stage / "checksums.txt"
artifact = stage / "hypercoop.tar.gz"
if checksum.stat().st_size > 65536 or artifact.stat().st_size > 16 * 1024 * 1024:
    sys.exit("Release download exceeds the size limit.")
matches = [
    line.split()[0] for line in checksum.read_text(encoding="utf-8").splitlines()
    if len(line.split()) == 2 and line.split()[1] == "hypercoop.tar.gz"
]
if len(matches) != 1 or not re.fullmatch(r"[a-f0-9]{64}", matches[0]):
    sys.exit("Missing or invalid archive checksum.")
if hashlib.sha256(artifact.read_bytes()).hexdigest() != matches[0]:
    sys.exit("Hypercoop archive checksum mismatch.")
required = {
    "LICENSE", "VERSION", "install.sh", "bin/hypercoop", "bin/hypercoop_worktree.py",
    "internal/application/install_policy.py", "internal/adapters/installer.py",
    "skills/hypercoop/SKILL.md", "skills/hypercoop/references/clients.md",
    "skills/hypercoop/references/workflow.md", "skills/hypercoop/references/roundtable.md",
}
directories = {
    str(parent) for file in required for parent in PurePosixPath(file).parents if str(parent) != "."
}
seen = set()
total = 0
try:
    with tarfile.open(artifact, "r:gz") as archive:
        for member in archive:
            name = member.name
            path = PurePosixPath(name)
            if (
                path.is_absolute() or ".." in path.parts or str(path) != name or name in seen
                or len(seen) >= 128 or "\\" in name
                or not (
                    (member.isdir() and (name in directories or name.startswith("skills/hypercoop/")))
                    or (member.type in (tarfile.REGTYPE, tarfile.AREGTYPE)
                        and (name in required or name.startswith("skills/hypercoop/references/")))
                )
            ):
                sys.exit(f"Unexpected archive entry: {name!r}")
            seen.add(name)
            total += member.size
            if total > 16 * 1024 * 1024:
                sys.exit("Expanded release exceeds the size limit.")
            dest = stage / path
            if member.isdir():
                dest.mkdir(parents=True, exist_ok=True)
            else:
                dest.parent.mkdir(parents=True, exist_ok=True)
                with dest.open("xb") as out:
                    out.write(archive.extractfile(member).read())
except (OSError, tarfile.TarError, EOFError) as error:
    sys.exit(f"Invalid Hypercoop archive: {error}")
if not required <= seen or (stage / "VERSION").read_text(encoding="utf-8").strip() != release:
    sys.exit("Hypercoop release is incomplete or has an unexpected version.")
PYTHON
cd "$project"
if [[ $interactive == 1 ]]; then
    sh "$stage/install.sh" update "$client" "$scope" --preview
    printf '%s\n' 'Press Enter to apply, or q to cancel.'
    IFS= read -rsn1 key <&3 || exit 1
    if [[ -n $key ]]; then
        printf '%s\n' 'Installation cancelled.'
        exit 0
    fi
fi
sh "$stage/install.sh" update "$client" "$scope"
HYPERCOOP_INSTALLER
)" hypercoop-installer "$@"
