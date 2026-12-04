#!/usr/bin/env python3
import copy
import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

CLI = os.environ.get("HYPERCOOP_TEST_CLI") or Path(__file__).resolve().parents[1] / "bin" / "hypercoop"


class Coordination(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        root = Path(self.temp.name)
        self.project = root / "Project with spaces"
        self.project.mkdir()
        self.env = {**os.environ, "XDG_STATE_HOME": str(root / "state")}
        self.git("init", "-q")
        self.git("config", "user.name", "Fixture")
        self.git("config", "user.email", "fixture@example.test")
        (self.project / "data").write_text("start\n")
        self.git("add", "data")
        self.git("commit", "-qm", "baseline")
        self.plan = {
            "client": "codex",
            "goal": "Show the data",
            "requirements": [{"id": "R", "text": "Load the data", "secret": "discard-this"}],
            "criteria": [{"id": "C", "requirement": "R", "text": "Reads existing data"}],
            "tasks": [{"id": "T", "role": "qa", "brief": "Read data", "criteria": ["C"]}],
        }
        self.evidence = {"criterion": "C", "status": "passed", "reference": "Fixture data passed"}
        self.command = [str(CLI), "--project", str(self.project), "--json"]

    def git(self, *args, cwd=None):
        return subprocess.check_output(["git", *args], cwd=cwd or self.project, env=self.env).decode().strip()

    def cli(self, *args, data=None, code=0):
        process = subprocess.run(self.command + list(args), env=self.env, text=True,
                                 input=json.dumps(data), capture_output=True)
        self.assertEqual(process.returncode, code, (process.stdout, process.stderr))
        return json.loads(process.stdout or process.stderr)

    def start(self, data=None):
        return self.cli("plan", data=data or self.plan)["id"]

    def report(self, run, outcome, attempt=1, task="T", code=0, **fields):
        return self.cli("report", run, code=code, data={
            "task": task, "attempt": attempt, "outcome": outcome, "summary": "Test report", **fields,
        })

    def test_read_lifecycle_and_evidence_invalidation(self):
        self.plan["client"] = "claude"
        (self.project / "data").write_text("before\n")
        run = self.start()
        task = self.cli("run", run)
        self.assertEqual(task["attempt"], 1)
        self.assertEqual(task["authority"], "read-only")
        self.assertEqual(self.cli("resume", run)["next"], "reconcile")
        route = {"mode": "native", "isolation": "enforced", "effective_model": "default"}
        self.report(run, "started", native_id="worker-1", routing=route)
        attempt = self.cli("status", run)["tasks"]["T"]["attempts"][0]
        self.assertIsNone(attempt["reports"][0]["report"]["routing"]["requested_model"])
        self.report(run, "review", evidence=[self.evidence])
        self.report(run, "accepted")
        self.report(run, "accepted")
        self.assertEqual(self.cli("verify", run)["outcome"], "verified")
        self.assertNotIn("discard-this", str(self.cli("status", run)))
        (self.project / "data").write_text("after\n")
        self.assertEqual(self.cli("verify", run, code=4)["criteria"], {"C": "pending"})
        self.assertEqual(self.git("status", "--porcelain"), "M data")

    def test_optional_hypercompact_evidence(self):
        run = self.start()
        self.cli("run", run)
        reference = {"id": "a" * 12, "session": "b" * 32, "first": 2, "last": 4}
        linked = {**self.evidence, "hypercompact": reference}
        self.report(run, "review", code=2,
                    evidence=[{**linked, "hypercompact": {**reference, "session": "--agent"}}])
        self.report(run, "review", code=2, evidence=[{**linked, "hypercompact": {**reference, "id": "a" * 7}}])
        self.report(run, "review", evidence=[linked])
        self.report(run, "accepted")

        tools = Path(self.temp.name) / "tools"
        tools.mkdir()
        for command in ("git", "python3"):
            (tools / command).symlink_to(shutil.which(command))
        hook = tools / "hc-hooks"
        self.env["PATH"] = str(tools)
        pending = self.cli("verify", run, code=4)
        self.assertEqual(pending["criteria"], {"C": "pending"})
        self.assertEqual(pending["unavailable_evidence"][0]["hypercompact"], reference)

        hook.write_text(
            "#!/bin/sh\n"
            f'test "$*" = "show {reference["id"]} --session {reference["session"]} --agent codex --lines 2:4" || exit 1\n'
            "printf 'Private output\\n'\n"
        )
        hook.chmod(0o700)
        verified = self.cli("verify", run)
        self.assertEqual(verified["outcome"], "verified")
        self.assertNotIn("Private output", str(verified))
        self.assertNotIn("Private output", str(self.cli("status", run)))
        hook.write_text("#!/bin/sh\nexit 1\n")
        self.cli("verify", run, code=4)

        ordinary = self.start()
        self.cli("run", ordinary)
        self.report(ordinary, "review", evidence=[self.evidence, linked])
        self.report(ordinary, "accepted")
        self.assertEqual(self.cli("verify", ordinary)["outcome"], "verified")

    def test_concurrent_claim_and_cancellation_confirmation(self):
        run = self.start()
        calls = [subprocess.Popen(self.command + ["run", run], env=self.env, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE) for _ in range(2)]
        for call in calls:
            call.communicate(timeout=10)
        self.assertEqual(sorted(call.returncode for call in calls), [0, 3])
        self.report(run, "started", native_id="worker-1")
        self.assertEqual(self.cli("cancel", run)["requested"][0]["native_id"], "worker-1")
        self.cli("run", run, code=3)
        self.report(run, "cancelled")
        self.assertTrue(self.cli("cancel", run)["confirmed"])

    def test_validation_cycle_retry_and_revised_run(self):
        invalid = copy.deepcopy(self.plan)
        invalid["tasks"][0]["depends_on"] = ["T"]
        self.assertIn("cycle", self.cli("plan", data=invalid, code=2)["error"])
        run = self.start()
        self.cli("run", run)
        self.report(run, "failed")
        self.cli("retry", run, "T")
        self.assertEqual(self.cli("run", run)["attempt"], 2)
        self.report(run, "review", code=3)
        self.report(run, "review", 2, evidence=[{**self.evidence, "status": "failed"}])
        self.report(run, "accepted", 2, code=4)
        self.report(run, "failed", 2)
        replacement = self.cli("revise", run, data=self.plan)
        self.assertEqual(replacement["supersedes"], run)
        self.assertEqual(self.cli("status", run)["superseded_by"], replacement["id"])
        self.cli("run", run, code=3)

    def test_revision_preserves_independent_evidence_and_invalidates_dependents(self):
        self.plan["requirements"].append({"id": "R2", "text": "Preserve formatting"})
        self.plan["criteria"].append({"id": "C2", "requirement": "R2", "text": "Formatting preserved"})
        self.plan["tasks"] += [
            {"id": "T2", "role": "qa", "brief": "Check formatting", "criteria": ["C2"]},
            {"id": "T3", "role": "qa", "brief": "Retest loading", "criteria": ["C"], "depends_on": ["T2"]},
        ]
        run = self.start()
        for task, criterion in (("T", "C"), ("T2", "C2"), ("T3", "C")):
            self.assertEqual(self.cli("run", run)["id"], task)
            self.report(run, "review", task=task, evidence=[{**self.evidence, "criterion": criterion}])
            self.report(run, "accepted", task=task)
        self.plan["requirements"][1]["text"] = "Change formatting"
        replacement = self.cli("revise", run, data=self.plan)["id"]
        tasks = self.cli("status", replacement)["tasks"]
        self.assertEqual([tasks[key]["state"] for key in ("T", "T2", "T3")],
                         ["accepted", "pending", "pending"])
        self.assertEqual(self.cli("verify", replacement, code=4)["criteria"], {"C": "passed", "C2": "pending"})

    def test_rejects_evidence_if_checkout_changes_during_task(self):
        run = self.start()
        self.cli("run", run)
        (self.project / "data").write_text("changed during task\n")
        self.report(run, "review", code=4, evidence=[self.evidence])
        self.assertEqual(self.cli("status", run)["tasks"]["T"]["state"], "assigned")

    def test_control_review_is_bound_to_current_evidence(self):
        self.plan["controls"] = [{
            "id": "P", "source": "https://example.test/policy", "version": "v1",
            "owner": "Privacy team", "review_date": "2026-12-03", "criteria": ["C"],
        }]
        self.plan["context"] = {
            "jurisdiction": "Chile", "sector": "fixture", "data": "synthetic",
            "third_parties": "none", "owner": "Fixture owner",
        }
        run = self.start()
        self.cli("run", run)
        self.report(run, "review", evidence=[self.evidence])
        self.report(run, "accepted")
        control = self.cli("verify", run, code=4)["controls"]["P"]
        self.assertEqual((control["evidence"], control["disposition"]), ("ready", "pending"))
        review = {
            "disposition": "approved", "reviewer": "Policy owner", "date": "2026-12-03",
            "rationale": "Reviewed fixture evidence", "basis": control["basis"],
        }
        self.cli("control", run, "P", data=review)
        self.assertEqual(self.cli("verify", run)["controls"]["P"]["disposition"], "approved")
        (self.project / "data").write_text("stale evidence\n")
        self.assertEqual(self.cli("verify", run, code=4)["controls"]["P"]["disposition"], "pending")
        self.cli("control", run, "P", data=review, code=4)

    def write_plan(self):
        self.plan["mode"] = "write"
        self.plan["tasks"][0]["integrated"] = True
        self.plan["tasks"].insert(0, {
            "id": "W", "role": "implementer", "brief": "Update data", "criteria": ["C"], "paths": ["data"],
        })
        self.cli("plan", code=2, data=self.plan)
        self.plan["authorization"] = {
            "approved": True, "isolation": "confirmed", "by": "Project owner", "reference": "decision #1",
        }
        return self.start()

    def test_authorized_write_and_integrated_checks_preserve_user_edits(self):
        (self.project / "data").write_text("user edits\n")
        run = self.write_plan()
        self.assertEqual(self.cli("run", run)["id"], "W")
        worker = Path(self.cli("worktree", run, "W")["path"])
        (worker / "data").write_text("new implementation\n")
        self.git("add", "data", cwd=worker)
        self.git("commit", "-qm", "implement", cwd=worker)
        commit = self.git("rev-parse", "HEAD", cwd=worker)
        self.report(run, "review", task="W", commit=commit)
        self.report(run, "accepted", task="W")
        result = self.cli("integrate", run)
        self.assertEqual(self.cli("integrate", run), result)
        self.assertEqual(Path(result["path"], "data").read_text(), "new implementation\n")
        self.assertEqual((self.project / "data").read_text(), "user edits\n")
        integrated_data = Path(result["path"], "data")
        integrated_data.write_text("unreviewed integration edit\n")
        self.cli("run", run, code=4)
        integrated_data.write_text("new implementation\n")
        task = self.cli("run", run)
        self.assertEqual(task["integration"]["path"], result["path"])
        self.report(run, "review", evidence=[self.evidence])
        self.report(run, "accepted")
        self.assertEqual(self.cli("verify", run)["outcome"], "verified")

    def test_usage_totals_mark_unknown_and_budget_blocks_dispatch(self):
        self.plan["tasks"].append({"id": "T2", "role": "qa", "brief": "Read again", "criteria": ["C"]})
        self.plan["limits"] = {"concurrency": 2, "tokens": 100, "usd": 0}
        self.assertIn("USD limit", self.cli("plan", data=self.plan, code=2)["error"])
        self.plan["limits"]["usd"] = 5
        run = self.start()
        self.cli("run", run)
        self.report(run, "started", native_id="w", usage={"input_tokens": -1}, code=2)
        self.report(run, "started", native_id="w", usage={"input_tokens": 60, "output_tokens": 50, "usd": None})
        self.report(run, "review", evidence=[self.evidence], usage={"input_tokens": None, "usd": 0.5})
        status = self.cli("status", run)
        task = status["usage_by_task"]["T"]
        self.assertEqual((task["usage"]["input_tokens"], task["usage"]["usd"]), (60, 0.5))
        self.assertIsNone(task["usage"]["cache_read_input_tokens"])
        self.assertEqual(task["unknown"], ["cache_read_input_tokens", "cache_creation_input_tokens", "quota"])
        self.assertIsNone(status["usage"]["tokens"])
        self.assertEqual(status["usage"]["output_tokens"], 50)
        self.assertIn("Token budget reached: 110 recorded of 100", self.cli("run", run, code=3)["error"])
        self.assertIn("Token budget", self.cli("status", run)["waiting"]["T2"])
        self.plan["limits"] = {"concurrency": 2, "usd": 1}
        run = self.start()
        self.cli("run", run)
        self.report(run, "started", native_id="w", usage={"tokens": 10, "usd": 1.5})
        self.assertEqual(self.cli("status", run)["usage"]["tokens"], 10)
        self.assertIn("USD budget reached", self.cli("run", run, code=3)["error"])

    def test_budget_does_not_double_count_legacy_and_detailed_usage(self):
        self.plan["tasks"].append({"id": "T2", "role": "qa", "brief": "Read again", "criteria": ["C"]})
        self.plan["limits"] = {"concurrency": 2, "tokens": 15}
        run = self.start()
        self.cli("run", run)
        self.report(run, "started", native_id="w", usage={"tokens": 10, "input_tokens": 6, "output_tokens": 4})
        self.cli("run", run)

    def test_dispatch_decides_per_layer_without_state(self):
        def task(key, kind, reads=(), writes=(), **extra):
            return {"id": key, "class": kind, "tau": 8000, "reads": list(reads), "writes": list(writes),
                    "verifiable": True, **extra}
        data = {"concurrency": 3, "c_alg": 1000, "tasks": [
            task("a", "broad", ["src/a"]), task("b", "broad", ["src/b"]), task("c", "broad", ["src/c"]),
            task("dup", "broad", ["src/a"], verifiable=False, tau=1000),
            task("w1", "impl", writes=["api"], depends_on=["a"]),
            task("w2", "impl", ["api/schema"], ["client"], depends_on=["a"]),
            task("l", "lookup", ["docs"], depends_on=["w1"]), task("m", "lookup", ["src"], depends_on=["w1"]),
        ]}
        result = self.cli("dispatch", data=data)
        self.assertFalse(result["priors"]["calibrated"])
        first, second, third = result["layers"]
        self.assertEqual(first["groups"], [["a", "dup"], ["b"], ["c"]])
        self.assertEqual((first["rho"], first["parallel"], first["k"]), (2.5, True, 3))
        self.assertIn("verify dup", first["reason"])
        self.assertEqual(second["writers"], [["w1", "w2"]])
        self.assertIn("shared contract written by w1", second["reason"])
        self.assertEqual((third["parallel"], third["k"]), (False, 1))
        data["tasks"][5]["reads"] = []
        self.assertEqual(self.cli("dispatch", data=data)["layers"][1]["writers"], [["w1"], ["w2"]])
        data["tasks"][1]["class"] = "lookup"
        self.assertEqual(self.cli("dispatch", data=data)["layers"][0]["k"], 1)
        data["tasks"][1]["class"] = "broad"
        data["alpha"] = 4
        self.assertFalse(self.cli("dispatch", data=data)["layers"][0]["parallel"])
        data["tasks"][0]["depends_on"] = ["l"]
        self.assertIn("cycle", self.cli("dispatch", data=data, code=2)["error"])
        self.cli("dispatch", data={**data, "tasks": [task("x", "guess")]}, code=2)
        self.assertFalse((Path(self.temp.name) / "state").exists())

    def test_dispatch_priority_modes(self):
        def task(key, tau=5000, reads=()):
            return {"id": key, "class": "broad", "tau": tau, "reads": list(reads), "writes": [], "verifiable": True}
        # rho = 12000 / (5000 + 2000) = 1.7143 -> serial under balanced (1.9) and quota (2.5), parallel under time (1.5)
        borderline = {"concurrency": 3, "c_alg": 2000, "tasks": [
            task("a", 5000, ["r/a"]), task("b", 4000, ["r/b"]), task("c", 3000, ["r/c"]),
        ]}
        bal = self.cli("dispatch", data=borderline)
        self.assertEqual(bal["priority"], "balanced")
        self.assertFalse(bal["layers"][0]["parallel"])
        tmode = self.cli("dispatch", data={**borderline, "priority": "time"})
        self.assertEqual(tmode["priority"], "time")
        self.assertEqual((tmode["layers"][0]["parallel"], tmode["layers"][0]["k"]), (True, 3))
        # High rho (2.5) under quota: stays serial (rho <= 2.5) and even if rho > 2.5, k is capped at 2
        high_rho = {"concurrency": 4, "c_alg": 0, "priority": "quota", "tasks": [
            task("a", 1000, ["r/a"]), task("b", 1000, ["r/b"]), task("c", 1000, ["r/c"]), task("d", 1000, ["r/d"]),
        ]}
        qmode = self.cli("dispatch", data=high_rho)
        self.assertEqual((qmode["layers"][0]["parallel"], qmode["layers"][0]["k"]), (True, 2))
        self.assertIn("priority", self.cli("dispatch", data={**borderline, "priority": "fastest"}, code=2)["error"])

    def test_conflicting_accepted_commits_block_integration(self):
        self.plan["tasks"].append({"id": "W2", "role": "implementer", "brief": "Also update data",
                                      "criteria": ["C"], "paths": ["data"]})
        run = self.write_plan()
        for key in ("W", "W2"):
            self.assertEqual(self.cli("run", run)["id"], key)
            worker = Path(self.cli("worktree", run, key)["path"])
            (worker / "data").write_text(f"{key} edit\n")
            self.git("commit", "-qam", key, cwd=worker)
            self.report(run, "review", task=key, commit=self.git("rev-parse", "HEAD", cwd=worker))
            self.report(run, "accepted", task=key)
        before = self.git("worktree", "list", "--porcelain")
        blocked = self.cli("integrate", run, code=3)
        self.assertEqual([(item["task"], item["paths"]) for item in blocked["conflicts"]], [("W2", ["data"])])
        self.assertEqual((self.project / "data").read_text(), "start\n")
        self.assertEqual(self.git("worktree", "list", "--porcelain"), before)
        self.assertNotIn("integration", self.cli("status", run))
        self.assertEqual(self.cli("resume", run)["next"], "integrate")


if __name__ == "__main__":
    unittest.main()
