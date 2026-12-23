# Architecture

Hypercoop is a single Rust binary and library (`hypercoop`, Rust 2024 edition). It owns the durable workflow state and does the contract validation, adaptive DAG dispatch, isolated QA packets, `git merge-tree` integration gating, and per-task usage accounting. It also serves MCP over stdio with JSON-RPC 2.0 (`hypercoop mcp`, `serverInfo.name = "hypercoop"`). [Team sessions](https://helix128.github.io/hyperai/docs/coop/sessions/) are an optional part of the same binary.

The AI clients (Codex, Claude Code, Antigravity (`agy`), and OpenCode) own the interactive conversation, their native subagents, and sandbox and permission enforcement. Hypercoop does not replace any of that. Underneath, Hypercompact (`hypercomp`, written in Go) runs as Layer 0. It folds noisy command and test output and exposes the original as recoverable evidence (`hypercomp show <REF_ID> --dir <ROOT>`), including across Git worktrees.

---

## Crate and module layout

### Library (`src/lib.rs`)

- `contracts.rs` validates `docs/PRD.md`, `docs/ARCHITECTURE.md`, and `docs/TASKS.md`. It checks H2 ordering, ignores code fences and comments, requires every `AC-XXX` to be covered, requires `depends:` to be acyclic, and provides `resolve_criteria`. The contract SHA-256 hash ignores eligible `- [ ]` / `- [x]` checkboxes in `docs/TASKS.md`, so ticking a task does not invalidate an approval.
- `specs.rs` parses the tasks in `docs/TASKS.md`: `TXXX`, `depends:`, `accepts:`, and optional `files:` and `class: impl|research|read-only` in either order. It also holds the pure path-prefix check `files_overlap`, class-aware conflict detection (`tasks_conflict_for_class`), topological wave decomposition (`compute_waves`), and `critical_path_len`.
- `config.rs` loads and validates `.hypercoop/config.toml`. The fields are `schema_version = 1`, `mode`, `max_parallel`, `max_qa_retries`, `worktree_dir`, `impl_max_parallel` (`1..=4`), `research_max_parallel` (`1..=16`), `dispatch_priority` (`balanced|time|quota`), an optional `client_concurrency_limit`, and an optional `integration_test_cmd`. Unknown fields are rejected (`#[serde(deny_unknown_fields)]`), and so are symlinks.
- `dispatch.rs` is the Phase 2 adaptive DAG gate (`dispatch_plan`, `analyze_dag`). For `Impl` tasks it chooses between the `S+V` sequential fast path and `ParallelWaves`, capped at `2..=4` workers in `producer_to_consumer` order, and fewer when the machine takes fewer (`impl_max_parallel` defaults to 3). It treats `Impl` tasks with empty `files:` and dependency hubs above 40% conservatively. For `Research` tasks the cap is `1..=16`, bounded by `client_concurrency_limit` and by `quota` priority. They use the `cheapest_viable` model and a `fresh_clean` context with `no_heavy_fork: true`, and their output contract is `.hypercoop/artifacts/<TASK_ID>.md`. The strong tier is reserved for synthesis. The plan's `delegation` block lists the reasons for going one step above a starting point, and `record_qa` in `state.rs` computes `step_up` from the failure count.
- `machine.rs` measures available memory, free disk (under WSL also the Windows drive that holds the virtual disk) and the Git-ignored build and dependency folders, each optional. `analyze_dag` stays pure and receives the result through `DispatchOptions`; `dispatch`, `ready`, `claim` and `complete` measure, `status` does not.
- `state.rs` implements the task lifecycle: `ready_overview`, `claim_task`, `qa_packet`, `record_qa_with_evidence`, `complete_task_with_gate`, and `release_task`. It enforces per-task lock files (`.hypercoop/tasks/<TASK_ID>.lock`) and validates `HypercompactEvidenceRef` (`parse_hc_ref_spec`, `validate_hc_ref`, and an optional `verify_hc_ref`). It strips worker traces and owners from `QaAuditPacket`. For `Research` tasks it skips worktrees and merges and requires a non-empty regular `.hypercoop/artifacts/<TASK_ID>.md`. It enforces `QaPassed` before a task can complete.
- `worktree.rs` manages the isolated task worktrees (`.hypercoop/worktrees/<TASK_ID>` on branch `hc/<task_id>`) and the entries in `<git-common-dir>/info/exclude`. It takes the repo-level `.hypercoop/integration.lock` and detects conflicts with `git -c merge.renames=false merge-tree --write-tree --name-only -z --no-messages`. It runs the integration tests in a detached `_gate_<TASK_ID>` worktree before updating `main`, moving the task's Cargo `target` there when that is safe so external dependencies are not compiled again, then does a `merge --no-ff` and cleans up.
- `usage.rs` keeps the per-task and run-level usage and cost ledger (`.hypercoop/usage/<TASK_ID>.json`), protected by `.hypercoop/usage/<TASK_ID>.lock`. Updates keep previously recorded non-null fields, missing fields are tracked in `unknown`, and negative or non-finite numbers are rejected.
- `blueprints.rs` embeds and validates the `blueprints/` templates for rules, skills, agents, and starter contract documents.

### Binary (`src/main.rs`)

- `init.rs` and `emitters/{mod,codex,claude,agy,opencode}.rs` write the managed block in `AGENTS.md` and `CLAUDE.md` between `<!-- BEGIN hypercoop --> ... <!-- END hypercoop -->` and leave the rest of those files alone. The full workflow rules go to `.agents/rules/workflow.md` and `.claude/rules/workflow.md`, together with native agent profiles and skills. With `--global`, `init` writes the same rules, skills and profiles under the home directory (`~/.claude/CLAUDE.md`, `~/.codex/AGENTS.md`, `~/.agents/skills`) and skips the contracts and project config; `setup --global` registers the MCP server per client, and `~/.claude.json` is the user-scope file for Claude Code.
- `setup.rs` and `doctor.rs` configure each client's MCP server and subagent limits (`codex`, `claude`, `agy`, `opencode`) while preserving Hypercompact blocks, hooks, and plugins. `hypercoop doctor` is read-only and reports on the environment, with advisory detection of `hypercomp`.
- `mcp.rs` is the stdio JSON-RPC 2.0 MCP server (protocol version `2025-11-25`). It always lists `validate_specs`, `get_next_task`, `get_ready_tasks`, `claim_task`, `record_qa`, `complete_task`, `release_task`, `dispatch_plan`, `get_qa_packet`, `record_usage`, `open_dashboard`, and `session_connect`. It adds `session_create`, `session_join`, `session_plan`, and `session_progress` once it has seen a project linked to a team session, in its working directory or in the `root` of a tool call, and then sends `notifications/tools/list_changed`. Hidden tools still work when called by name.
- `approval.rs`, `status.rs`, and `optimize.rs` handle contract validation and approval, workspace and usage status reporting, and advisory optimization (CoW filesystem, shared cache, prunable worktrees).

---

## State layout and Git exclusion

```text
.hypercoop/
├── config.toml          # Trackable workflow & adaptive dispatch config
├── approval.toml        # Trackable human approval record (strict mode)
├── tasks/<TASK_ID>.json # Git-excluded per-task state & QA reports
├── worktrees/<TASK_ID>/ # Git-excluded isolated impl worktrees (hc/<task_id>)
├── artifacts/<TASK_ID>.md # Git-excluded research worker findings
├── decisions/          # Git-excluded records saved by earlier versions
├── usage/<TASK_ID>.json # Git-excluded per-task token/USD/quota ledgers
└── integration.lock     # Git-excluded RAII lock serializing merge-tree gate
```

`worktree::ensure_git_exclude` adds `.hypercoop/worktrees/`, `.hypercoop/tasks/`, `.hypercoop/artifacts/`, `.hypercoop/decisions/`, and `.hypercoop/usage/` to `<git-common-dir>/info/exclude`. It does not touch `.gitignore`.

---

## Team session internals

- Loopback autostart: every loopback `serve` writes its listen address, database path and admin token file path (never the token) to `<config>/hypercoop/local-server.json` (mode 600). When a linked loopback server does not answer `/api/health`, Hypercoop starts it from that record only if the ports match, and waits at most 5 seconds. There is no autostart on Windows.
- `session open` never prints the ticket, URL fragment or credential. It exits non-zero when no dashboard opened and reports `dashboard_opened`, with `reason` `not_linked` or `server_unreachable` when known. The browser launchers tried are `wslview`, `explorer.exe` (WSL only), `xdg-open` and `open`, or only `HYPERCOOP_BROWSER`, 3 seconds each.
- Each credential keeps at most 4 live event streams; a new one closes the oldest. The server keeps the last 50 plan revisions.
- Admin access: the admin secret is read only from a private file and traded for a 60-second single-use ticket carried in the URL fragment. The cookie is `HttpOnly`, `Secure`, `SameSite=Strict`, limited to the admin path and lasts at most 1 hour. Delete also needs a per-login CSRF token held in page memory, a matching `Origin`, a JSON request and the typed session name. Admin responses carry no member secrets and use `Cache-Control: no-store`.
- Windows ACL checks run by path right after the file is opened, so a small swap window remains if another account can write to the parent directory.
- `dispatch --json` lists boosted tasks in `boost_tasks`, and `configured_role_selection` in `dispatch_plan` reflects configuration only.

---

## Trust and isolation boundaries

Planning is read-only and QA is isolated. The `architect` agent has read-only access and no terminal execution. The `qa-auditor` receives only a `QaAuditPacket` (`AC-XXX` text, the diff or artifact, and test hints) and never sees worker transcripts or owner identifiers.

Hypercoop never starts an AI client. It does not spawn `claude`, `codex`, `agy`, `opencode`, or any other external LLM binary.

Writes are atomic and symlinks are rejected. Every write of state, config, approval, usage, and client config checks the parent directories for symlinks and goes through `tempfile::NamedTempFile`.

Integration is guarded. Before touching `main`, `merge_task_branch_gated` checks that the worktree is clean, that `main` is clean (excluding `docs/TASKS.md` when the merged branch does not modify it), that `MERGE_HEAD` is absent, and that `git merge-tree` reports no conflict. It then runs the optional detached `_gate_<TASK_ID>` tests.

---

## Commands and MCP tools by phase

The CLI command and the MCP tool behind each workflow step, for reference when reading the README walkthrough.

| Step | CLI | MCP tool |
| --- | --- | --- |
| Contract validation | `hypercoop validate` | `validate_specs` |
| Human approval (`strict` mode) | `hypercoop approve` | none |
| Dispatch plan | `hypercoop dispatch` | `dispatch_plan` |
| Ready tasks | `hypercoop ready` | `get_ready_tasks` |
| QA packet | `hypercoop qa-packet <TASK_ID>` | `get_qa_packet` |
| Record QA verdict | `hypercoop record-qa` (`--hc-ref`) | `record_qa` (`evidence_refs`) |
| Gated merge | `hypercoop complete` (`--test-cmd`) | `complete_task` (`test_cmd`) |
| Usage | `hypercoop record-usage`, `usage`, `status` | `record_usage` |
