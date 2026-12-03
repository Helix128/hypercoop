"""Local Git operations for an explicitly authorized implementation run."""

import hashlib
import os
from pathlib import Path, PurePosixPath
import re
import stat
import subprocess


class GitError(RuntimeError):
    """The requested Git operation cannot safely proceed."""


class MergeConflict(GitError):
    """Accepted commits conflict; ``conflicts`` lists each commit and its conflicted paths."""

    def __init__(self, conflicts):
        super().__init__("Integration blocked: accepted commits have conflicts")
        self.conflicts = conflicts


def git(path, *args, data=None, extra_env=None, allowed=(0,)):
    env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
    env.update(GIT_TERMINAL_PROMPT="0", GIT_NO_LAZY_FETCH="1", GIT_OPTIONAL_LOCKS="0",
               GIT_NO_REPLACE_OBJECTS="1", GIT_ALLOW_PROTOCOL="", LC_ALL="C")
    env.update(extra_env or {})
    command = ["git", "-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false",
               "-c", "commit.gpgSign=false", "-c", "submodule.recurse=false",
               "-c", "apply.ignoreWhitespace=no", *args]
    try:
        result = subprocess.run(command, cwd=path, env=env, input=data, capture_output=True,
                                timeout=120)
    except (OSError, subprocess.TimeoutExpired) as error:
        raise GitError(f"Git {args[0]} could not complete") from error
    if result.returncode not in allowed:
        # Git output can include repository content and configuration values.
        raise GitError(f"Git {args[0]} failed (exit {result.returncode})")
    return result.stdout


def root(path):
    path = Path(path).resolve()
    top = git(path, "rev-parse", "--show-toplevel").rstrip(b"\n")
    if Path(os.fsdecode(top)).resolve() != path:
        raise GitError("Use the root of a Git worktree")
    if git(path, "config", "--name-only", "--get-regexp", r"^filter\.", allowed=(0, 1)):
        raise GitError("Git filters require explicit review before using this workflow")
    return path


def resolve_commit(project, revision):
    if not isinstance(revision, str) or not re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", revision):
        raise GitError("Expected a full Git commit hash")
    found = git(project, "rev-parse", "--verify", revision + "^{commit}").strip().decode("ascii")
    if found != revision:
        raise GitError("The supplied Git object is not a commit")


def snapshot(project):
    project = root(project)
    revision = git(project, "rev-parse", "--verify", "HEAD").strip().decode("ascii")
    flags = git(project, "ls-files", "-v", "-z").split(b"\0")
    if any(entry and (entry[:1].islower() or entry.startswith(b"S ")) for entry in flags):
        raise GitError("Git index has assume-unchanged or skip-worktree paths")
    status = git(project, "status", "--porcelain=v1", "-z", "--no-renames",
                 "--untracked-files=all", "--ignore-submodules=none")
    digest = hashlib.sha256(revision.encode("ascii") + b"\0" + status)
    if status:
        digest.update(git(project, "ls-files", "--stage", "-z"))
    for entry in status.split(b"\0"):
        if not entry:
            continue
        raw_path = entry[3:]
        path = project / os.fsdecode(raw_path)
        if not path.parent.resolve().is_relative_to(project):
            raise GitError("Dirty path resolves outside the project")
        try:
            if path.is_symlink():
                content = hashlib.sha256(b"link\0" + os.fsencode(os.readlink(path)))
            elif path.is_file():
                descriptor = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
                with os.fdopen(descriptor, "rb") as stream:
                    mode = os.fstat(stream.fileno()).st_mode
                    if not stat.S_ISREG(mode):
                        raise GitError("Changed path no longer points to a regular file")
                    content = hashlib.sha256(b"file\0" + str(mode).encode() + b"\0")
                    for block in iter(lambda: stream.read(1024 * 1024), b""):
                        content.update(block)
            elif path.exists():
                raise GitError("Dirty submodule, nested repository or unsupported file type")
            else:
                content = hashlib.sha256(b"absent")
        except OSError as error:
            raise GitError("Unable to fingerprint changed repository contents") from error
        digest.update(content.digest())
    return {"revision": revision, "dirty": bool(status), "fingerprint": digest.hexdigest()}


def registered(project, directory):
    directory = Path(directory)
    if not directory.is_absolute() or directory.resolve() != directory:
        raise GitError("Use a canonical worktree path")
    worktrees = git(project, "worktree", "list", "--porcelain", "-z").split(b"\0")
    return b"worktree " + os.fsencode(directory) in worktrees


def target_path(project, directory):
    directory = Path(directory)
    if directory.is_relative_to(project) or project.is_relative_to(directory):
        raise GitError("Use a worktree destination outside the original project")
    return directory


def detached_snapshot(directory):
    state = snapshot(directory)
    if git(directory, "symbolic-ref", "--quiet", "HEAD", allowed=(0, 1)):
        raise GitError("HyperCoop worktrees must keep a detached HEAD")
    return state


def prepare(project, directory, base):
    project = root(project)
    directory = target_path(project, directory)
    resolve_commit(project, base)
    if not registered(project, directory):
        if directory.exists():
            raise GitError("Worktree destination already exists outside HyperCoop's Git registry")
        directory.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
        git(project, "worktree", "add", "--detach", "--", str(directory), base)
    state = detached_snapshot(directory)
    if state["dirty"] or state["revision"] != base:
        raise GitError("Existing worktree has changes or moved HEAD; reconcile it first")
    return {"path": str(directory), "revision": base}


def safe_paths(paths):
    if not isinstance(paths, (list, tuple)) or not paths:
        raise GitError("Supply at least one explicitly authorized path")
    for path in paths:
        if not isinstance(path, str) or not path:
            raise GitError("Authorized paths must be nonempty strings")
        parsed = PurePosixPath(path)
        if (parsed.is_absolute() or str(parsed) != path or parsed.parts == () or
                ".." in parsed.parts or any(part.casefold() == ".git" for part in parsed.parts) or
                any(character in path for character in "\\\0\r\n")):
            raise GitError("Use canonical project-relative paths without Git metadata")
    return paths


def validate(project, directory, base, commit, allowed_paths):
    project = root(project)
    directory = target_path(project, directory)
    paths = safe_paths(allowed_paths)
    resolve_commit(project, base)
    resolve_commit(project, commit)
    if not registered(project, directory):
        raise GitError("Task worktree is not registered in this project")
    state = detached_snapshot(directory)
    if state["revision"] != commit or state["dirty"]:
        raise GitError("Task must report the current committed worktree with no pending changes")
    git(project, "merge-base", "--is-ancestor", base, commit)
    diff = git(project, "diff", "--raw", "-z", "--no-renames", "--ignore-submodules=none",
               base, commit, "--").rstrip(b"\0").split(b"\0")
    changes = []
    for metadata, raw_path in zip(diff[::2], diff[1::2]):
        path = os.fsdecode(raw_path)
        if not any(path == allowed or path.startswith(allowed + "/") for allowed in paths):
            raise GitError(f"Change outside authorized paths: {path!r}")
        modes = metadata[1:].split(b" ")[:2]
        if any(mode in (b"160000", b"120000") for mode in modes):
            raise GitError("Symlink and submodule changes require a separate reviewed workflow")
        changes.append(path)
    if not changes:
        raise GitError("The implementation has no changes relative to its base")
    return {"revision": commit, "paths": changes}


def integrate(project, directory, base, changes):
    project = root(project)
    directory = target_path(project, directory)
    resolve_commit(project, base)
    if not changes:
        raise GitError("At least one accepted implementation is required")
    if not directory.is_absolute() or directory.resolve() != directory:
        raise GitError("Use a canonical integration path")
    for task_path, commit, allowed_paths in changes:
        validate(project, task_path, base, commit, allowed_paths)
    date = git(project, "show", "-s", "--format=%cI", base).strip().decode("ascii")
    identity = {"GIT_AUTHOR_NAME": "HyperCoop", "GIT_COMMITTER_NAME": "HyperCoop",
                "GIT_AUTHOR_EMAIL": "hypercoop@localhost", "GIT_COMMITTER_EMAIL": "hypercoop@localhost",
                "GIT_AUTHOR_DATE": date, "GIT_COMMITTER_DATE": date}
    # Merge without an index or worktree so a conflict cannot touch any checkout.
    tree = merge_tree(project, base, [change[1] for change in changes], identity)
    directory.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    message = "HyperCoop integration\n\n" + "\n".join(change[1] for change in changes) + "\n"
    revision = git(project, "commit-tree", tree, "-p", base, data=message.encode(),
                   extra_env=identity).strip().decode("ascii")
    prepare(project, directory, revision)
    return {"path": str(directory), **snapshot(directory)}


def require_git(major, minor):
    found = re.search(rb"(\d+)\.(\d+)", git(".", "version"))
    if not found or tuple(map(int, found.groups())) < (major, minor):
        raise GitError(f"Integration requires Git {major}.{minor} or later")


def merge_tree(project, base, commits, identity):
    """Three-way merge accepted commits in order with ``git merge-tree`` (Git 2.40+).

    Touches no checkout or ref. Returns the merged tree or raises MergeConflict listing every
    conflicting commit, each checked against the merge of the clean ones before it.
    """
    require_git(2, 40)
    # Renames stay off, as with the former --no-renames apply, so a rename cannot carry another
    # task's edits into a path outside its authorized scope.
    args = ("-c", "merge.renames=false", "merge-tree", "--write-tree", "--name-only", "-z", "--no-messages",
            "--merge-base=" + base)
    merged, tree, conflicts = base, None, []
    for commit in commits:
        try:
            output = git(project, *args, merged, commit).split(b"\0")
        except GitError:
            # Exit 1 means conflicts; rerun allowing it to list the paths.
            output = git(project, *args, merged, commit, allowed=(0, 1)).split(b"\0")
            paths = [os.fsdecode(path) for path in output[1:] if path]
            conflicts.append({"commit": commit, "paths": paths or ["(unlisted)"]})
            continue
        tree = output[0].decode("ascii")
        # Older Git accepts only commits here, so wrap the clean tree in an unreferenced commit.
        merged = git(project, "commit-tree", tree, "-p", base,
                     data=b"HyperCoop dry run\n", extra_env=identity).strip().decode("ascii")
    if conflicts:
        raise MergeConflict(conflicts)
    return tree
