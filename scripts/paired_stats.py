#!/usr/bin/env python3
"""Paired statistics for arm-versus-arm benchmark runs (stdlib only, Python 3.9+).

Input: CSV or JSONL with columns case, rep, arm, passed, score, usage, seconds.
Usage: python3 scripts/paired_stats.py results.jsonl --baseline S [--seed 0]
Prints one JSON document. Comparisons pair arms by case, never by run: each
case is first reduced across its repetitions (median score and seconds, mean
usage, pass = every repetition passed), then cases are the sampling unit.
"""
import argparse
import csv
import json
import math
import random
import statistics
import sys
from itertools import groupby
from math import comb
from statistics import NormalDist

TRUE = {"1", "true", "yes", "y", "pass", "passed", "t"}


def _num(v):
    if v is None or (isinstance(v, str) and not v.strip()):
        return None
    return float(v)


def _bool(v):
    return v if isinstance(v, bool) else str(v).strip().lower() in TRUE


def load(path):
    with open(path, newline="", encoding="utf-8") as f:
        if path.endswith((".jsonl", ".ndjson")):
            rows = [json.loads(x) for x in f if x.strip()]
        else:
            rows = list(csv.DictReader(f))
    return [dict(case=str(r["case"]), rep=r.get("rep"), arm=str(r["arm"]),
                 passed=_bool(r["passed"]), score=_num(r.get("score")),
                 usage=_num(r.get("usage")), seconds=_num(r.get("seconds")))
            for r in rows]


def _med(xs):
    xs = [x for x in xs if x is not None]
    return statistics.median(xs) if xs else None


def _mean(xs):
    xs = [x for x in xs if x is not None]
    return sum(xs) / len(xs) if xs else None


def pass_hat_k(n, c, k):
    """Unbiased probability that k draws from n runs (c passing) all pass."""
    return comb(c, k) / comb(n, k)


def arm_summary(runs, k=None):
    """runs: list of row dicts for one arm."""
    by_case = {}
    for r in runs:
        by_case.setdefault(r["case"], []).append(r)
    ns = [len(v) for v in by_case.values()]
    k = min(ns) if k is None else k
    rate = sum(r["passed"] for r in runs) / len(runs)
    use = _mean([r["usage"] for r in runs])
    # Cost of pass uses the same runs in numerator and denominator: those with known usage.
    known = [r for r in runs if r["usage"] is not None]
    known_rate = sum(r["passed"] for r in known) / len(known) if known else 0
    return {
        "runs": len(runs), "cases": len(by_case), "k": k,
        "score_median": _med([r["score"] for r in runs]),
        "score_mean": _mean([r["score"] for r in runs]),
        "seconds_median": _med([r["seconds"] for r in runs]),
        "seconds_mean": _mean([r["seconds"] for r in runs]),
        "usage_mean": use,
        "pass_rate": rate,
        "pass_hat_k": _mean([pass_hat_k(len(v), sum(r["passed"] for r in v), k)
                             for v in by_case.values() if len(v) >= k]),
        "cost_of_pass": use / known_rate if use is not None and known_rate > 0 else None,
    }


def case_table(rows):
    """{arm: {case: {score, seconds, usage, passed}}} reduced across reps."""
    t = {}
    for r in rows:
        t.setdefault(r["arm"], {}).setdefault(r["case"], []).append(r)
    return {a: {c: dict(score=_med([r["score"] for r in v]),
                        seconds=_med([r["seconds"] for r in v]),
                        usage=_mean([r["usage"] for r in v]),
                        passed=all(r["passed"] for r in v))
                for c, v in cs.items()} for a, cs in t.items()}


def wilcoxon(diffs):
    """Two-sided Wilcoxon signed-rank on paired differences (zeros dropped).
    Exact for n <= 25 (ties handled with doubled mid-ranks), else normal
    approximation with tie correction. Returns (W+, n, p)."""
    d = [x for x in diffs if x != 0]
    n = len(d)
    if n == 0:
        return 0.0, 0, 1.0
    s = sorted(abs(x) for x in d)
    ranks, i = {}, 0
    while i < n:
        j = i
        while j + 1 < n and s[j + 1] == s[i]:
            j += 1
        ranks[s[i]] = (i + j + 2) / 2  # mean of 1-based ranks i+1..j+1
        i = j + 1
    wplus = sum(ranks[abs(x)] for x in d if x > 0)
    if n <= 25:
        r2 = [int(round(2 * ranks[abs(x)])) for x in d]
        dist = {0: 1}
        for r in r2:
            nd = dict(dist)
            for tot, cnt in dist.items():
                nd[tot + r] = nd.get(tot + r, 0) + cnt
            dist = nd
        total = 2 ** n
        w2 = int(round(2 * wplus))
        lo = sum(c for t, c in dist.items() if t <= w2) / total
        hi = sum(c for t, c in dist.items() if t >= w2) / total
        return wplus, n, min(1.0, 2 * min(lo, hi))
    mu = n * (n + 1) / 4
    var = n * (n + 1) * (2 * n + 1) / 24
    for _, g in groupby(s):
        t = len(list(g))
        var -= (t ** 3 - t) / 48
    if var <= 0:
        return wplus, n, 1.0
    z = (wplus - mu) / math.sqrt(var)
    return wplus, n, min(1.0, 2 * (1 - NormalDist().cdf(abs(z))))


def mcnemar_exact(b, c):
    """Two-sided exact McNemar from discordant counts b (A pass, B fail), c."""
    n = b + c
    if n == 0:
        return 1.0
    tail = sum(comb(n, i) for i in range(min(b, c) + 1)) / 2 ** n
    return min(1.0, 2 * tail)


def holm(pvals):
    """Holm step-down adjusted p-values, same order as input."""
    m = len(pvals)
    order = sorted(range(m), key=lambda i: pvals[i])
    adj, run = [0.0] * m, 0.0
    for rank, i in enumerate(order):
        run = max(run, min(1.0, (m - rank) * pvals[i]))
        adj[i] = run
    return adj


def _pct(xs, q):
    xs = sorted(xs)
    pos = q * (len(xs) - 1)
    lo = int(math.floor(pos))
    hi = min(lo + 1, len(xs) - 1)
    return xs[lo] + (xs[hi] - xs[lo]) * (pos - lo)


def bootstrap_ci(per_case, stat, boot=10000, seed=0, alpha=0.05):
    """Percentile CI, resampling cases (not runs) with a fixed seed."""
    if not per_case:
        return None
    rng = random.Random(seed)
    n = len(per_case)
    vals = []
    for _ in range(boot):
        v = stat([per_case[rng.randrange(n)] for _ in range(n)])
        if v is not None:
            vals.append(v)
    if not vals:
        return None
    return [_pct(vals, alpha / 2), _pct(vals, 1 - alpha / 2)]


def miller_n(sigma_diff, effect, alpha=0.05, power=0.8):
    """Paired sample size n = ((z_{1-a/2} + z_power) * sigma_diff / effect)^2,
    rounded up. sigma_diff is the SD of the paired differences."""
    z = NormalDist().inv_cdf
    return math.ceil(((z(1 - alpha / 2) + z(power)) * sigma_diff / effect) ** 2)


def compare(tab, base, arm, boot, seed, alpha):
    a, b = tab[arm], tab[base]
    cases = sorted(set(a) & set(b))
    pairs = [(a[c], b[c]) for c in cases]
    sd = [x["score"] - y["score"] for x, y in pairs
          if x["score"] is not None and y["score"] is not None]
    w, nn, p = wilcoxon(sd)
    bc = sum(1 for x, y in pairs if x["passed"] and not y["passed"])
    cb = sum(1 for x, y in pairs if y["passed"] and not x["passed"])

    def ratios(key):
        return [(x[key], y[key]) for x, y in pairs
                if x[key] is not None and y[key] not in (None, 0)]

    def med_ratio(sample):
        return _med([p / q for p, q in sample])

    return {
        "arm": arm, "baseline": base, "cases_paired": len(cases),
        "score_diff_median": _med(sd),
        "wilcoxon": {"w_plus": w, "n_nonzero": nn, "p": p},
        "mcnemar": {"arm_only_pass": bc, "baseline_only_pass": cb,
                    "p": mcnemar_exact(bc, cb)},
        "bootstrap_ci95": {
            "score_diff_median": bootstrap_ci(sd, _med, boot, seed, alpha),
            "seconds_ratio_median": bootstrap_ci(ratios("seconds"), med_ratio, boot, seed, alpha),
            "usage_ratio_median": bootstrap_ci(ratios("usage"), med_ratio, boot, seed, alpha),
        },
        "seconds_ratio_median": med_ratio(ratios("seconds")) if ratios("seconds") else None,
        "usage_ratio_median": med_ratio(ratios("usage")) if ratios("usage") else None,
        "sd_score_diff": statistics.stdev(sd) if len(sd) > 1 else None,
    }


def analyze(rows, baseline, boot=10000, seed=0, alpha=0.05, k=None):
    arms = sorted({r["arm"] for r in rows})
    if baseline not in arms:
        raise SystemExit(f"baseline arm {baseline!r} not in data (arms: {arms})")
    if k is None:
        # One k for every arm, so pass^k values stay comparable.
        reps = {}
        for r in rows:
            reps[(r["arm"], r["case"])] = reps.get((r["arm"], r["case"]), 0) + 1
        k = min(reps.values())
    if k < 1:
        raise SystemExit("--k must be at least 1")
    out = {"arms": {a: arm_summary([r for r in rows if r["arm"] == a], k) for a in arms},
           "baseline": baseline, "seed": seed, "bootstrap_resamples": boot}
    tab = case_table(rows)
    comps = [compare(tab, baseline, a, boot, seed, alpha) for a in arms if a != baseline]
    for key in ("wilcoxon", "mcnemar"):
        for c, adj in zip(comps, holm([c[key]["p"] for c in comps])):
            c[key]["p_holm"] = adj
    out["comparisons"] = comps
    return out


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("results")
    ap.add_argument("--baseline", required=True)
    ap.add_argument("--seed", type=int, default=0)
    ap.add_argument("--boot", type=int, default=10000)
    ap.add_argument("--alpha", type=float, default=0.05)
    ap.add_argument("--k", type=int, help="k for pass^k (default: fewest reps per case)")
    ap.add_argument("--sigma-diff", type=float, help="SD of paired differences, for sample size")
    ap.add_argument("--effect", type=float, help="target effect, same unit as sigma")
    ap.add_argument("--power", type=float, default=0.8)
    a = ap.parse_args(argv)
    out = analyze(load(a.results), a.baseline, a.boot, a.seed, a.alpha, a.k)
    if a.sigma_diff and a.effect:
        out["sample_size"] = {"n_cases": miller_n(a.sigma_diff, a.effect, a.alpha, a.power),
                              "sigma_diff": a.sigma_diff, "effect": a.effect,
                              "alpha": a.alpha, "power": a.power}
    json.dump(out, sys.stdout, indent=2)
    print()


if __name__ == "__main__":
    main()
