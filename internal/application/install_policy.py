"""Decisions for managed and historical installations."""

CLIENTS = ("codex", "claude")


class InstallError(Exception):
    pass


def desired_clients(action, selected, installed):
    if action == "uninstall":
        return {client: path for client, path in installed.items() if client not in selected}
    return dict(installed, **selected)


def check_skill(action, target, contents, incoming, *, managed, historical, permitted):
    if contents is None:
        return
    if not managed and not historical:
        raise InstallError(f"Existing unmanaged skill at {target}")
    if set(contents) - permitted:
        raise InstallError(f"Unexpected files in managed skill at {target}")
    if action == "install" and contents != incoming:
        raise InstallError(f"Use update to replace the managed skill at {target}")
