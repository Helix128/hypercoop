skill_files_state() {
    if [ -L "$target" ] || { [ -e "$target" ] && [ ! -f "$target/$marker" ]; }; then
        printf 'unmanaged\n'
    elif [ -L "$target/$marker" ] || [ -L "$target/references" ] ||
        [ -L "$target/SKILL.md" ] || [ -L "$target/references/clients.md" ]; then
        printf 'symlink\n'
    elif [ -f "$target/$marker" ]; then
        printf 'managed\n'
    else
        printf 'missing\n'
    fi
}

skill_files_match() {
    diff -qr -x "$marker" "$source_skill" "$target"
}

skill_files_remove() {
    rm -f -- "$target/SKILL.md" "$target/references/clients.md" "$target/$marker" || return 1
    rmdir -- "$target/references" "$target"
}

skill_files_write() (
    mkdir -p -- "$skills" || return 1
    staging=$(mktemp -d "$skills/.hypercoop.XXXXXX") || return 1
    trap 'rm -rf -- "$staging"' EXIT
    cp -R -- "$source_skill/." "$staging/" || return 1
    touch "$staging/$marker" || return 1
    if [ -d "$target" ]; then
        # Stage beside each destination so a reader never sees a truncated file.
        mv -- "$staging/references/clients.md" "$target/references/clients.md" || return 1
        mv -- "$staging/SKILL.md" "$target/SKILL.md" || return 1
    else
        mv -T -- "$staging" "$target" || return 1
    fi
    printf '%s\n' "$target"
)
