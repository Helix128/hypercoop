#!/bin/sh
set -eu

exec bash -c "$(cat <<'HYPERCOOP_INSTALLER'
set -eu

project=$(pwd -P)
scope=user
clients=()
if [[ $# -eq 0 ]]; then
    if [[ ! -t 1 ]] || ! { exec 3</dev/tty; } 2>/dev/null; then
        printf '%s\n' 'Usage: install-release.sh codex|claude [user|project]' >&2
        exit 2
    fi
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
        row 'Skill (SKILL.md)' "${white}Skill$reset ${dim}(SKILL.md)$reset"
        skill_row 0 "$codex" Codex
        skill_row 1 "$claude" 'Claude Code'
        pointer='  '
        if [[ $cursor -eq 2 ]]; then pointer='▸ '; fi
        row "${pointer}Scope: $scope" "$mint$pointer${white}Scope:$reset $mint$scope$reset"
        printf '%s├%s┤%s\n' "$dim" "$border" "$reset"
        row '↑↓ move · space toggle · a all · enter install · q quit' "${dim}↑↓ move · space toggle · a all · enter install · q quit$reset"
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
elif [[ $# -le 2 && ( $1 == codex || $1 == claude ) && ( ${2:-user} == user || ${2:-user} == project ) ]]; then
    clients=("$1")
    scope=${2:-user}
else
    printf '%s\n' 'Usage: install-release.sh codex|claude [user|project]' >&2
    exit 2
fi

base=https://github.com/Helix128/hypercoop/releases/download/v0.1.0-dev
stage=$(mktemp -d)
trap 'python3 -c "import shutil, sys; shutil.rmtree(sys.argv[1])" "$stage"' EXIT
trap 'exit 1' HUP INT TERM
cd "$stage"
for file in hypercoop.tar.gz checksums.txt; do
    curl -fLsS --proto '=https' --proto-redir '=https' "$base/$file" -o "$file"
done
expected=$(awk '$2 == "hypercoop.tar.gz" { print $1 }' checksums.txt)
if [[ ! $expected =~ ^[a-f0-9]{64}$ ]]; then
    printf '%s\n' 'Missing or invalid archive checksum.' >&2
    exit 1
fi
printf '%s  %s\n' "$expected" hypercoop.tar.gz | shasum -a 256 -c
tar -xzf hypercoop.tar.gz
for client in "${clients[@]}"; do
    skills=${HYPERCOOP_SKILLS_DIR:-}
    if [[ $scope == project ]]; then
        if [[ $client == codex ]]; then skills=$project/.agents/skills; else skills=$project/.claude/skills; fi
    fi
    HYPERCOOP_SKILLS_DIR=$skills sh ./install.sh update "$client"
done
HYPERCOOP_INSTALLER
)" hypercoop-installer "$@"
