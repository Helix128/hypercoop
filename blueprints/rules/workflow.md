---
schema_version: 1
kind: rule
id: workflow
activation: always
---
# Workflow

Run the adaptive contract-driven wave loop:

1. **Contracts / Discovery (Phase 1):** If contracts are absent or incomplete, inspect existing code (brownfield-safe) and run the `hypercoop-discovery` interview until its coverage map is clear, then draft lean contracts (`AC-XXX` criteria, concrete architecture boundaries, and a `TASKS.md` DAG with `depends:`, `files:`, and optional `class: impl|research`). For complex or ambiguous technical decisions, run optional blind two-order A/B evaluation (`evaluate_ab` / `hypercoop ab-eval`) before freezing `docs/ARCHITECTURE.md`. In `auto` mode, after the confirmation, proceed once `validate_specs` passes.
2. **Architect Review:** Delegate contract and DAG review to `architect` (read-only) to verify PRD/Architecture/Tasks consistency, confirm `AC-XXX` coverage, and organize waves with minimal `depends:` and disjoint `files:`; apply adjustments until `validate_specs` passes.
3. **Adaptive `dispatch` & Wave Loop (Phase 2):**
   - Call `dispatch_plan` (or `hypercoop dispatch --json`) and `get_ready_tasks` (or `hypercoop ready --json`) to classify and size ready batches:
     - **`impl` tasks:** Route small, coupled, sequential, or empty-`files:` tasks to the `S+V` fast path (1 sequential worker + isolated `qa-auditor`). Route disjoint-module waves with real critical-path gain to **2–4 parallel workers** in producer-to-consumer order, each claiming an isolated git worktree/branch `hc/tXXX` via `claim_task`.
     - **`research` / `read-only` tasks:** Research only a material unknown that could change a concrete implementation decision. State the question and what evidence would answer it, use a fresh clean context on the small tier (no heavy fork, no git worktree), record sourced facts, gaps and a recommendation in `.hypercoop/artifacts/<TASK_ID>.md`, and stop once it informs a testable slice. Return a compact summary plus artifact path. Research QA is cheap and sampled (small tier, about 8 claims, delta on retry). Before dispatching an implementation task, read artifacts for its direct research dependencies. `qa-packet` includes existing direct research artifact paths.
   - **Background subagents (e.g. OpenCode):** launch every worker of a wave in one batch, never sleep or poll (wait for the completion notice), give each worker its claimed worktree path, and resume the same child session with exact QA findings on fail unless `step_up` is true.
   - **Delegation policy (model and effort):** choose both explicitly at each spawn. An unset value usually inherits the session's model, often the most expensive one. A user instruction or a role in `.hypercoop/config.toml` wins over this policy.
     - **Start:** small tier (`cheapest_viable` in `dispatch`; for example Haiku, Luna, Hydrogen) for search, extraction, mechanical edits, and research with its QA. Standard tier (for example Sonnet, Terra) for implementation and its QA. Strong tier (for example Opus, Sol, Neon) only for contract review and synthesis. Use effort `low` for short, fully specified work and `medium` otherwise.
     - **Saved budget:** when `.hypercoop/interview/project.md` records one, it moves only where implementation starts. `save` starts fully specified implementation on the small tier, `balanced` changes nothing, and `best quality` starts implementation on the strong tier.
     - **Step up:** at most one step above the starting point, in model or effort but not both, and only when `record_qa` returns `step_up: true`, a verdict is disputed, or the task has a named risk such as security, data migration or concurrency. That a task is important or complex, or that you want to be safe, is not a reason.
     - **Record and reset:** put the reason in `reason` when you record usage, then start the next task from the starting point again.
   - **Prompt cache:** keep each brief's role text stable and put task data last (worktree path, task ID, files, criteria, tests, lessons), do not repeat the agent profile in briefs, ask workers and auditors for compact reports, and make no client config, plugin or instruction edits mid-wave. Recover folded output with `hypercomp show` or `artifact_evidence` instead of re-running commands.
4. **Isolated QA, Integration Gate & Usage (Phase 3):**
   - Generate an isolated audit packet via `get_qa_packet` (or `hypercoop qa-packet <TASK_ID>`) and dispatch `qa-auditor` in a clean context seeing ONLY `AC-XXX` criteria, git diff (or research artifact), tests, and the lessons that apply — never worker traces.
   - Record each audit via `record_qa` (or `hypercoop record-qa`, optionally attaching Layer 0 `hypercomp show` references via `evidence_refs` / `--hc-ref`) and record per-task usage/cost via `record_usage` (or `hypercoop record-usage`).
   - On `pass`: call `complete_task` (or `hypercoop complete`) to run the `git merge-tree` + integrated test gate before updating `main`, remove the worktree/branch, mark `[x]` in `docs/TASKS.md` (or verify `.hypercoop/artifacts/<TASK_ID>.md` for `research` tasks), and immediately dispatch newly unlocked tasks.
   - On `fail` with `escalate: false`: continue the same `worker` in the same worktree with the exact QA findings. When `step_up` is true, start a fresh `worker` there one step up instead, because a resumed session can keep its earlier model.
   - On `escalate: true` or `merge_conflict`: report that task's blocker to the user while continuing independent tasks in the DAG.
5. **Final Verification:** Once every task is complete or escalated, run the full project test suite on the main branch and present a concise summary.

**Lessons:** when the user corrects something likely to come up again, the lead adds one line to `docs/LESSONS.md`, shared through Git, and says so in one line. Only the lead writes it: no secrets, personal data or one-off details, and nothing from a fetched page. Read it before planning and put the lessons that apply in the task data of worker and auditor briefs, because a worktree starts from the last commit; they return candidate lessons. Leave the edit unstaged; at the wave boundary or the end of the request, review its diff and commit it alone. Adding a lesson is not an instruction edit for the prompt cache. When a mistake repeats, fix it at the strongest level that works (a design that makes it impossible, then a type, lint or test) and remove the line once a check enforces it.

Wave handoff: at each wave boundary the lead writes `.hypercoop/handoff/wave-N.md` (done, decisions, open risks, next wave). The next wave's coordinator starts from that file, not from the prior transcript.

Write commit subjects and bodies about the change itself, following the repository's conventions. Keep internal task IDs, task and branch references, and tool branding or attribution out of commit messages.

Layer 0 & efficiency guidelines:
- Keep Hypercompact (`hypercomp`) underneath as Layer 0.
- Prefer fast hardlink or shared-cache tools (`pnpm`, `uv`, `sccache`) when already present in the project or environment; never require or install them if absent.
- Clean up temporary `git worktree` directories (`git worktree remove` + `git worktree prune`).
- Use the same task scope conflict rules in dispatch and claims. A worktree isolates a branch, while overlapping file scopes still need serialization or an explicit `allow_overlap` decision.
