#!/usr/bin/env python3
"""Checks scripts/paired_stats.py against hand-computed values."""
import importlib.util
import io
import json
import os
import tempfile
import unittest
from contextlib import redirect_stdout

path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "scripts", "paired_stats.py")
spec = importlib.util.spec_from_file_location("paired_stats", path)
ps = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ps)


class Stats(unittest.TestCase):
    def test_wilcoxon_exact(self):
        # diffs 1,2,3,4,5 all positive: W+=15, p = 2/32
        w, n, p = ps.wilcoxon([1, 2, 3, 4, 5])
        self.assertEqual((w, n), (15, 5))
        self.assertAlmostEqual(p, 0.0625)
        # +1,+2,-3: W+=3 of ranks {1,2,3}; sums<=3: {},{1},{2},{3},{1,2} =5/8 -> p=1
        self.assertAlmostEqual(ps.wilcoxon([1, 2, -3])[2], 1.0)
        # zeros are dropped
        self.assertEqual(ps.wilcoxon([0, 0])[1:], (0, 1.0))

    def test_wilcoxon_ties_exact(self):
        # |d| = 1,1,2: mid-ranks 1.5,1.5,3; all positive -> W+=6, p = 2/8
        self.assertAlmostEqual(ps.wilcoxon([1, 1, 2])[2], 0.25)

    def test_wilcoxon_normal(self):
        # 30 positive distinct diffs: z = (465-232.5)/sqrt(30*31*61/24) ~ 4.782
        w, n, p = ps.wilcoxon(list(range(1, 31)))
        self.assertEqual(n, 30)
        self.assertLess(p, 1e-5)
        self.assertGreater(p, 1e-7)

    def test_mcnemar(self):
        self.assertAlmostEqual(ps.mcnemar_exact(0, 5), 2 / 32)
        self.assertAlmostEqual(ps.mcnemar_exact(2, 3), 1.0)
        self.assertAlmostEqual(ps.mcnemar_exact(1, 6), 2 * 8 / 128)
        self.assertEqual(ps.mcnemar_exact(0, 0), 1.0)

    def test_holm(self):
        got = ps.holm([0.01, 0.04, 0.03])
        for g, e in zip(got, [0.03, 0.06, 0.06]):
            self.assertAlmostEqual(g, e)

    def test_pass_hat_k_and_cost(self):
        self.assertAlmostEqual(ps.pass_hat_k(5, 4, 2), 6 / 10)
        self.assertEqual(ps.pass_hat_k(3, 3, 3), 1.0)
        runs = [dict(case="a", passed=p, score=s, usage=u, seconds=10.0)
                for p, s, u in [(True, 8, 100), (True, 10, 200), (False, 4, 300)]]
        s = ps.arm_summary(runs)
        self.assertAlmostEqual(s["pass_rate"], 2 / 3)
        self.assertAlmostEqual(s["usage_mean"], 200)
        self.assertAlmostEqual(s["cost_of_pass"], 300)
        self.assertEqual(s["score_median"], 8)
        self.assertAlmostEqual(s["pass_hat_k"], 0.0)  # k=3, only 2 of 3 passed

    def test_pass_hat_k_uses_one_k_across_arms(self):
        rows = [dict(case="a", rep=i, arm="S", passed=True, score=1.0, usage=None, seconds=1.0) for i in range(3)]
        rows += [dict(case="a", rep=i, arm="M", passed=i < 4, score=1.0, usage=10.0, seconds=1.0) for i in range(5)]
        out = ps.analyze(rows, "S", boot=10)
        self.assertEqual({arm["k"] for arm in out["arms"].values()}, {3})
        self.assertIsNone(out["arms"]["S"]["cost_of_pass"])

    def test_miller(self):
        # (1.95996+0.84162)^2 * 4 = 31.4 -> 32 for sigma=2, effect=1
        self.assertEqual(ps.miller_n(2, 1), 32)
        self.assertEqual(ps.miller_n(1, 1), 8)

    def test_bootstrap_deterministic(self):
        d = [1, 1, 1, 1, 1]
        self.assertEqual(ps.bootstrap_ci(d, ps._med, 200, 1), [1, 1])
        d = [-2, 0, 1, 3, 4, 5]
        self.assertEqual(ps.bootstrap_ci(d, ps._med, 300, 7), ps.bootstrap_ci(d, ps._med, 300, 7))
        lo, hi = ps.bootstrap_ci(d, ps._med, 300, 7)
        self.assertTrue(-2 <= lo <= hi <= 5)

    def test_cli(self):
        rows = []
        for i in range(6):
            for rep in range(2):
                rows.append(dict(case=f"C{i}", rep=rep, arm="S", passed=i % 2 == 0,
                                 score=5, usage=100, seconds=10))
                rows.append(dict(case=f"C{i}", rep=rep, arm="M", passed=True,
                                 score=7 + i % 2, usage=150, seconds=20))
        with tempfile.TemporaryDirectory() as d:
            f = os.path.join(d, "r.jsonl")
            with open(f, "w") as fh:
                fh.write("\n".join(json.dumps(r) for r in rows))
            buf = io.StringIO()
            with redirect_stdout(buf):
                ps.main([f, "--baseline", "S", "--boot", "200", "--sigma-diff", "1", "--effect", "1"])
            out = json.loads(buf.getvalue())
            c = out["comparisons"][0]
            self.assertEqual(c["arm"], "M")
            self.assertEqual(c["mcnemar"]["arm_only_pass"], 3)
            self.assertAlmostEqual(c["mcnemar"]["p"], 0.25)
            self.assertAlmostEqual(c["wilcoxon"]["p"], 0.03125)
            self.assertEqual(c["seconds_ratio_median"], 2)
            self.assertEqual(c["usage_ratio_median"], 1.5)
            self.assertEqual(out["sample_size"]["n_cases"], 8)
            self.assertAlmostEqual(out["arms"]["S"]["cost_of_pass"], 200)
            # csv path
            g = os.path.join(d, "r.csv")
            with open(g, "w") as fh:
                fh.write("case,rep,arm,passed,score,usage,seconds\nA,1,S,true,5,1,2\nA,1,M,false,6,,3\n")
            r = ps.load(g)
            self.assertIs(r[1]["passed"], False)
            self.assertIsNone(r[1]["usage"])


if __name__ == "__main__":
    unittest.main()
