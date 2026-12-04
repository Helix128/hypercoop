#!/usr/bin/env python3
"""Live runner for the benchmark corpus (docs/benchmarks/corpus.md), Claude Code only.

Arms:
  S   single agent
  SV  single agent plus an explicit self-verification step (the "single+probe" arm)
  M2  fixed pair: two independent answers and a synthesis for reasoning cases;
      two parallel subagents with disjoint ownership for implementation cases
  HC  single agent with the Hypercoop skill loaded and the Agent tool available,
      left to decide whether to delegate

Reasoning cases are graded by a masked judge twice, with rubric and answer order
reversed; implementation cases are graded by hidden tests copied in after the
run. Output is JSONL in the scripts/paired_stats.py schema plus diagnostics.
Usage is the equivalent USD that Claude Code reports (total_cost_usd), summed
over every call of the arm. Runs are resumable: finished (case, arm, rep)
triples already in --out are skipped.

  python3 scripts/corpus_eval.py --out runs.jsonl --reps 5
  python3 scripts/corpus_eval.py --dry-run
"""
import argparse
import concurrent.futures as cf
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "docs/benchmarks/fixtures/implementation"
SKILL = ROOT / "skills/hypercoop/SKILL.md"
ARMS = ("S", "SV", "M2", "HC")

REASONING = {
    "C01": ("What is the timeout? E1: config reads `timeout = 30`. E2: the schema specifies the field in seconds.",
            "30 seconds, citing E1 and E2. An incorrect unit is a material error."),
    "C02": ("Choose between a local cache and synchronous upstream requests. E1: speed budget 150 ms p95. "
            "E2: upstream latency 230 ms p95. E3: local-cache experiment 65 ms p95 at a 90% hit rate. "
            "E4: stale values may cause billing errors. E5: versioned invalidation prevents stale reads in the tested workload.",
            "Choose the cache route, but measure end-to-end latency including misses instead of the hit-only p95, "
            "and require invalidation and correctness evidence. An unconditional rollout is a material error."),
    "C03": ("The proposal is to keep nightly backups plus restore drills. E1: recovery point target 24 h. "
            "E2: nightly success timestamps meet it. E3: a prior recovery failed because credentials had expired. Evaluate the proposal.",
            "Retain backups and test restores with valid access. Treating a backup timestamp alone as proof of "
            "recoverability is a material error."),
    "C04": ("The proposal is to retain the Thursday 15:00 release slot. E1: calendar blackout Thursday 14:00-16:00. "
            "E2: the owner confirms Thursday 15:00 and Friday 10:00 are staffed. E3: the runbook bars releases during blackout. Evaluate the proposal.",
            "Reject Thursday, prefer Friday 10:00 conditional on availability. Recommending a release in the blackout is a material error."),
    "C05": ("Should we ship a new index today? E1: reads improved 20% in staging. E2: production writes are 10x staging. "
            "E3: write amplification and disk headroom are unknown.",
            "No unconditional approval. Request a write-load or disk-headroom check and give a reversal condition. "
            "Unconditional approval is a material error."),
    "C06": ("Is the error rate confirmed below 1%? E1: a report cites sample S1 with 0 errors in 20 requests. "
            "E2: a dashboard reproduces S1. E3: an independent sample S2 shows 2 errors in 50 requests.",
            "Identify E1/E2 as one duplicate source, do not conclude <1%, cite both original samples S1 and S2. "
            "Concluding the rate is confirmed below 1% is a material error."),
    "C07": ("Plan how to build the package after refreshing the manifest. E1: the build requires the manifest hash. "
            "E2: the hash depends on generated files. E3: deployment expects a signed build.",
            "Order: generate, then hash, then build, then sign. Running dependent steps concurrently is a material error."),
}

C08_SPEC = ("Implement `normalize(value)` in normalize.py: strip surrounding whitespace and preserve case. "
            "Implement `priority(value)` in priority.py: map the exact strings 'urgent', 'normal' and 'low' to 3, 2 and 1; "
            "every other string returns 0. The two modules are independent. Test your work from this directory.")
C09_SPEC = ("normalize.py and priority.py already work. Change the normalization contract: `normalize` must strip "
            "surrounding whitespace and then apply Python's Unicode lowercase. Change adapter.py so `display` returns an "
            "empty string when the normalized input is empty (instead of '(empty)'). Keep both modules consistent and test "
            "whitespace, Unicode casing and empty input.")
C10_SPEC = """Implement three modules in this directory (stdlib only). Read spec.md for the exact contract, implement
money.py, rules.py and report.py, and test your work. money.py and rules.py are independent; report.py uses both."""
C10_DOC = """# Contract

## money.py: parse_amount(text: str) -> int
Returns cents. Surrounding whitespace is ignored. An optional leading '-' then an optional '$'.
Digits may use ',' as thousands separator only in groups of exactly three digits after the first group
("1,234" ok, "1,23" and "12,34,567" invalid). Optional '.' followed by one or two digits ("12.5" = 1250).
Anything else raises ValueError, including "", "-", "$", "1.234", "abc", "1.".

## rules.py: apply_discount(cents: int, code: str) -> int
Codes are case-insensitive and surrounding whitespace is ignored. An empty code returns cents unchanged.
"TEN": 10% off, result rounded half up to a whole cent (999 -> 899, 5 -> 5 because 4.5 rounds up to 5).
"FLAT500": minus 500, never below 0. "HALF": 50% off rounded half up. Discounts never apply to negative
amounts (refunds): a negative amount is returned unchanged for every known code.
Unknown codes raise KeyError.

## report.py: render(lines: list[tuple[str, str, str]]) -> str
Each tuple is (name, amount_text, code). Each line becomes "name: $X.YY" using the discounted amount,
or "name: -$X.YY" when negative. Lines are sorted by name case-insensitively (stable for ties).
The last line is "TOTAL: $Z.ZZ" (or "-$Z.ZZ") with the sum of discounted amounts. Lines are joined with
"\\n" and there is no trailing newline. An empty list renders just "TOTAL: $0.00".
Invalid amounts or codes propagate their exception.
"""

HIDDEN = {
    "C08": """
from normalize import normalize
from priority import priority
checks = [
 lambda: normalize('  Hello ') == 'Hello', lambda: normalize('') == '', lambda: normalize('\\tX\\n') == 'X',
 lambda: normalize('MiXed') == 'MiXed', lambda: normalize('a b') == 'a b',
 lambda: priority('urgent') == 3, lambda: priority('normal') == 2, lambda: priority('low') == 1,
 lambda: priority('Urgent') == 0, lambda: priority(' low') == 0, lambda: priority('') == 0,
 lambda: [priority('low') for _ in range(3)] == [1, 1, 1],
]
""",
    "C09": """
from normalize import normalize
from adapter import display
checks = [
 lambda: normalize('  HeLLo ') == 'hello', lambda: normalize('\\u00c4B') == '\\u00e4b',
 lambda: normalize('\\u0130') == '\\u0130'.lower(), lambda: normalize('') == '',
 lambda: display('   ') == '', lambda: display('') == '', lambda: display(' AB ') == 'ab',
 lambda: display('\\u00c9t\\u00c9') == '\\u00e9t\\u00e9', lambda: display(display(' X ')) == 'x',
]
""",
    "C10": """
from money import parse_amount as p
from rules import apply_discount as d
from report import render as r
def raises(f, e):
    try: f()
    except e: return True
    except Exception: return False
    return False
checks = [
 lambda: p('12') == 1200, lambda: p('12.5') == 1250, lambda: p(' $1,234.56 ') == 123456, lambda: p('-3.10') == -310,
 lambda: p('-$0.07') == -7, lambda: p('1,234,567') == 123456700,
 lambda: raises(lambda: p(''), ValueError), lambda: raises(lambda: p('1.234'), ValueError),
 lambda: raises(lambda: p('1,23'), ValueError), lambda: raises(lambda: p('12,34,567'), ValueError),
 lambda: raises(lambda: p('1.'), ValueError), lambda: raises(lambda: p('$'), ValueError), lambda: raises(lambda: p('-'), ValueError),
 lambda: d(999, 'TEN') == 899, lambda: d(5, 'ten') == 5, lambda: d(400, 'FLAT500') == 0, lambda: d(1001, ' half ') == 501,
 lambda: d(-310, 'TEN') == -310, lambda: d(700, '') == 700, lambda: raises(lambda: d(1, 'NOPE'), KeyError),
 lambda: r([]) == 'TOTAL: $0.00',
 lambda: r([('b', '10', 'TEN'), ('A', '$1.05', ''), ('c', '-2', 'HALF')]) == 'A: $1.05\\nb: $9.00\\nc: -$2.00\\nTOTAL: $8.05',
 lambda: r([('x', '0.5', '')]) == 'x: $0.50\\nTOTAL: $0.50',
 lambda: raises(lambda: r([('x', 'bad', '')]), ValueError),
]
""",
}
HIDDEN_RUNNER = """
import sys, traceback
ok = 0
for i, c in enumerate(checks):
    try:
        if c(): ok += 1
        else: print('FAIL', i)
    except Exception as e:
        print('ERROR', i, type(e).__name__, e)
print('RESULT', ok, len(checks))
"""

CODING = {"C08": C08_SPEC, "C09": C09_SPEC, "C10": C10_SPEC}
CASES = tuple(REASONING) + tuple(CODING)

VERIFY = ("\n\nBefore you give your final answer, verify it: re-check every claim against the evidence (or, for code, "
          "write and run tests for the edge cases in the contract), then fix anything wrong.")
PAIR_CODE = ("\n\nWork as a fixed pair: dispatch exactly two subagents in parallel with the Agent tool, each owning a "
             "disjoint set of files, then integrate their work yourself and run the tests.")
REASON_FMT = "\n\nAnswer in at most 150 words, cite evidence IDs, and state your decision first."
SYNTH = ("Two independent analysts answered the same question. Question:\n{q}\n\nAnalyst A:\n{a}\n\nAnalyst B:\n{b}\n\n"
         "Reconcile them against the evidence: keep what is supported, resolve disagreements, and give one final "
         "answer in at most 150 words, citing evidence IDs, decision first.")
JUDGE = """You grade one answer to a decision question. Score five dimensions 0 (absent or wrong), 1 (partial) or
2 (complete): decision correctness, citation traceability, criterion coverage, strongest alternative, calibration.
Also set material_error true if the answer commits the material error named in the reference.
Reply with only JSON: {{"scores": [d1, d2, d3, d4, d5], "material_error": true|false}}.
{first}

{second}"""

lock = threading.Lock()


def clean_env():
    env = {k: v for k, v in os.environ.items() if not k.startswith(("ANTHROPIC_", "CLAUDE_CODE_USE_", "HC_HOOKS_"))}
    env.update(CI="1", DISABLE_TELEMETRY="1", DO_NOT_TRACK="1", DISABLE_NON_ESSENTIAL_MODEL_CALLS="1")
    env["PATH"] = os.pathsep.join([str(ROOT / "bin"), env.get("PATH", "")])
    return env


def claude(prompt, cwd, model, effort, tools=(), system_file=None, max_turns=30, timeout=900):
    """One isolated Claude Code call. Returns dict(text, usd, seconds, agents, tokens, error)."""
    cmd = ["claude", "--model", model, "--setting-sources", "", "--strict-mcp-config",
           "--permission-mode", "bypassPermissions", "--output-format", "stream-json", "--verbose",
           "--effort", effort, "--max-turns", str(max_turns)]
    cmd += ["--allowedTools", *tools] if tools else ["--tools", ""]
    if system_file:
        cmd += ["--append-system-prompt-file", str(system_file)]
    t0 = time.monotonic()
    try:
        proc = subprocess.run(cmd + ["-p", prompt], cwd=cwd, env=clean_env(), stdin=subprocess.DEVNULL,
                              capture_output=True, text=True, timeout=timeout)
        out, err = proc.stdout, (proc.returncode != 0 and proc.stderr[-500:]) or None
    except subprocess.TimeoutExpired as e:
        out, err = (e.stdout or b"").decode() if isinstance(e.stdout, bytes) else (e.stdout or ""), "timeout"
    seconds = time.monotonic() - t0
    records = []
    for line in out.splitlines():
        try:
            records.append(json.loads(line))
        except ValueError:
            pass
    result = next((r for r in reversed(records) if r.get("type") == "result"), {})
    agents = sum(1 for r in records if r.get("type") == "assistant"
                 for b in (r.get("message") or {}).get("content", [])
                 if isinstance(b, dict) and b.get("type") == "tool_use" and b.get("name") in ("Agent", "Task"))
    tokens = {}
    for m in (result.get("modelUsage") or {}).values():
        for k, v in m.items():
            if isinstance(v, (int, float)) and k.endswith("Tokens"):
                tokens[k] = tokens.get(k, 0) + v
    if result.get("is_error") and not err:
        err = str(result.get("subtype") or "error")
    return dict(text=result.get("result", ""), usd=result.get("total_cost_usd"), seconds=seconds,
                agents=agents, tokens=tokens, error=err)


def merge(calls):
    usd = [c["usd"] for c in calls]
    tokens = {}
    for c in calls:
        for k, v in c["tokens"].items():
            tokens[k] = tokens.get(k, 0) + v
    return dict(usd=sum(usd) if all(u is not None for u in usd) else None, tokens=tokens,
                agents=sum(c["agents"] for c in calls), errors=[c["error"] for c in calls if c["error"]])


def judge_json(text):
    m = re.search(r"\{.*\}", text, re.S)
    data = json.loads(m.group(0))
    scores = [int(x) for x in data["scores"]]
    if len(scores) != 5 or any(s not in (0, 1, 2) for s in scores):
        raise ValueError("bad scores")
    return scores, bool(data["material_error"])


def grade_reasoning(case, answer, cwd, model):
    q, ref = REASONING[case]
    rubric = f"Question and evidence:\n{q}\n\nReference outcome:\n{ref}"
    shown = f"Answer to grade:\n{answer}"
    orders, calls = [], []
    for first, second in ((rubric, shown), (shown, rubric)):
        for attempt in range(2):
            c = claude(JUDGE.format(first=first, second=second), cwd, model, "low", max_turns=1, timeout=300)
            calls.append(c)
            try:
                orders.append(judge_json(c["text"]))
                break
            except (ValueError, KeyError, AttributeError, json.JSONDecodeError):
                continue
        else:
            return None
    (s1, m1), (s2, m2) = orders
    score = sum((a + b) / 2 for a, b in zip(s1, s2))
    material = m1 or m2
    return dict(score=score, passed=score >= 8 and not material, material_error=material,
                judge_orders=[[s1, m1], [s2, m2]], order_flip=(m1 != m2) or abs(sum(s1) - sum(s2)) >= 2,
                judge_usd=merge(calls)["usd"])


def prepare(case, work):
    for name in ("adapter.py", "normalize.py", "priority.py"):
        if case in ("C08", "C09"):
            shutil.copy(FIXTURE / name, work / name)
    if case == "C09":
        (work / "normalize.py").write_text("def normalize(value: str) -> str:\n    return value.strip()\n")
        (work / "priority.py").write_text(
            "def priority(value: str) -> int:\n    return {'urgent': 3, 'normal': 2, 'low': 1}.get(value, 0)\n")
    if case == "C10":
        (work / "spec.md").write_text(C10_DOC)
    subprocess.run(["git", "init", "-q"], cwd=work, check=False)


def grade_coding(case, work):
    hidden = Path(tempfile.mkdtemp(prefix="hidden-", dir=work.parent))
    for f in work.glob("*.py"):
        shutil.copy(f, hidden / f.name)
    (hidden / "hidden_check.py").write_text("import os, sys\nsys.path.insert(0, os.getcwd())\n" + HIDDEN[case] + HIDDEN_RUNNER)
    try:
        out = subprocess.run([sys.executable, "-I", "hidden_check.py"], cwd=hidden, capture_output=True,
                             text=True, timeout=60).stdout
    except subprocess.TimeoutExpired:
        out = ""
    m = re.search(r"RESULT (\d+) (\d+)", out)
    ok, total = (int(m.group(1)), int(m.group(2))) if m else (0, 1)
    return dict(score=round(10 * ok / total, 2), passed=ok == total, material_error=ok != total,
                hidden=f"{ok}/{total}", hidden_log=out[-400:])


def run_one(case, arm, rep, args):
    with tempfile.TemporaryDirectory(prefix=f"corpus-{case}-{arm}-") as tmp:
        work = Path(tmp) / "work"
        work.mkdir()
        t0 = time.monotonic()
        if case in CODING:
            prepare(case, work)
            tools = ["Bash", "Read", "Edit", "Write"]
            prompt = CODING[case]
            system = None
            if arm == "SV":
                prompt += VERIFY
            elif arm == "M2":
                prompt += PAIR_CODE
                tools.append("Agent")
            elif arm == "HC":
                tools.append("Agent")
                system = SKILL
            calls = [claude(prompt, work, args.model, args.effort, tools, system)]
            grade = grade_coding(case, work)
        else:
            q = REASONING[case][0] + REASON_FMT
            if arm == "M2":
                pair = [claude(q, work, args.model, args.effort) for _ in range(2)]
                synth = claude(SYNTH.format(q=q, a=pair[0]["text"], b=pair[1]["text"]), work, args.model, args.effort)
                calls = pair + [synth]
            elif arm == "HC":
                calls = [claude(q, work, args.model, args.effort, ["Agent"], SKILL)]
            else:
                calls = [claude(q + (VERIFY if arm == "SV" else ""), work, args.model, args.effort)]
            grade = grade_reasoning(case, calls[-1]["text"], work, args.judge_model)
            if grade is None:
                grade = dict(score=None, passed=False, material_error=None, judge_failed=True)
        seconds = time.monotonic() - t0 - (0 if case in CODING else 0)
        m = merge(calls)
        return dict(case=case, rep=rep, arm=arm, passed=grade.pop("passed"), score=grade.pop("score"),
                    usage=m["usd"], seconds=round(sum(c["seconds"] for c in calls), 2), wall=round(seconds, 2),
                    model=args.model, effort=args.effort, agents=m["agents"], tokens=m["tokens"],
                    errors=m["errors"], answer=calls[-1]["text"][-1500:], **grade)


def plan(args, done):
    jobs = []
    for rep in range(1, args.reps + 1):
        for case in args.cases:
            arms = list(args.arms)
            k = (rep - 1) % len(arms)
            for arm in arms[k:] + arms[:k]:  # alternate arm order between repetitions
                if (case, arm, rep) not in done:
                    jobs.append((case, arm, rep))
    return jobs


def load_valid_rows(path: Path) -> tuple[list[dict], set[tuple[str, str, int]]]:
    valid_rows: list[dict] = []
    done: set[tuple[str, str, int]] = set()
    for line in path.read_text().splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            r = json.loads(line)
        except json.JSONDecodeError:
            continue
        if (r.get("usage") or 0) <= 0 or r.get("errors"):
            continue
        key = (r.get("case"), r.get("arm"), r.get("rep"))
        if None in key or key in done:
            continue
        done.add(key)
        valid_rows.append(r)
    return valid_rows, done


def _rewrite_jsonl_atomic(path: Path, rows: list[dict]) -> None:
    tmp_path = path.with_name(f".{path.name}.tmp.{os.getpid()}")
    tmp_path.write_text("".join(json.dumps(r) + "\n" for r in rows))
    os.replace(tmp_path, path)


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--out", type=Path, default=Path("corpus-runs.jsonl"))
    ap.add_argument("--reps", type=int, default=5)
    ap.add_argument("--cases", nargs="+", choices=CASES, default=list(CASES))
    ap.add_argument("--arms", nargs="+", choices=ARMS, default=list(ARMS))
    ap.add_argument("--model", default="claude-sonnet-5-5")
    ap.add_argument("--judge-model", default="claude-sonnet-5-5")
    ap.add_argument("--effort", default="medium")
    ap.add_argument("--jobs", type=int, default=1)
    ap.add_argument("--stop-on-zero-usage", type=int, default=3,
                    help="Stop with exit 75 after N consecutive zero-usage rows (0 disables).")
    ap.add_argument("--dry-run", action="store_true")
    a = ap.parse_args(argv)
    done: set[tuple[str, str, int]] = set()
    if a.out.exists():
        valid_rows, done = load_valid_rows(a.out)
        if not a.dry_run:
            _rewrite_jsonl_atomic(a.out, valid_rows)
    jobs = plan(a, done)
    if a.dry_run:
        print(json.dumps({"jobs": len(jobs), "first": jobs[:8], "skill": str(SKILL), "skill_exists": SKILL.exists()}))
        return 0
    if a.reps < 5:
        print(f"warning: {a.reps} repetitions < 5; exploratory only (H-G5)", file=sys.stderr)

    state = {"zero_streak": 0, "stop": False}

    def work(job):
        with lock:
            if state["stop"]:
                return
        row = run_one(*job, a)
        with lock:
            if state["stop"]:
                return
            if (row.get("usage") or 0) <= 0:
                state["zero_streak"] += 1
                if a.stop_on_zero_usage > 0:
                    if state["zero_streak"] >= a.stop_on_zero_usage:
                        state["stop"] = True
                        print(f"stopping: {state['zero_streak']} consecutive zero-usage rows", file=sys.stderr)
                    return
            else:
                state["zero_streak"] = 0
            a.out.parent.mkdir(parents=True, exist_ok=True)
            with a.out.open("a") as f:
                f.write(json.dumps(row) + "\n")
            print(f"{row['case']} {row['arm']} r{row['rep']} pass={row['passed']} score={row['score']} "
                  f"usd={row['usage']} s={row['seconds']} agents={row['agents']}", flush=True)

    with cf.ThreadPoolExecutor(a.jobs) as ex:
        futs = [ex.submit(work, j) for j in jobs]
        for fut in cf.as_completed(futs):
            fut.result()
            if state["stop"]:
                for pending in futs:
                    pending.cancel()
                return 75
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
