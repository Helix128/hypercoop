# Hypercoop CLI workflow

Run these commands from the project root. Set `HC` to the managed executable. Quote the path for projects whose names contain spaces.

```sh
HC="$PWD/.hypercoop/bin/hypercoop"
"$HC" --version
"$HC" --schema-version
```

For user installations, use `HC="$HOME/.local/bin/hypercoop"`. Match both values to the skill metadata. Reinstall or update the managed components together if they differ.

## Build the plan

Use discovery and user answers to capture scope, constraints, assumptions, decisions, and measurable acceptance. Link each criterion to its requirement. Use one task per independent unit of work, with dependencies where order matters.

| Role | Expected output |
|---|---|
| Coordinator | Approved criteria, assignments, reconciled outcomes, and final status |
| Analyst | Requirement IDs, examples and acceptance conditions |
| Designer | Design decision and compatibility, migration, or rollback considerations |
| Implementer | Scoped local change, revision, and reproducible checks |
| QA | Positive and negative acceptance cases, regression evidence, and unresolved failures |
| Security reviewer | Defensive findings, scoped controls, evidence and accountable review |
| Maintainer | Repeatable build and recovery steps, ownership, and residual risks |

Choose only the roles the work needs. Before planning parallel work, `dispatch` gives advisory per-layer decisions from estimated work. It reads JSON from stdin and touches no state:

```sh
"$HC" --json dispatch <<'JSON'
{"concurrency": 3, "c_alg": 1000, "tasks": [
  {"id": "A", "class": "broad", "tau": 8000, "reads": ["src/a"], "verifiable": true},
  {"id": "B", "class": "broad", "tau": 8000, "reads": ["src/b"], "verifiable": true},
  {"id": "W", "class": "impl", "tau": 5000, "writes": ["lib"], "verifiable": true, "depends_on": ["A"]}]}
JSON
```

`class` is `lookup`, `comparison`, `broad`, `chain` or `impl`; `tau` is the estimated token budget; `c_alg` is the context each worker must repeat (default 0). Reads with Jaccard overlap above `jaccard` (0.5) merge into one group. Each layer reports `groups`, `rho` = Σtau / (max group tau + `c_alg`), `parallel` (rho above `alpha`, 1.9), `k` = min(groups, concurrency, class cap: lookup 1, comparison 4, chain 1), `writers` and `reason`. Writers stay single unless their write sets are disjoint and no writer's paths are read by more than `hub` (0.4) of the other writers. The constants are uncalibrated priors (`"calibrated": false`); override them in the input. Confirm the active client's native capacity before claiming a task. Execute eligible work in sequence when workers are unavailable. A task brief includes its criterion IDs, relevant sources, effective permissions, a stop condition and expected output. Load [client profiles](clients.md) before dispatch.

## Read-only example

```sh
"$HC" --json plan <<'JSON'
{
  "goal": "Determine whether a local migration can be rolled back.",
  "client": "codex",
  "requirements": [{"id": "R1", "text": "Existing records survive rollback."}],
  "criteria": [{"id": "C1", "requirement": "R1", "text": "Cite a checked rollback path and record its result."}],
  "tasks": [{"id": "T1", "role": "qa", "brief": "Review the rollback procedure and existing test results.", "criteria": ["C1"], "depends_on": []}],
  "limits": {"concurrency": 2, "dispatches": 4, "seconds": 900, "tokens": 400000, "usd": 5}
}
JSON
```

Set `ID` to the returned execution ID. Use `"client": "claude"` in Claude Code.

```sh
"$HC" --json run "$ID"
"$HC" --json status "$ID"
"$HC" --json resume "$ID"
```

Dispatch the returned brief through the native client. For a read-only run, reject any unexpected mutation and record whether the host enforces read-only access. Worker output is evidence. The coordinator checks reports against the source and accepts or rejects them.

### Record and verify the review

Record a `started` report with `native_id` as soon as the host returns an identifier. Use the task and attempt from `run`. The `routing` object records `mode` as `native` or `sequential` and `isolation` as `enforced`, `instruction-only`, or `unknown`. Include requested and effective model or effort only when known. Record enforced isolation for writes. Submit the evidence, then accept the reviewed result separately.

```sh
"$HC" --json report "$ID" <<'JSON'
{"task":"T1","attempt":1,"outcome":"review","summary":"Reviewed the local rollback check.","evidence":[{"criterion":"C1","status":"passed","reference":"tests/test_rollback.py:42 and clean test run"}]}
JSON
"$HC" --json report "$ID" <<'JSON'
{"task":"T1","attempt":1,"outcome":"accepted","summary":"Coordinator reproduced the rollback check."}
JSON
"$HC" --json verify "$ID"
```

Use references from the actual run when replacing the example values. Consumers should read the versioned JSON result and exit status. The CLI uses 0 for success, 2 for invalid input or operational error, 3 for a workflow or policy block, and 4 when verification does not pass. `status` retains each attempt and shows unavailable usage as null.

Any report may carry `usage` with `input_tokens`, `output_tokens`, `cache_read_input_tokens`, `cache_creation_input_tokens`, `usd` and `quota`; send null for values the host does not expose. A later null never erases a recorded value. `status` sums known values in `usage` and per task in `usage_by_task`, and lists fields missing from any attempt under `unknown` (`usage_unknown` for the run), so a partial sum is a lower bound. The optional `tokens` and `usd` limits stop `run` with exit 3 once recorded usage reaches them; unknown usage is not counted, and the token total includes cache reads and writes.

### Attach optional Hypercompact evidence

Standard evidence references work with a standalone Hypercoop installation. When Hypercompact captures a log, a report can also include its recovery pointer:

```json
{
  "criterion": "C1",
  "status": "passed",
  "reference": "Rollback regression test, final test result",
  "hypercompact": {
    "id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    "session": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    "first": 12,
    "last": 18
  }
}
```

Use the output reference and Hypercompact session ID from the workspace where the check ran. From that workspace, the reviewer can inspect the exact inclusive line range with `hc-hooks show ID --session SESSION --agent codex --lines 12:18`, substituting `claude` when appropriate. Hypercoop stores the pointer with the attempt and snapshot. It checks that the range can still be retrieved, while the reviewer evaluates what those lines demonstrate. Original logs stay in Hypercompact.

If the tool or capture becomes unavailable, `verify` lists the pointer under `unavailable_evidence`. A passing criterion backed only by that pointer stays pending. Supply independently reviewed evidence through the usual report workflow when portability or long-term retention matters.

## Recovery and permissions

Use `resume` after interruption to reconcile the recorded attempts with live native workers. Confirm the attempt's outcome before retrying. Ask the client to stop tasks after `cancel` and submit confirmation for each stopped attempt. A timed-out worker still occupies its slot until termination is confirmed. Share summaries and evidence references without including raw transcripts, personal data, or credentials.

For authorized implementation, preserve the user's checkout and use isolated Git worktrees with explicit path scopes. Keep integrations local. Validate compatibility and the final integrated revision, including maintenance and recovery steps. The host applies effective sandbox permissions. Approval to publish or deploy is a separate decision.

### Update requirements

Use `revise ID` with the full revised plan after resolving active attempts. Continue on the replacement ID. Unchanged accepted read-only work may carry over when its evidence and dependencies still match. Earlier decisions remain available on the superseded run. Use `retry ID TASK` for a task already confirmed failed or blocked.

### Deliver an authorized change

1. Use `"mode": "write"` and `"authorization": {"approved": true, "isolation": "confirmed", "by": "...", "reference": "..."}` after user approval and verification of the host sandbox.
2. Use the committed HEAD as the implementation base. Existing local edits are preserved in the original checkout and excluded from the integration. Give each implementer a `paths` list of authorized repository-relative paths. Add `"integrated": true` to the verification tasks and make their criteria cover the write plan. Keep verification dependent on relevant implementation tasks and assign shared contracts to one implementer when feasible.
3. Claim the implementation task, then use `worktree ID TASK`. Have the native worker work and commit only in the returned worktree. Include its full commit hash as `commit` in the review report. Review the diff and accept the task.
4. Run `integrate ID` after accepting all implementers. It merges the accepted commits three-way with `git merge-tree` (Git 2.40+), so nearby edits in one file combine. On conflict it changes no checkout or run state, exits 3 and lists `conflicts` as `task`, `commit` and `paths`. Use the returned path and commit for integration QA. Resolve a conflict through a revised plan and re-run the affected work.
5. Claim the integrated QA tasks, run their checks on the returned integration checkout, and submit their reviews. Run `verify ID` and hand over the integration revision, check results and commands, maintenance owner, and recovery instructions.

## Compliance evidence

Use verified official sources for compliance profiles. In the plan, use `context` fields `jurisdiction`, `sector`, `data`, `third_parties`, and `owner` when controls apply. Each `controls` entry specifies `id`, official HTTPS `source`, `version`, accountable `owner`, `review_date`, and linked `criteria`.

After checks, obtain the control's current `basis` from `verify ID`. Record the accountable review with `control ID CONTROL`. Its JSON body takes `disposition` (`approved`, `pending`, `failed`, or `exception`), `reviewer`, `rationale`, `date` in YYYY-MM-DD format, and `basis`. Include an `authorization` reference for an approved exception. Approval requires passing evidence and is invalidated when its basis changes. Failed acceptance criteria still block delivery.

Resolve legal applicability and certification through the designated authority. Keep pending obligations visible in the run.


## State and retention

Run state lives under `$XDG_STATE_HOME/hypercoop` or `~/.local/state/hypercoop` with private permissions. Each canonical project path has its own directory. Keep a committed Git baseline for evidence. Snapshot checks cover tracked and non-ignored files. Where a test depends on ignored configuration or external inputs, record those inputs separately without including secrets.

Hypercoop retains history and worktrees after uninstall or a failed run. Apply the project's retention policy to the project-specific state. Preserve required evidence and retire linked worktrees through Git before removing their directories. Keep state out of source control and control access to backups.
