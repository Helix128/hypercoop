#!/usr/bin/env python3
"""Integration checks for the Git worktree helpers using disposable repositories."""

from pathlib import Path
import os
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "bin"))
from hypercoop_worktree import GitError, MergeConflict, integrate, prepare, snapshot, validate


def git(path, *args):
    return subprocess.check_output(
        ["git", "-c", "user.name=Test", "-c", "user.email=test@localhost",
         "-c", "commit.gpgSign=false", *args], cwd=path).decode().strip()


class WorktreeTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.state = Path(temporary.name) / "private state"
        self.project = Path(temporary.name) / "project with spaces"
        self.project.mkdir()
        git(self.project, "init", "-q")
        (self.project / "a").write_text("first\n")
        (self.project / "b").write_text("second\n")
        git(self.project, "add", ".")
        git(self.project, "commit", "-qm", "base")
        self.base = snapshot(self.project)["revision"]

    def draft(self, name, filename, content):
        directory = self.state / name
        prepared = prepare(self.project, directory, self.base)
        self.assertEqual(prepared, prepare(self.project, directory, self.base))
        (directory / filename).write_text(content)
        git(directory, "add", "--", filename)
        git(directory, "commit", "-qm", name)
        return directory, git(directory, "rev-parse", "HEAD"), [filename]

    def test_integrates_compatible_changes_and_preserves_original(self):
        left = self.draft("left", "a", "left\n")
        right = self.draft("right", "b", "right\n")
        (self.project / "a").write_text("pre-existing local edit\n")
        (self.project / "untracked").write_text("preserve this too\n")
        original = snapshot(self.project)
        destination = self.state / "integration"
        merged = integrate(self.project, destination, self.base, [left, right])
        self.assertEqual(merged, integrate(self.project, destination, self.base, [left, right]))
        self.assertEqual((destination / "a").read_text(), "left\n")
        self.assertEqual((destination / "b").read_text(), "right\n")
        self.assertEqual(snapshot(self.project), original)
        self.assertEqual(merged["revision"], git(destination, "rev-parse", "HEAD"))
        self.assertFalse(merged["dirty"])

    def test_conflict_leaves_no_integration_checkout(self):
        left = self.draft("left", "a", "left\n")
        right = self.draft("right", "a", "right\n")
        destination = self.state / "integration"
        with self.assertRaisesRegex(GitError, "conflicts"):
            integrate(self.project, destination, self.base, [left, right])
        self.assertFalse(destination.exists())
        self.assertEqual((self.project / "a").read_text(), "first\n")

    def test_merges_nearby_edits_in_one_file(self):
        (self.project / "a").write_text("".join(f"{line}\n" for line in range(10)))
        git(self.project, "commit", "-qam", "lines")
        self.base = snapshot(self.project)["revision"]
        lines = [str(line) for line in range(10)]
        drafts = []
        for name, index in (("left", 5), ("right", 7)):
            edited = lines[:index] + [name] + lines[index + 1:]
            drafts.append(self.draft(name, "a", "\n".join(edited) + "\n"))
        destination = self.state / "integration"
        integrate(self.project, destination, self.base, drafts)
        self.assertEqual((destination / "a").read_text().splitlines()[5:8], ["left", "6", "right"])

    def test_rename_does_not_carry_edits_outside_scope(self):
        (self.project / "a").write_text("".join(f"line {n}\n" for n in range(20)))
        git(self.project, "commit", "-qam", "longer")
        self.base = snapshot(self.project)["revision"]
        directory = self.state / "mover"
        prepare(self.project, directory, self.base)
        git(directory, "mv", "a", "c")
        git(directory, "commit", "-qm", "rename")
        mover = (directory, git(directory, "rev-parse", "HEAD"), ["a", "c"])
        editor = self.draft("editor", "a", (self.project / "a").read_text().replace("line 3", "edited"))
        with self.assertRaises(MergeConflict):
            integrate(self.project, self.state / "integration", self.base, [mover, editor])

    def test_dry_run_reports_each_conflicting_commit(self):
        left = self.draft("left", "a", "left\n")
        right = self.draft("right", "a", "right\n")
        other = self.draft("other", "b", "other\n")
        refs = git(self.project, "for-each-ref")
        with self.assertRaises(MergeConflict) as raised:
            integrate(self.project, self.state / "integration", self.base, [left, right, other])
        self.assertEqual(raised.exception.conflicts, [{"commit": right[1], "paths": ["a"]}])
        self.assertEqual(git(self.project, "for-each-ref"), refs)
        self.assertFalse((self.state / "integration").exists())

    def test_validates_scope_cleanliness_and_registered_worktree(self):
        directory, commit, paths = self.draft("left", "a", "left\n")
        self.assertEqual(validate(self.project, directory, self.base, commit, paths)["paths"], paths)
        with self.assertRaisesRegex(GitError, "outside authorized"):
            validate(self.project, directory, self.base, commit, ["b"])
        with self.assertRaisesRegex(GitError, "canonical project-relative"):
            validate(self.project, directory, self.base, commit, ["sub/../a"])
        with self.assertRaisesRegex(GitError, "not registered"):
            validate(self.project, self.state / "unregistered", self.base, commit, paths)
        (directory / "b").write_text("local change\n")
        with self.assertRaisesRegex(GitError, "no pending changes"):
            validate(self.project, directory, self.base, commit, paths)

    def test_registered_worktree_cannot_be_reused_on_a_branch(self):
        directory = self.state / "task"
        prepare(self.project, directory, self.base)
        git(directory, "switch", "-c", "unrelated-branch")
        with self.assertRaisesRegex(GitError, "detached HEAD"):
            prepare(self.project, directory, self.base)

    def test_fingerprint_tracks_index_file_and_symlink_contents(self):
        baseline = snapshot(self.project)
        changed = self.project / "a"
        changed.write_text("new\n")
        unstaged = snapshot(self.project)
        git(self.project, "add", "--", "a")
        staged = snapshot(self.project)
        self.assertTrue(staged["dirty"])
        self.assertNotEqual(baseline["fingerprint"], unstaged["fingerprint"])
        self.assertNotEqual(unstaged["fingerprint"], staged["fingerprint"])
        link = self.project / "untracked"
        link.symlink_to("/not-read")
        first = snapshot(self.project)
        link.unlink()
        link.symlink_to("/also-not-read")
        self.assertNotEqual(first["fingerprint"], snapshot(self.project)["fingerprint"])

    def test_rejects_symlink_changes_and_hidden_index_paths(self):
        directory = self.state / "task"
        prepare(self.project, directory, self.base)
        (directory / "link").symlink_to("/not-read")
        git(directory, "add", "--", "link")
        git(directory, "commit", "-qm", "symlink")
        with self.assertRaisesRegex(GitError, "Symlink and submodule"):
            validate(self.project, directory, self.base, git(directory, "rev-parse", "HEAD"), ["link"])
        git(self.project, "update-index", "--assume-unchanged", "a")
        with self.assertRaisesRegex(GitError, "assume-unchanged"):
            snapshot(self.project)

    def test_git_helpers_ignore_ambient_redirection_and_disable_hooks(self):
        hook = self.project / ".git" / "hooks" / "post-checkout"
        hook.write_text("#!/bin/sh\ntouch hook-ran\n")
        hook.chmod(0o755)
        directory = self.state / "task"
        with patch.dict(os.environ, {"GIT_DIR": "/not-a-repo", "GIT_WORK_TREE": "/not-a-tree"}):
            prepare(self.project, directory, self.base)
            self.assertEqual(snapshot(directory)["revision"], self.base)
        self.assertFalse((directory / "hook-ran").exists())
        git(self.project, "config", "filter.example.clean", "false")
        with self.assertRaisesRegex(GitError, "filters require explicit review"):
            snapshot(self.project)


if __name__ == "__main__":
    unittest.main()
