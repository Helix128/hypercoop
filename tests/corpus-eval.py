#!/usr/bin/env python3
"""Offline checks for scripts/corpus_eval.py: hidden graders and judge parsing."""
import importlib.util
import os
import tempfile
import unittest
from pathlib import Path

path = Path(__file__).resolve().parents[1] / "scripts" / "corpus_eval.py"
spec = importlib.util.spec_from_file_location("corpus_eval", path)
ce = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ce)

REFERENCE = {
    "normalize.py": "def normalize(value):\n    return value.strip().lower()\n",
    "priority.py": "def priority(value):\n    return {'urgent': 3, 'normal': 2, 'low': 1}.get(value, 0)\n",
    "adapter.py": "from normalize import normalize\ndef display(value):\n    return normalize(value)\n",
    "money.py": (
        "import re\nP = re.compile(r'-?\\$?(\\d{1,3}(,\\d{3})+|\\d+)(\\.\\d{1,2})?')\n"
        "def parse_amount(text):\n    t = text.strip()\n    if not P.fullmatch(t):\n        raise ValueError(text)\n"
        "    neg = t.startswith('-')\n    t = t.lstrip('-').lstrip('$').replace(',', '')\n"
        "    whole, _, frac = t.partition('.')\n    c = int(whole) * 100 + (int((frac + '0')[:2]) if frac else 0)\n"
        "    return -c if neg else c\n"),
    "rules.py": (
        "def apply_discount(cents, code):\n    c = code.strip().upper()\n    if c == '':\n        return cents\n"
        "    if c not in ('TEN', 'FLAT500', 'HALF'):\n        raise KeyError(code)\n    if cents < 0:\n        return cents\n"
        "    if c == 'TEN':\n        return (cents * 90 + 50) // 100\n    if c == 'HALF':\n        return (cents + 1) // 2\n"
        "    return max(0, cents - 500)\n"),
    "report.py": (
        "from money import parse_amount\nfrom rules import apply_discount\n"
        "def f(c):\n    return ('-' if c < 0 else '') + '$%d.%02d' % divmod(abs(c), 100)\n"
        "def render(lines):\n    rows = sorted(((n, apply_discount(parse_amount(a), k)) for n, a, k in lines), key=lambda x: x[0].lower())\n"
        "    return '\\n'.join([f'{n}: {f(c)}' for n, c in rows] + [f'TOTAL: {f(sum(c for _, c in rows))}'])\n"),
}


class CorpusEval(unittest.TestCase):
    def workdir(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        work = Path(tmp.name) / "work"
        work.mkdir()
        return work

    def test_reference_solutions_pass_hidden_checks(self):
        work = self.workdir()
        for name, text in REFERENCE.items():
            (work / name).write_text(text)
        for case in ("C09", "C10"):
            self.assertTrue(ce.grade_coding(case, work)["passed"], case)
        (work / "normalize.py").write_text("def normalize(value):\n    return value.strip()\n")
        self.assertTrue(ce.grade_coding("C08", work)["passed"])

    def test_untouched_fixture_fails(self):
        work = self.workdir()
        ce.prepare("C08", work)
        grade = ce.grade_coding("C08", work)
        self.assertFalse(grade["passed"])
        self.assertEqual(grade["score"], 0)

    def test_judge_parsing(self):
        self.assertEqual(ce.judge_json('ok {"scores": [2,2,1,0,2], "material_error": false}'), ([2, 2, 1, 0, 2], False))
        with self.assertRaises(ValueError):
            ce.judge_json('{"scores": [3,2,1,0,2], "material_error": false}')

    def test_plan_alternates_arm_order_and_resumes(self):
        class A:
            reps, cases, arms = 2, ["C01"], ["S", "SV", "M2", "HC"]
        jobs = ce.plan(A, {("C01", "S", 1)})
        self.assertEqual(jobs[:3], [("C01", "SV", 1), ("C01", "M2", 1), ("C01", "HC", 1)])
        self.assertEqual(jobs[3], ("C01", "SV", 2))


if __name__ == "__main__":
    unittest.main()
