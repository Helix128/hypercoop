#!/usr/bin/env python3
"""Exercise the published archive format, TUI, and interruption recovery."""

import errno
import hashlib
import io
import json
import os
from pathlib import Path
import pty
import select
import subprocess
import tarfile
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


def checked(args, **kwargs):
    return subprocess.run(
        args, check=True, capture_output=True, text=True, timeout=15, **kwargs,
    )


def tui(env, project, answer):
    """Supply interactive responses only after the real prompts are visible."""
    pid, terminal = pty.fork()
    if pid == 0:
        os.chdir(project)
        os.execve("/bin/sh", ["/bin/sh", str(ROOT / "scripts/install-release.sh")], env)

    output = b""
    try:
        for prompt, keys in [(b"enter review", b"a\r"), (b"Press Enter to apply", answer)]:
            until = time.monotonic() + 10
            while prompt not in output:
                remaining = until - time.monotonic()
                if remaining <= 0 or not select.select([terminal], [], [], remaining)[0]:
                    raise AssertionError(output.decode(errors="replace"))
                output += os.read(terminal, 4096)
            os.write(terminal, keys)
        until = time.monotonic() + 10
        while select.select([terminal], [], [], max(0, until - time.monotonic()))[0]:
            try:
                chunk = os.read(terminal, 4096)
            except OSError as error:
                if error.errno != errno.EIO:
                    raise
                break
            if not chunk:
                break
            output += chunk
        child, status = os.waitpid(pid, os.WNOHANG)
        while not child and time.monotonic() < until:
            time.sleep(0.01)
            child, status = os.waitpid(pid, os.WNOHANG)
        assert child, output
        pid = None
        assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, output
        return output.decode(errors="replace")
    finally:
        os.close(terminal)
        if pid:
            try:
                os.kill(pid, 9)
            except ProcessLookupError:
                pass
            os.waitpid(pid, 0)


def rejected(args, message, **kwargs):
    result = subprocess.run(args, capture_output=True, text=True, timeout=10, **kwargs)
    assert result.returncode and message in result.stderr, result


with tempfile.TemporaryDirectory() as temp:
    base = Path(temp).resolve()
    release = base / "release"
    home = base / "home with spaces"
    tools = base / "tools"
    project = base / "clean project"
    for directory in (home, tools, project):
        directory.mkdir()
    env = dict(os.environ, HOME=str(home), PATH=f"{tools}:{os.environ['PATH']}")
    for name in ("HYPERCOOP_SKILLS_DIR", "CLAUDE_CONFIG_DIR", "XDG_STATE_HOME"):
        env.pop(name, None)
    version = (ROOT / "VERSION").read_text().strip()
    env.update(TEST_RELEASE=str(release), TEST_VERSION=version)
    curl = tools / "curl"
    curl.write_text(
        '#!/bin/sh\nset -eu\n'
        'while [ "$#" -gt 0 ]; do\n'
        '  case $1 in\n'
        '  "https://github.com/Helix128/hypercoop/releases/download/v$TEST_VERSION/"*)\n'
        '    artifact=${1##*/} ;;\n'
        '  -o) shift; output=$1 ;;\n'
        '  esac\n'
        '  shift\n'
        'done\n'
        'cp -- "$TEST_RELEASE/$artifact" "$output"\n'
    )
    curl.chmod(0o755)
    checked(["sh", ROOT / "scripts/package-release.sh", release])
    bootstrap = ["sh", ROOT / "scripts/install-release.sh"]
    text = tui(env, project, b"q")
    assert "Installation cancelled" in text
    assert not (home / ".local").exists()
    assert all(part in text for part in ("codex skill", "claude skill", version, "CLI:")), text
    tui(env, project, b"\r")
    cli = home / ".local/bin/hypercoop"
    assert version in checked([cli, "--version"], env=env).stdout
    for target in (home / ".agents", home / ".claude"):
        assert (target / "skills/hypercoop/SKILL.md").is_file()
    assert (home / ".local/state/hypercoop").stat().st_mode & 0o077 == 0
    checked(["git", "init", "-q"], env=env, cwd=project)
    checked(["git", "-c", "user.name=Test", "-c", "user.email=test@example.test",
             "-c", "commit.gpgsign=false", "commit", "--allow-empty", "-qm", "baseline"],
            env=env, cwd=project)
    plan = {
        "client": "codex", "goal": "Inspect project",
        "requirements": [{"id": "R", "text": "Observe project"}],
        "criteria": [{"id": "C", "requirement": "R", "text": "Review complete"}],
        "tasks": [{"id": "T", "role": "qa", "brief": "Review", "criteria": ["C"]}],
    }
    evil = tools / "sitecustomize.py"
    evil.write_text('raise SystemExit("unexpected startup hook")\n')
    receipt = checked(
        [cli, "--json", "plan"], env=dict(env, PYTHONPATH=str(tools)), cwd=project,
        input=json.dumps(plan),
    )
    run = json.loads(receipt.stdout)["id"]
    status = checked([cli, "--json", "status", run], env=env, cwd=project)
    assert json.loads(status.stdout)["tasks"]["T"]["state"] == "pending"

    checked(bootstrap + ["both", "project"], env=env, cwd=project)
    project_cli = project / ".hypercoop/bin/hypercoop"
    assert version in checked([project_cli, "--version"], env=env).stdout
    write_plan = {
        **plan, "mode": "write",
        "authorization": {
            "approved": True, "isolation": "confirmed", "by": "Test owner", "reference": "fixture",
        },
        "tasks": [
            {"id": "W", "role": "implementer", "brief": "Write", "criteria": ["C"], "paths": ["data"]},
            {**plan["tasks"][0], "integrated": True},
        ],
    }
    command = [project_cli, "--json"]
    receipt = checked(command + ["plan"], env=env, cwd=project, input=json.dumps(write_plan))
    run = json.loads(receipt.stdout)["id"]
    checked(command + ["run", run], env=env, cwd=project)
    worktree = checked(command + ["worktree", run, "W"], env=env, cwd=project)
    assert Path(json.loads(worktree.stdout)["path"], ".git").is_file()

    malformed = base / "malformed package"
    malformed.mkdir()
    checked(["tar", "-xzf", release / "hypercoop.tar.gz", "-C", malformed], env=env)
    skill = malformed / "skills/hypercoop/SKILL.md"
    original_skill = skill.read_text()
    skill.write_text(original_skill.replace(f"hypercoop-version: '{version}'", "hypercoop-version: '0-invalid'"))
    rejected(["sh", malformed / "install.sh", "update", "both", "project"], "Skill metadata",
             env=env, cwd=project)
    skill.write_text(original_skill.replace("hypercoop-schema: '1'", "hypercoop-schema: '999'"))
    rejected(["sh", malformed / "install.sh", "update", "both", "project"], "schema 999",
             env=env, cwd=project)
    assert version in checked([project_cli, "--version"], env=env).stdout

    sums = release / "checksums.txt"
    original_sum = sums.read_text()
    sums.write_text("0" * 64 + "  hypercoop.tar.gz\n")
    rejected(bootstrap + ["codex"], "checksum mismatch", env=env, cwd=project)
    sums.write_text(original_sum)
    artifact = release / "hypercoop.tar.gz"
    with tarfile.open(artifact, "w:gz") as archive:
        member = tarfile.TarInfo("../escaped")
        content = b"not allowed"
        member.size = len(content)
        archive.addfile(member, io.BytesIO(content))
    sums.write_text(f"{hashlib.sha256(artifact.read_bytes()).hexdigest()}  hypercoop.tar.gz\n")
    rejected(bootstrap + ["codex"], "Unexpected archive entry", env=env, cwd=project)

    interrupted = base / "interrupted"
    interrupted.mkdir()
    legacy = interrupted / ".agents/skills/hypercoop"
    legacy.mkdir(parents=True)
    (legacy / ".hypercoop-installed").touch()
    (legacy / "SKILL.md").write_text("legacy version\n")
    crash = """
import importlib.util
import os
from pathlib import Path
import sys

spec = importlib.util.spec_from_file_location("installer", sys.argv[1])
installer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(installer)
replace = installer.replace

def fail_after_first_replacement(source, target):
    replace(source, target)
    if target.name == "hypercoop" and target.is_dir():
        os._exit(77)

installer.replace = fail_after_first_replacement
installer.install("update", ("codex", "claude"), "project", Path.cwd())
"""
    process = subprocess.run(
        ["python3", "-I", "-B", "-c", crash, ROOT / "internal/adapters/installer.py"],
        env=env, cwd=interrupted, timeout=10,
    )
    assert process.returncode == 77
    journal = interrupted / ".hypercoop/install/pending.json"
    assert journal.is_file()
    assert (legacy / "SKILL.md").read_text() != "legacy version\n"
    # Stop the new update after it has recovered the interrupted one.
    blocking_file = interrupted / ".hypercoop/bin/hypercoop"
    blocking_file.write_text("external executable")
    local = ["sh", ROOT / "install.sh", "update", "both", "project"]
    rejected(local, "Existing unmanaged", env=env, cwd=interrupted)
    assert (legacy / "SKILL.md").read_text() == "legacy version\n"
    assert not journal.exists()
    assert not (interrupted / ".claude/skills/hypercoop").exists()
    blocking_file.unlink()
    checked(local, env=env, cwd=interrupted)
    manifest = json.loads((interrupted / ".hypercoop/install/install.json").read_text())
    assert set(manifest["clients"]) == {"codex", "claude"}
    assert manifest["version"] == version

print("Release packaging, TUI, checksum, path validation, and recovery checks passed")
