#!/bin/sh
# Install the latest (or HYPERCOOP_VERSION) hypercoop release from GitHub.
# Verifies the SHA-256 of the archive against the release's checksums.txt.
set -eu

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

repo=${HYPERCOOP_REPO:-Helix128/hypercoop}
version=${HYPERCOOP_VERSION:-latest}
install_dir=${HYPERCOOP_INSTALL_DIR:-"$HOME/.local/bin"}

case "$repo" in
    */*/*|/*|*/|./*|../*|*/.|*/..|*[!a-zA-Z0-9_./-]*) fail 'HYPERCOOP_REPO must be in owner/repo format.' ;;
    */*) ;;
    *) fail 'HYPERCOOP_REPO must be in owner/repo format.' ;;
esac
case "$version" in
    latest) ;;
    v*[!a-zA-Z0-9._+-]*|[!v]*) fail 'Set HYPERCOOP_VERSION to a valid v* tag.' ;;
esac

case "$(uname -s)" in
    Linux) os=linux ;;
    *) fail "Unsupported OS: $(uname -s). Releases are built for Linux only." ;;
esac
case "$(uname -m)" in
    x86_64|amd64) arch=amd64 ;;
    aarch64|arm64) arch=arm64 ;;
    *) fail "Unsupported architecture: $(uname -m)" ;;
esac

base="https://github.com/$repo/releases"
if [ "$version" = latest ]; then
    prefix="$base/latest/download"
else
    prefix="$base/download/$version"
fi
archive="hypercoop_${os}_${arch}.tar.gz"

download() {
    if command -v curl >/dev/null 2>&1; then
        curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' -o "$2" "$1"
    elif command -v wget >/dev/null 2>&1; then
        wget -qO "$2" "$1"
    else
        fail 'curl or wget is required.'
    fi
}

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    else
        fail 'sha256sum or shasum is required.'
    fi
}

tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' 0
trap 'exit 1' HUP INT TERM

download "$prefix/$archive" "$tmp/$archive"
download "$prefix/checksums.txt" "$tmp/checksums.txt"

expected=$(awk -v name="$archive" '{f=$2; sub(/^\*/, "", f); sub(/^\.\//, "", f)} f == name {print tolower($1); exit}' "$tmp/checksums.txt")
[ -n "$expected" ] || fail "$archive not found in checksums.txt"
actual=$(sha256_of "$tmp/$archive")
[ "$actual" = "$expected" ] || fail "Checksum mismatch for $archive (expected $expected, got $actual)"

mkdir -p -- "$tmp/extract"
tar -xzf "$tmp/$archive" -C "$tmp/extract" hypercoop
mkdir -p -- "$install_dir"
install -m 755 -- "$tmp/extract/hypercoop" "$install_dir/hypercoop.tmp.$$"
mv -f -- "$install_dir/hypercoop.tmp.$$" "$install_dir/hypercoop"

printf 'Installed hypercoop in %s\n' "$install_dir"
hint='hypercoop setup --global --target all && hypercoop init --global --target all'
opencode_hint='hypercoop setup --global --target opencode && hypercoop init --global --target opencode'
opencode_note=
if [ -n "${HYPERCOOP_SKIP_SETUP:-}" ]; then
    status='Agent setup was skipped.'
elif "$install_dir/hypercoop" setup --global --target all &&
    "$install_dir/hypercoop" init --global --target all; then
    # Registered the MCP server and installed rules/skills/agents for every project.
    status='hypercoop is set up globally. Start your agent in any project.'
    # OpenCode is not part of `all`; set it up only when it is installed or configured.
    if command -v opencode >/dev/null 2>&1 || [ -d "$HOME/.config/opencode" ]; then
        if "$install_dir/hypercoop" setup --global --target opencode &&
            "$install_dir/hypercoop" init --global --target opencode; then
            opencode_note='OpenCode is set up globally.'
        else
            printf 'OpenCode setup did not finish. Review the messages above, then run: %s\n' "$opencode_hint" >&2
            printf '%s\n' 'Add --force to init to replace files that differ from this release.' >&2
            opencode_note='OpenCode setup is incomplete.'
        fi
    else
        opencode_note='OpenCode setup skipped: OpenCode not detected.'
    fi
else
    printf 'Global setup did not finish. Review the messages above, then run: %s\n' "$hint" >&2
    printf '%s\n' 'Add --force to init to replace files that differ from this release.' >&2
    status='Global setup is incomplete.'
fi
[ -z "$opencode_note" ] || printf '%s\n' "$opencode_note"
case ":${PATH:-}:" in
    *":$install_dir:"*) printf 'Ready: %s\n' "$status" ;;
    *) printf 'Add %s to PATH. %s\n' "$install_dir" "$status" ;;
esac
