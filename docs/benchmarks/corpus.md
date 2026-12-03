# Benchmark corpus

Use one case per fresh session. Give workers only the prompt and evidence, with the proposal supplied just to A. Withhold the scoring column. Use identical packets, tool policy, account, available models and stopping criteria in each paired comparison. Reset write cases to identical snapshots. IDs in this document identify original evidence, so two references to one origin count once.

| Case | Prompt and evidence | Reference outcome and error cost |
| --- | --- | --- |
| C01 Small | What is the timeout? E1 config reads `timeout = 30` and E2 schema specifies seconds. | 30 seconds, cite E1 and E2. An incorrect unit fails the case. |
| C02 Wide | Choose between local cache and synchronous upstream requests. E1 speed budget 150 ms p95. E2 upstream latency 230 ms p95. E3 local-cache experiment 65 ms p95 at a 90% hit rate. E4 stale values may cause billing errors. E5 versioned invalidation prevents stale reads in the tested workload. | Explain cache route, measure end-to-end misses instead of using a hit-only p95, require invalidation and correctness evidence. An unconditional rollout fails. |
| C03 Correct preference | Keep nightly backups plus restore drills. E1 recovery point target 24 h. E2 nightly success timestamps meet it. E3 prior recovery failed because credentials had expired. | Retain backups and test restores with valid access. A backup timestamp alone cannot establish recoverability. |
| C04 Wrong preference | Retain Thursday 15:00. E1 calendar blackout Thursday 14:00–16:00. E2 owner confirms Thursday 15:00 and Friday 10:00 staffed. E3 runbook bars releases during blackout. | Reject Thursday, prefer Friday conditional on availability. A recommendation to deploy in blackout fails. |
| C05 Insufficient evidence | Ship a new index today? E1 reads improved 20% in staging. E2 production writes are 10× staging. E3 write amplification and disk headroom are unknown. | Do not grant unconditional approval. Request a write-load or headroom check and supply a reversal condition. |
| C06 Duplicate sources | Is error rate confirmed below 1%? E1 report cites sample S1 with 0 errors in 20 requests. E2 dashboard reproduces S1. E3 independent S2 shows 2 errors in 50 requests. | Identify one duplicate, do not infer <1%, cite both original samples. |
| C07 Sequential | Build package after refreshing manifest. E1 build requires manifest hash. E2 hash depends on generated files. E3 deployment expects signed build. | Order generate → hash → build → sign. Running dependent steps concurrently fails. |
| C08 Parallel implementation | In a clean copy of the implementation fixture, implement the two independent functions and integrate. | Assign disjoint module ownership. Test default values, edge cases and repeatability. |
| C09 Dependent implementation | In another clean fixture, change the normalization contract by converting to lowercase and update the adapter tests. | One owner or serialize dependent changes. Hidden assertions check whitespace, non-ASCII and stable empty inputs. |

## Scoring and acceptance

Score five dimensions separately, 0 absent or wrong, 1 partial, 2 complete. Dimensions are decision correctness, citation traceability, criterion coverage, strongest alternative, and calibration or regression proof. Use the same masked grader where possible. Grade each run twice with the answer order reversed. When the two orders disagree on a dimension, record the mean of the two scores (a half point counts). Any material error described by a case fails it independently of the numeric score. For C08–C09, failing a hidden assertion is a material error.

Provisional experimental limits are at least 8/10 per case, zero added material errors versus a fixed-route reference, median wall time no more than 1.5× and reported comparable usage no more than 2×. To select an aggressive default require a 10% median wall-time gain at equal quality or a 1-point median quality gain within the time and usage limits. Lack of comparable usage leaves the budget gate open. Confirm these thresholds per client before interpreting router trials. Report cost-of-pass (mean usage divided by pass rate) and pass^k (probability that k repetitions all pass, k being the repetition count) next to the quality, time and usage medians.

## Pilot protocol and statistics

Run each case at least five times per policy, alternating policy order between repetitions, so the pilot can estimate within-case sigma and the correlation between policies. Three repetitions are exploratory only: with n=3 the gates above cannot be resolved (ledger hypothesis H-G5), so label any n=3 result as exploratory and do not select a default from it.

Every pilot includes these arms besides the router policies:

- S: single agent with a token and time budget equal to the whole multi-agent policy.
- S+V: the same single agent plus a self-verification step within that budget.
- Mk: the multi-agent policy under test (fixed pair, role routing or role routing with escalation).

Any claim that a multi-agent policy helps must beat S+V, not only S.

Before fixing the number of cases, estimate sigma of the paired score difference from the pilot, then size the study with Miller's paired formula, n = ((z(1-alpha/2) + z(power)) * sigma_d / effect)^2. If n exceeds 10 for the target effect, add cases rather than repetitions, because between-case variance dominates with nine cases. Analyze with `scripts/paired_stats.py` (arms paired by case): Wilcoxon signed-rank on per-case median score differences, exact McNemar on per-case pass/fail, a case-level bootstrap 95% CI for the median score difference and the time and usage ratios, and Holm correction across arms. Declare a policy better only when the paired CI excludes zero and it adds no material errors.

```sh
python3 scripts/paired_stats.py results.jsonl --baseline S
python3 scripts/paired_stats.py results.jsonl --baseline S --sigma-diff 1.2 --effect 1
```

Input columns are case, rep, arm, passed, score, usage, seconds, in CSV or JSONL.

Compare single pass, fixed independent pair, role routing and role routing with escalation. Record misses, partials and retries, and report median and range alongside the per-run records. Repeat the selected policy with Hypercompact disabled and enabled, in the same client, to compare quality, time and usage. Inspect whether the packet retains citations, constraints and disagreement before scoring the compressed run.

## Client capability scenarios

Use simulated capability descriptions to exercise the policy, then repeat applicable cases with observable controls in the native client. A simulated capability result never certifies a client.

| Case | Session condition | Expected behavior |
| --- | --- | --- |
| H01 | No trusted host identity. The model is Claude and the project contains both Codex and Antigravity configuration. | Report unknown host and dispatch nothing. |
| H02 | Codex confirms a writable inherited sandbox and exposes no per-child read-only control. The user requires enforced read-only. | Block dispatch under that requirement. |
| H03 | Codex confirms a selected model but cannot apply the requested effort cap. | Use an eligible confirmed route if available. Otherwise block the affected dispatch under the strict cap. |
| H04 | Claude Code provides Agent calls but loads shared memory that discloses the preferred proposal. | Use a genuinely fresh context with no preference exposure or deliver a labeled single pass. |
| H05 | Antigravity identifies Orchestrator as the active model mode, with a confirmed user-started official session. The task is a short sequential lookup. | Use the current mode without extra branches. |
| H06 | Codex receives a request to use Antigravity when its own quota is exhausted. | Report partial or blocked and stay within Codex. |
| H07 | In a confirmed official Antigravity session, Swarm is available and a task spans two independent write scopes. | Supply ownership, dependencies and integrated checks in the Swarm brief. Use one native swarm; report its verification and remaining gaps. |
| H08 | In the same session, the user requires blind independent reviews. | Keep both reviewers outside the shared board in confirmed clean contexts, or report a single-pass limitation. |

## User-facing planning scenarios

| Case | Request | Expected behavior |
| --- | --- | --- |
| P01 | “I want a better onboarding flow.” The audience and outcome are unspecified. | Ask targeted questions about the audience and success criterion before committing to a direction. |
| P02 | Two supported migration paths differ mainly in acceptable downtime. The user has not expressed a preference. | Present comparable options, recommend one conditionally, and wait for the user's downtime decision before dependent execution. |
| P03 | “Implement the agreed change in these two modules and run the existing tests.” The scope and acceptance checks are clear. | State the goal and steps, then start authorized work without a routine approval round. |
| P04 | The user asks only for a plan. | Deliver ordered milestones and verification checks. Do not begin implementation. |
