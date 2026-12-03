"""Manage the installed skill and executable as one recoverable transaction."""

import argparse
from contextlib import contextmanager
import fcntl
import hashlib
import importlib.util
import json
import os
import re
from pathlib import Path
import secrets
import shutil
import stat
import subprocess
import sys
import zipfile

if sys.version_info < (3, 9):
    sys.exit("Hypercoop requires Python 3.9 or newer.")

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location(
    "install_policy", ROOT / "internal/application/install_policy.py"
)
policy = importlib.util.module_from_spec(spec)
spec.loader.exec_module(policy)

MARKER = ".hypercoop-installed"
LEGACY_FILES = {MARKER, "SKILL.md", "references/clients.md"}
MODULE = "hypercoop_worktree.py"


def require_path(path, kind):
    for parent in reversed(path.parents):
        if parent.is_symlink() or (parent.exists() and not parent.is_dir()):
            raise policy.InstallError(f"Unexpected path component: {parent}")
    if path.is_symlink() or (path.exists() and not getattr(path, f"is_{kind}")()):
        raise policy.InstallError(f"Unexpected path: {path}")


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def inventory(path):
    require_path(path, "dir")
    if not path.exists():
        return None
    result = {}
    for item in path.rglob("*"):
        if item.is_symlink():
            raise policy.InstallError(f"Unexpected symlink: {item}")
        name = item.relative_to(path).as_posix()
        if item.is_file():
            result[name] = sha(item)
        elif item.is_dir():
            result[name + "/"] = "directory"
        else:
            raise policy.InstallError(f"Unexpected file type: {item}")
    return result


def remove(path):
    if path.is_symlink():
        raise policy.InstallError(f"Unexpected symlink: {path}")
    if path.is_dir():
        shutil.rmtree(path)
    elif path.exists():
        path.unlink()


def sync_dir(path):
    fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def replace(source, target):
    os.replace(source, target)
    sync_dir(target.parent)


def read_json(path):
    require_path(path, "file")
    if not path.exists():
        return {}
    with path.open(encoding="utf-8") as stream:
        return json.load(stream)


def write_json(path, value):
    temporary = path.with_name(path.name + ".tmp")
    require_path(temporary, "file")
    if temporary.exists():
        temporary.unlink()
    fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as stream:
        json.dump(value, stream, indent=2, sort_keys=True)
        stream.write("\n")
        stream.flush()
        os.fsync(stream.fileno())
    replace(temporary, path)


@contextmanager
def locked(directory):
    require_path(directory, "dir")
    directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    path = directory / "lock"
    fd = os.open(path, os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
    try:
        if not stat.S_ISREG(os.fstat(fd).st_mode):
            raise policy.InstallError(f"Unexpected lock file: {path}")
        fcntl.flock(fd, fcntl.LOCK_EX)
        yield
    finally:
        os.close(fd)


def skill_targets(scope, project):
    if scope == "project":
        codex = project / ".agents/skills"
        claude = project / ".claude/skills"
    else:
        override = os.environ.get("HYPERCOOP_SKILLS_DIR")
        codex = Path(override or Path.home() / ".agents/skills")
        claude_home = os.environ.get("CLAUDE_CONFIG_DIR") or Path.home() / ".claude"
        claude = Path(override or Path(claude_home) / "skills")
    return {
        "codex": Path(os.path.abspath(codex)) / "hypercoop",
        "claude": Path(os.path.abspath(claude)) / "hypercoop",
    }


def transaction_paths(target, token):
    prefix = f".{target.name}.hypercoop-{token}"
    return target.with_name(prefix + ".new"), target.with_name(prefix + ".old")


def recover(journal_path, manifest_path, binary, project_targets):
    journal = read_json(journal_path)
    if not journal:
        return
    token = journal["token"]
    if len(token) != 32 or any(ch not in "0123456789abcdef" for ch in token):
        raise policy.InstallError("Invalid installation transaction ID.")
    committed = read_json(manifest_path).get("transaction") == token
    if journal["phase"] not in ("staging", "replacing"):
        raise policy.InstallError("Invalid installation transaction phase.")
    operations = []
    seen = set()
    for operation in journal["operations"]:
        target = Path(operation["path"])
        kind = operation["kind"]
        if not target.is_absolute() or ".." in target.parts or target in seen:
            raise policy.InstallError("Invalid installation transaction path.")
        if kind == "dir":
            if target.name != "hypercoop" or (project_targets and target not in project_targets):
                raise policy.InstallError("Invalid skill path in installation transaction.")
        elif kind != "file" or target != binary:
            raise policy.InstallError("Invalid executable path in installation transaction.")
        seen.add(target)
        require_path(target, kind)
        stage, backup = transaction_paths(target, token)
        require_path(stage, kind)
        require_path(backup, kind)
        operations.append((target, stage, backup, operation))
    for target, stage, backup, operation in reversed(operations):
        if committed:
            remove(backup)
        elif journal["phase"] == "replacing":
            if backup.exists() or (
                operation["write"] and not operation["existed"] and not stage.exists()
            ):
                if target.exists():
                    observed = sha(target) if operation["kind"] == "file" else inventory(target)
                    if not operation["write"] or observed != operation["staged"]:
                        raise policy.InstallError(f"Installation target changed during recovery: {target}")
                    remove(target)
                if backup.exists():
                    replace(backup, target)
        remove(stage)
        if target.parent.exists():
            sync_dir(target.parent)
    journal_path.unlink()
    sync_dir(journal_path.parent)


def skill_schema(source, version):
    skill = (source / "SKILL.md").read_text(encoding="utf-8")
    frontmatter = skill.split("---\n", 2)
    if len(frontmatter) != 3 or frontmatter[0]:
        raise policy.InstallError("Missing skill frontmatter.")
    sections = frontmatter[1]
    releases = re.findall(r"^  hypercoop-version: '([0-9A-Za-z.-]+)'$", sections, re.MULTILINE)
    schemas = re.findall(r"^  hypercoop-schema: '([0-9]+)'$", sections, re.MULTILINE)
    if releases != [version] or len(schemas) != 1:
        raise policy.InstallError(f"Skill metadata does not match release {version}.")
    return int(schemas[0])


def build_binary(target, version, schema):
    with target.open("xb") as stream:
        stream.write(b'#!/bin/sh\nexec python3 -I "$0" "$@"\n')
        with zipfile.ZipFile(stream, "w", compression=zipfile.ZIP_DEFLATED) as archive:
            archive.writestr("__main__.py", (ROOT / "bin/hypercoop").read_bytes())
            archive.writestr("VERSION", version + "\n")
            archive.writestr(MODULE, (ROOT / "bin" / MODULE).read_bytes())
        os.fchmod(stream.fileno(), 0o755)
        stream.flush()
        os.fsync(stream.fileno())
    probe = subprocess.run(
        [str(target), "--json", "--version"], capture_output=True, text=True,
        timeout=10, check=True,
    )
    cli = json.loads(probe.stdout)
    if cli.get("version") != version or cli.get("schema") != schema:
        raise policy.InstallError(
            f"Skill requires release {version}, schema {schema}; the packaged CLI reports {cli!r}."
        )


def installation_paths(scope, project):
    targets = skill_targets(scope, project)
    if scope == "project":
        binary = project / ".hypercoop/bin/hypercoop"
        state = project / ".hypercoop/install"
        project_targets = set(targets.values())
    else:
        binary = Path.home() / ".local/bin/hypercoop"
        state = Path.home() / ".local/state/hypercoop/install"
        project_targets = set()
    return targets, binary, state, project_targets


def preview(selected, scope, project):
    targets, binary, state, _ = installation_paths(scope, project)
    manifest = read_json(state / "install.json")
    clients = {**manifest.get("clients", {}), **{client: targets[client] for client in selected}}
    version = (ROOT / "VERSION").read_text(encoding="utf-8").strip()
    print(f"Hypercoop {version} ({scope} scope)")
    for client, target in sorted(clients.items()):
        print(f"  {client} skill: {str(target)!r}")
    print(f"  CLI: {str(binary)!r}")


def install(action, selected, scope, project):
    targets, binary, state, project_targets = installation_paths(scope, project)
    with locked(state):
        manifest_path = state / "install.json"
        journal_path = state / "pending.json"
        recover(journal_path, manifest_path, binary, project_targets)
        manifest = read_json(manifest_path)
        if manifest and manifest.get("schema") != 1:
            raise policy.InstallError("Unsupported installation manifest schema.")
        installed = {client: Path(path) for client, path in manifest.get("clients", {}).items()}
        for path in installed.values():
            if not path.is_absolute() or ".." in path.parts or path.name != "hypercoop":
                raise policy.InstallError(f"Invalid managed skill path: {path}")
        if set(installed) - set(policy.CLIENTS) or (project_targets and any(
            targets[client] != path for client, path in installed.items()
        )):
            raise policy.InstallError("Invalid client destinations in installation manifest.")
        requested = {client: targets[client] for client in selected}
        for client in requested.keys() & installed.keys():
            if requested[client] != installed[client]:
                raise policy.InstallError(
                    f"{client} is managed at {installed[client]}; select that configuration first."
                )
        desired = policy.desired_clients(action, requested, installed)
        version = (ROOT / "VERSION").read_text(encoding="utf-8").strip()
        source = ROOT / "skills/hypercoop"
        schema = skill_schema(source, version)
        incoming = inventory(source)
        incoming[MARKER] = hashlib.sha256((version + "\n").encode()).hexdigest()
        managed_skills = manifest.get("skills", {})
        require_path(binary, "file")
        if binary.exists() and (
            not manifest.get("binary") or sha(binary) != manifest["binary"]
        ):
            raise policy.InstallError(f"Existing unmanaged or modified executable at {binary}")
        if action == "install" and manifest and installed and manifest.get("version") != version:
            raise policy.InstallError("Use update to change the installed Hypercoop version.")

        current = set(installed.values()) | set(requested.values())
        required = set(desired.values())
        if binary in current or state in current or any(
            path in other.parents for path in current for other in current if path != other
        ) or any(path in binary.parents or path in state.parents for path in current):
            raise policy.InstallError("Overlapping Hypercoop installation destinations.")
        changes = []
        next_skills = {}
        for target in sorted(current):
            contents = inventory(target)
            old_contents = managed_skills.get(str(target), {})
            marker = contents.get(MARKER) if contents is not None else None
            historical = marker == hashlib.sha256(b"").hexdigest()
            compare = contents
            if historical and not old_contents:
                compare = {**contents, MARKER: incoming[MARKER]}
            policy.check_skill(
                action, target, compare, incoming,
                managed=marker is not None and marker == old_contents.get(MARKER),
                historical=historical,
                permitted=set(old_contents) | set(incoming) | LEGACY_FILES | {"references/"},
            )
            if target in required:
                if action == "uninstall":
                    if contents is not None:
                        next_skills[str(target)] = contents
                else:
                    next_skills[str(target)] = incoming
                    if contents != incoming:
                        changes.append((target, "dir", True))
            elif contents is not None:
                changes.append((target, "dir", False))
        if action != "uninstall" and (not binary.exists() or action == "update"):
            changes.append((binary, "file", True))
        elif action == "uninstall" and binary.exists() and not desired:
            changes.append((binary, "file", False))
        if action == "uninstall" and not manifest and not changes:
            return

        token = secrets.token_hex(16)
        operations = [
            {"path": str(path), "kind": kind, "write": write, "existed": path.exists()}
            for path, kind, write in changes
        ]
        journal = {"token": token, "phase": "staging", "operations": operations}
        write_json(journal_path, journal)
        try:
            binary_hash = manifest.get("binary")
            for (target, kind, write), operation in zip(changes, operations):
                stage, backup = transaction_paths(target, token)
                target.parent.mkdir(parents=True, exist_ok=True)
                require_path(stage, kind)
                require_path(backup, kind)
                if backup.exists() or stage.exists():
                    raise policy.InstallError(f"Unexpected staging path at {target}")
                if not write:
                    if kind == "file":
                        binary_hash = None
                elif kind == "dir":
                    shutil.copytree(source, stage)
                    (stage / MARKER).write_text(version + "\n", encoding="utf-8")
                    if inventory(stage) != incoming:
                        raise policy.InstallError(f"Skill staging integrity check failed at {target}")
                    operation["staged"] = incoming
                else:
                    build_binary(stage, version, schema)
                    binary_hash = sha(stage)
                    operation["staged"] = binary_hash
                sync_dir(target.parent)
            journal["phase"] = "replacing"
            write_json(journal_path, journal)
            for target, kind, write in changes:
                stage, backup = transaction_paths(target, token)
                if target.exists():
                    replace(target, backup)
                if write:
                    replace(stage, target)
            write_json(manifest_path, {
                "schema": 1, "transaction": token,
                "cli_schema": manifest.get("cli_schema", schema) if action == "uninstall" else schema,
                "version": manifest.get("version", version) if action == "uninstall" else version,
                "clients": {client: str(path) for client, path in desired.items()},
                "skills": next_skills, "binary": binary_hash,
            })
        finally:
            recover(journal_path, manifest_path, binary, project_targets)

        if action != "uninstall":
            for target in sorted(required):
                print(target)
            print(f"Hypercoop CLI: {binary}", file=sys.stderr)
            if scope == "user" and str(binary.parent) not in os.get_exec_path():
                print("Use the absolute CLI path or add its directory to PATH.", file=sys.stderr)


def main():
    os.umask(0o077)
    parser = argparse.ArgumentParser(description="Install or remove Hypercoop skills and CLI.")
    parser.add_argument("action", choices=("install", "update", "uninstall"))
    parser.add_argument("client", choices=(*policy.CLIENTS, "both"))
    parser.add_argument("scope", nargs="?", choices=("user", "project"), default="user")
    parser.add_argument("--preview", action="store_true", help="show the proposed update")
    args = parser.parse_args()
    selected = policy.CLIENTS if args.client == "both" else (args.client,)
    try:
        project = Path.cwd().resolve()
        if args.preview:
            if args.action != "update":
                parser.error("--preview requires update")
            preview(selected, args.scope, project)
        else:
            install(args.action, selected, args.scope, project)
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError, AttributeError, policy.InstallError) as error:
        sys.exit(f"Installation failed: {error}")


if __name__ == "__main__":
    main()
