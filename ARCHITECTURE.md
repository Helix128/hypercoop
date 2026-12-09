# Architecture

Hypercoop is a single Rust binary and library (`hypercoop`, Rust 2024 edition) that owns durable workflow state, contract validation, adaptive DAG dispatch, blind A/B evaluation, isolated QA packets, `git merge-tree` integration gating, per-task usage accounting, and a stdio JSON-RPC 2.0 MCP server (`hypercoop mcp`, `serverInfo.name = "hypercoop"`).

AI clients (**Codex**, **Claude Code**, and **Antigravity (`agy`)**) own the interactive conversation, native subagents, and sandbox/permission enforcement. **Hypercompact (`hypercomp`, Go)** runs underneath as Layer 0 to fold noisy command/test output and expose recoverable evidence (`hypercomp show <REF_ID> --dir <ROOT>`), including across Git worktrees.

---

## Crate & Module Layout

### Library (`src/lib.rs`)

- **`contracts.rs`**: Validates `docs/PRD.md`, `docs/ARCHITECTURE.md`, and `docs/TASKS.md` (H2 ordering, code-fence/comment ignoring, `AC-XXX` coverage, acyclic `depends:`, `resolve_criteria`, and deterministic contract SHA-256 hashes ignoring eligible `- [ ]` / `- [x]` checkboxes in `docs/TASKS.md`).
- **`specs.rs`**: Parses `docs/TASKS.md` tasks (`TXXX`, `depends:`, `accepts:`, optional `files:` and `class: impl|research|read-only` in either order), provides pure path-prefix `files_overlap`, class-aware conflict detection (`tasks_conflict_for_class`), topological wave decomposition (`compute_waves`), and `critical_path_len`.
- **`config.rs`**: Loads and validates `.hypercoop/config.toml` (`schema_version = 1`, `mode`, `max_parallel`, `max_qa_retries`, `worktree_dir`, `impl_max_parallel` `1..=4`, `research_max_parallel` `1..=16`, `dispatch_priority` `balanced|time|quota`, optional `client_concurrency_limit`, optional `integration_test_cmd`) with `#[serde(deny_unknown_fields)]` and symlink rejection.
- **`ab_eval.rs`**: Phase 1 blind two-order A/B decision engine (`AbEvalRequest` -> `AbEvalOutcome`). Requires `isolated: true` on both candidate positions, distinct summaries, and judgments in both `(A, B)` and `(B, A)` orders; resolves order disagreement, ties, or material errors on the winning candidate to `tie`; persists atomically to `.hypercoop/decisions/<ID>.json`.
- **`dispatch.rs`**: Phase 2 adaptive DAG gate (`dispatch_plan`, `analyze_dag`). Separates `Impl` (`S+V` sequential fast path vs `ParallelWaves` capped at `2..=4` in `producer_to_consumer` order, treating empty-`files:` `Impl` tasks and >40% dependency hubs conservatively) from `Research` (`1..=16` cap bounded by `client_concurrency_limit` and `quota` priority, `cheapest_viable` model, `fresh_clean` context, `no_heavy_fork: true`, `.hypercoop/artifacts/<TASK_ID>.md` output contract, reserving strong models for synthesis, verification, and failure escalation).
- **`state.rs`**: Task lifecycle (`ready_overview`, `claim_task`, `qa_packet`, `record_qa_with_evidence`, `complete_task_with_gate`, `release_task`). Enforces per-task lock files (`.hypercoop/tasks/<TASK_ID>.lock`), validates `HypercompactEvidenceRef` (`parse_hc_ref_spec`, `validate_hc_ref`, optional `verify_hc_ref`), strips worker traces/owners from `QaAuditPacket`, skips worktrees/merges for `Research` tasks while requiring non-empty regular `.hypercoop/artifacts/<TASK_ID>.md`, and enforces `QaPassed` before completion.
- **`worktree.rs`**: Manages isolated task worktrees (`.hypercoop/worktrees/<TASK_ID>` on branch `hc/<task_id>`), `<git-common-dir>/info/exclude` entries, repo-level `.hypercoop/integration.lock`, `git -c merge.renames=false merge-tree --write-tree --name-only -z --no-messages` conflict detection, detached `_gate_<TASK_ID>` integration test execution before updating `main`, and safe `merge --no-ff` + cleanup.
- **`usage.rs`**: Per-task and run-level usage/cost ledger (`.hypercoop/usage/<TASK_ID>.json`) protected by `.hypercoop/usage/<TASK_ID>.lock`, preserving previously recorded non-null fields across updates, tracking missing fields in `unknown`, and rejecting negative/non-finite numbers.
- **`blueprints.rs`**: Embeds and validates `blueprints/` templates for rules, skills, agents, and starter contract docs.

### Binary (`src/main.rs`)

- **`init.rs` & `emitters/{mod,codex,claude,agy}.rs`**: Non-destructive progressive disclosure for `AGENTS.md` / `CLAUDE.md` via `<!-- BEGIN hypercoop --> ... <!-- END hypercoop -->`, emitting full workflow rules into `.agents/rules/workflow.md` and `.claude/rules/workflow.md`, plus native agent profiles and skills.
- **`setup.rs` & `doctor.rs`**: Client MCP and subagent limit configuration (`codex`, `claude`, `agy`), preserving Hypercompact blocks/hooks/plugins, and read-only environment diagnostics (`hypercoop doctor`) with advisory `hypercomp` detection.
- **`mcp.rs`**: Stdio JSON-RPC 2.0 MCP server (`2025-11-25`) exposing 11 tools: `validate_specs`, `get_next_task`, `get_ready_tasks`, `claim_task`, `record_qa`, `complete_task`, `release_task`, `dispatch_plan`, `evaluate_ab`, `get_qa_packet`, `record_usage`.
- **`approval.rs`, `status.rs`, `optimize.rs`**: Contract validation/approval, workspace + usage status reporting, and advisory CoW filesystem / shared cache / prunable worktree optimization.

---

## State Layout & Git Exclusion

```text
.hypercoop/
├── config.toml          # Trackable workflow & adaptive dispatch config
├── approval.toml        # Trackable human approval record (strict mode)
├── tasks/<TASK_ID>.json # Git-excluded per-task state & QA reports
├── worktrees/<TASK_ID>/ # Git-excluded isolated impl worktrees (hc/<task_id>)
├── artifacts/<TASK_ID>.md # Git-excluded research worker findings
├── decisions/<ID>.json  # Git-excluded frozen blind A/B decision records
├── usage/<TASK_ID>.json # Git-excluded per-task token/USD/quota ledgers
└── integration.lock     # Git-excluded RAII lock serializing merge-tree gate
```

`worktree::ensure_git_exclude` adds `.hypercoop/worktrees/`, `.hypercoop/tasks/`, `.hypercoop/artifacts/`, `.hypercoop/decisions/`, and `.hypercoop/usage/` to `<git-common-dir>/info/exclude` without touching `.gitignore`.

---

## Trust & Isolation Boundaries

- **Read-only planning & isolated QA**: `architect` has read-only access (no terminal execution). `qa-auditor` receives only `QaAuditPacket` (`AC-XXX` text, diff/artifact, test hints) and never worker transcripts or owner identifiers.
- **No headless AI client invocation**: `hypercoop` never spawns `claude`, `codex`, `agy`, or any external LLM binary.
- **Atomic writes & symlink rejection**: All state, config, approval, usage, decision, and client config writes validate parent directories against symlinks and persist via `tempfile::NamedTempFile`.
- **Integration safety**: `merge_task_branch_gated` checks worktree cleanliness, `main` cleanliness (excluding `docs/TASKS.md` when the merged branch does not modify it), `MERGE_HEAD` absence, `git merge-tree`, and optional detached `_gate_<TASK_ID>` tests before touching `main`.
