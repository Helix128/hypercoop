# The CLI supplies the skill_files_* operations.
install_skill() {
    action=$1
    state=$(skill_files_state) || return 1
    case "$state" in
        unmanaged) return 3 ;;
        symlink) return 4 ;;
    esac

    if [ "$action" = uninstall ]; then
        if [ "$state" = managed ]; then
            skill_files_remove || return 1
        fi
        return
    fi

    if [ "$state" = managed ] && [ "$action" = install ] && ! skill_files_match; then
        return 5
    fi
    skill_files_write || return 1
}
