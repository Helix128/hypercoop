# Acceptance and verification status

This page splits verification in two. The automated checks run locally and never start a real AI client. The manual checklist is for you to run, with the real clients, in a test repository.

---

## 1. Automated verification

All of these run offline against temporary directories, `$HYPERCOOP_HOME`, and local `PATH` stubs:

| Check | Command | Scope covered |
| --- | --- | --- |
| Formatting | `cargo fmt --check` | Rust formatting across `src/` and `tests/` |
| Linting | `cargo clippy --all-targets -- -D warnings` | No compiler or clippy warnings across the library, binary, and integration tests |
| Unit and integration suites | `cargo test --locked` | `lib` unit tests, `bin` unit tests (emitters, non-destructive `init`, `setup`, `doctor`, `mcp`), `dispatch`, `machine`, `worktree_gate`, and `cli` E2E tests |
| Build | `cargo build --locked` | Locked binary build (`target/debug/hypercoop`) |
| Smoke Script | `./scripts/verify.sh` | Full build, then in a temporary repo: `init`, `status`, `setup --dry-run`, `doctor`, `validate`, `ready`, `claim`, `record-qa`, `complete`, and idempotent rerun |

### What the automated checks cover

- Naming: `hypercoop` crate/binary, `serverInfo.name = "hypercoop"`, `.hypercoop/` state directory, `hc/tXXX` branches, GPL-3.0 `LICENSE`, preserved `Helix128/hypercoop` history, zero `hyperfactory` user-facing identifiers.
- Phase 1 (discovery): `PRD.md` (`AC-XXX`), `ARCHITECTURE.md`, and `TASKS.md` (`depends:`, `files:`, `class:`).
- Phase 2 (adaptive `dispatch`): `S+V` fast path (`effective_cap = 1`) for small/coupled/sequential/empty-`files:`/`quota` `impl` DAGs; `ParallelWaves` (`2..=4`, `producer_to_consumer`) for disjoint explicit-`files:` `impl` waves; `research` / `read-only` capped up to `12..=16` (bounded by `client_limit`), `cheapest_viable` model, `fresh_clean` context, `no_heavy_fork: true`, `.hypercoop/artifacts/<TASK_ID>.md`, and strong model reservation for synthesis. Plan advice (AC-035): `impl` QA `standard`, escalation `strong`, effort `medium`; `research` effort `medium` with sampled, delta QA at `cheapest_viable`. The lead chooses per spawn (AC-067), `record-qa` returns `step_up` (AC-068), and usage keeps the `reason` (AC-069).
- AC-036 to AC-042: `tests/role_briefs.rs` pins the `qa-auditor` literal-evidence, discovery grill mode (`.hypercoop/interview/<slug>.md`) and wave handoff (`.hypercoop/handoff/wave-N.md`) phrases; parser tests cover `milestone:` and `boost: N` (1..=3, impl only); `tests/dispatch.rs` asserts `boost_tasks`; `tests/graph.rs` snapshots `hypercoop graph`; `tests/dashboard_graph.rs` covers dashboard lanes, edges and null QA and usage values shown as `n/d`.
- AC-087 to AC-089: `tests/role_briefs.rs` pins the vague-word, small-change and closing-report phrases; an emitter test pins the small-change exception in the managed blocks.
- AC-081: `tests/role_briefs.rs` checks that shipped guidance and current docs do not mention the removed evaluation, and `tests/cli.rs` checks that its command fails like any unknown one.
- AC-082: `tests/session_visibility.rs` covers which tools `tools/list` shows for unlinked, linked and damaged links, the list change notification and calls to hidden tools; `tests/cli.rs` covers both help texts.
- AC-070 to AC-074: `tests/role_briefs.rs` pins the clarify-first rule, the coverage map without a question limit, the first-project questions and the area tree; an emitter test pins the one-line rule in the managed blocks; `tests/graph.rs` covers `graph --format tree`; `tests/dashboard_graph.rs` covers the Tree view.
- AC-093: `src/machine.rs` covers the registry sample, the build folder sizes and the limits; `tests/machine.rs` covers simulated machines, the claim warning and the gate that reuses the task's build; `tests/role_briefs.rs` pins the texts.
- AC-075 to AC-080: `tests/role_briefs.rs` pins the confirmation, explanations, lessons, prototype and expert-practice phrases and the rule word limits; an emitter test pins the confirmation line in the managed blocks; `tests/worktree_gate.rs` and `tests/research_guard.rs` cover `docs/LESSONS.md`; `init` tests cover the renamed `hypercoop-discovery` skill and the cleanup of the old one.
- Phase 3 (QA isolation, integration gate, usage, and config coexistence):
  - `qa-packet` / `get_qa_packet` excludes worker owner/traces/prior QA findings.
  - `complete` / `complete_task` runs `git merge-tree` + detached `_gate_<TASK_ID>` test command under `.hypercoop/integration.lock`, leaving `main` and `docs/TASKS.md` untouched on conflicts or failing `--test-cmd`.
  - After a merge conflict, `record-qa` / `record_qa` accepts a new audit and `complete` runs again; the audit packet leaves out changes that arrived from the main branch.
  - `release` / `release_task` without `--force` refuses a branch with unmerged commits before it removes anything.
  - `record-usage` / `usage` / `status` aggregate per-task and run-level tokens, USD, and quota without erasing prior non-null fields.
  - `record-qa --hc-ref` / `evidence_refs` validates and stores `HypercompactEvidenceRef` pointers (tested with local `hypercomp` stubs and when `hypercomp` is absent).
  - The managed blocks in `AGENTS.md` and `CLAUDE.md` leave user text exactly as it was across `init` and `init --force`.
  - AC-050: `init --target opencode` renders the shared root files and `.opencode/agents/<role>.md` with role permissions, writes no `.codex/` or `.claude/` file, and is idempotent. `init --global --target opencode` writes no `AGENTS.md`. `all` does not include OpenCode.
  - AC-051: `[roles.<id>.opencode]` accepts `provider/model` and renders `model#effort`. `dispatch --client opencode`, `dispatch_plan`, and `record-qa --hc-ref` accept `opencode`.
  - AC-052: `setup --target opencode` edits a commented CRLF `opencode.jsonc` without losing comments, entries, or `hypercompact-skills`. `doctor --target opencode` reports MCP, profiles, and the Hypercompact plugin.
  - AC-053: `tests/role_briefs.rs` pins the background-subagent delegation phrases in the swarm and teamwork skills and the workflow rule.
  - AC-054: `tests/install_script.rs` covers OpenCode detected (success and failure) and not detected in `scripts/install.sh`. Version is 1.1.0 in `Cargo.toml`, `Cargo.lock`, and `VERSION`.
  - `setup` / `doctor` preserve `# BEGIN/END hypercompact-skills MCP` in `.codex/config.toml`, `hooks` + `hypercompact-skills` in `.claude/settings.json` + `.mcp.json`, and `~/.gemini/config/mcp_config.json` + plugin directories for `agy`.

---

## 2. Manual live-client checklist

Real AI clients (`claude`, `codex`, `agy`, `opencode`) are never run headlessly by automated scripts or agents. When you are ready, run these interactive checks yourself in a test repository.

### Codex CLI (`codex`)
1. Install and configure Layer 0 and Hypercoop:
   - Run `hypercomp install codex` (from `hypercompact/`) and `hypercoop init --target codex && hypercoop setup --target codex --local`.
   - Confirm `hypercoop doctor --target codex` reports `complete`, `MCP: registered`, and `hypercompact (hypercomp): available`.
2. Interactive workflow in `codex`:
   - Invoke `$hypercoop-discovery` with a vague request, confirm it keeps asking until the coverage map is clear (dialog in Plan mode, numbered chat questions otherwise).
   - Confirm `architect` runs read-only without terminal commands.
   - Run an `impl` wave via `dispatch_plan` / `claim_task`, verify `hypercomp` folds noisy test output and `hypercomp show <REF_ID>` recovers it from both the worktree and main repo root after merge, and verify `qa-auditor` completes via `get_qa_packet` -> `record_qa` -> `complete_task`.

### Claude Code (`claude`)
1. Install and configure Layer 0 and Hypercoop:
   - Run `hypercomp install claude` and `hypercoop init --target claude && hypercoop setup --target claude --local`.
   - Confirm `.mcp.json` retains both `hypercompact-skills` and `hypercoop`, `.claude/settings.json` retains `PreToolUse`/`PostToolUse`/`SessionStart` hooks alongside `enabledMcpjsonServers`, and `hypercoop doctor --target claude` passes.
2. Interactive workflow in `claude`:
   - Give a vague request without naming a skill and confirm `AskUserQuestion` appears before any edit, asks again after a vague answer, and stops on "you decide the rest" with the assumptions listed.
   - Invoke `/hypercoop-discovery` and verify `PRD.md`, `ARCHITECTURE.md`, and `TASKS.md` (with mixed `class: research` and `class: impl` tasks).
   - Confirm `research` tasks dispatch to clean-context `haiku` / Explore workers writing `.hypercoop/artifacts/<TASK_ID>.md` and returning compact summaries, while `sonnet`/`opus` handles synthesis and isolated `qa-auditor` verification.
   - Confirm `PostToolUse` folding emits recoverable refs and `record_qa` attaches `evidence_refs` + `usage`.

### OpenCode (`opencode`)
1. Install and configure Layer 0 and Hypercoop:
   - Install the Hypercompact OpenCode plugin and run `hypercoop init --target opencode && hypercoop setup --target opencode`.
   - Confirm `opencode.jsonc` contains `hypercoop` next to the existing entries and `hypercoop doctor --target opencode` passes.
2. Interactive workflow in a user-started `opencode` session:
   - Invoke the `hypercoop-discovery` skill and confirm `.opencode/agents/` holds one profile per role.
   - Run a wave: confirm workers start in the background in one batch, workers cannot start subagents, and `qa-auditor` completes via `get_qa_packet` -> `record_qa` -> `complete_task`.

### Antigravity CLI (`agy`)
1. Install and configure Layer 0 and Hypercoop:
   - Run `hypercomp install agy` and `hypercoop init --target agy && hypercoop setup --target agy --global`.
   - Confirm `~/.gemini/config/mcp_config.json` contains `hypercoop`, `.agents/plugins/hypercompact/` and `~/.gemini/config/plugins/hypercompact/` remain intact, and `hypercoop doctor --target agy` passes.
2. Interactive workflow in a user-started `agy` session:
   - Invoke `/hypercoop-discovery`, inspect `.agents/rules/workflow.md` auto-loading, and verify native subagent/Swarm execution against `hypercoop` MCP tools (`dispatch_plan`, `get_ready_tasks`, `claim_task`, `get_qa_packet`, `record_qa`, `record_usage`, `complete_task`).
