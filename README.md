![Hypercoop with a violet branching mark on a dark grid](docs/assets/hypercoop-branches.png)

**Hypercoop** is a contract-driven workflow engine, adaptive DAG dispatcher, and MCP server written in Rust. Paired with **Hypercompact (`hypercomp`)** as Layer 0 reversible compaction and evidence folding, it lets coding agents (`claude`, `codex`, and `agy`) run structured discovery, blind A/B technical evaluation, isolated parallel execution, clean-context QA, and gated Git integration.

[Install and setup](#install-and-launch) · [3-Phase workflow](#example) · [Client alignment](#client-setup) · [Documentation](#documentation)

<h2 id="install-and-launch"><img alt="Install and launch" src="docs/assets/headings/h2-install-and-launch.svg" height="44"></h2>

Install the latest release (Linux / macOS, checksum-verified; installs to `~/.local/bin`):

```sh
curl -fsSL https://raw.githubusercontent.com/Helix128/hypercoop/main/scripts/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/Helix128/hypercoop/main/scripts/install.ps1 | iex
```

Set `HYPERCOOP_VERSION` to pin a tag and `HYPERCOOP_INSTALL_DIR` to change the destination. Optionally install [Hypercompact](https://github.com/Helix128/hypercompact) (`hypercomp`) as Layer 0 token compaction and recoverable evidence:

```sh
curl -fsSL https://raw.githubusercontent.com/Helix128/hypercompact/main/scripts/install-release.sh | sh && hypercomp install
```

Or build from source (Rust 2024 edition): `cargo install --path . --locked`.

Initialize a project and register the `hypercoop` MCP server for your coding agent:

```sh
# Emit non-destructive rules, skills, agent profiles, and starter contracts
hypercoop init --target all

# Register MCP servers and subagent limits (preserving existing Hypercompact configs/hooks)
hypercoop setup --target codex --local
hypercoop setup --target claude --local
hypercoop setup --target agy --global

# Verify installation, MCP registration, contracts, and advisory Layer 0 status
hypercoop doctor --target all
```

`hypercoop init` uses non-destructive progressive disclosure for `AGENTS.md` and `CLAUDE.md` via `<!-- BEGIN hypercoop --> ... <!-- END hypercoop -->` markers: pre-existing user instructions are preserved verbatim, while full workflow rules live in `.agents/rules/workflow.md` (`codex`, `agy`) and `.claude/rules/workflow.md` (`claude`).

<h2 id="example"><img alt="Example" src="docs/assets/headings/h2-example.svg" height="44"></h2>

<h3 id="how-it-works"><img alt="How it works" src="docs/assets/headings/h3-how-it-works.svg" height="32"></h3>

1. **Phase 1 — Conversational Discovery & Optional Blind A/B Evaluation**
   - `discovery` interviews the user in 3–4 focused rounds targeting ambiguities, constraints, and edge cases, producing lean `docs/PRD.md` (`AC-XXX`), `docs/ARCHITECTURE.md` (concrete interfaces/boundaries), and `docs/TASKS.md` (DAG with `depends:`, `files:`, and optional `class: impl|research`).
   - For complex or ambiguous technical decisions, `hypercoop ab-eval --save` (MCP: `evaluate_ab`) evaluates two isolated positions in both presentation orders `(A, B)` and `(B, A)`, forcing order disagreements or material errors to `tie`, and persists the decision record under `.hypercoop/decisions/<ID>.json`.
   - `architect` (read-only) reviews contract consistency and DAG wave decomposition; `hypercoop validate` / `validate_specs` checks structure and approval (`auto` mode proceeds on valid contracts; `strict` mode requires human `hypercoop approve`).

2. **Phase 2 — Adaptive `dispatch` Gate**
   - `hypercoop dispatch` (MCP: `dispatch_plan`) and `hypercoop ready` (`get_ready_tasks`) analyze the `docs/TASKS.md` DAG and separate task classes:
     - **Implementation (`impl`)**: small, coupled, sequential, empty-`files:`, or `quota`-priority DAGs route to the **`S+V` fast path** (1 sequential worker + isolated `qa-auditor`). Disjoint-module waves with real critical-path gain route to **2–4 parallel workers** in producer-to-consumer order, each in an isolated Git worktree (`hc/tXXX`).
     - **Research / read-only (`research` / `read-only`)**: supports configurable higher concurrency (**up to 12–16 workers**, bounded by active client limits), routed to the **`cheapest_viable` model** in a **`fresh_clean` context** (`no_heavy_fork: true`), skipping Git worktrees, persisting full findings to `.hypercoop/artifacts/<TASK_ID>.md`, and returning only a compact summary + pointer. Strong models remain reserved for synthesis, verification, and failure escalation.

3. **Phase 3 — Isolated QA, `git merge-tree` Gate & Usage Tracking**
   - `hypercoop qa-packet <TASK_ID>` (MCP: `get_qa_packet`) constructs a clean-context audit packet containing only `AC-XXX` criteria, Git diff (or research artifact status), and deterministic `test_hints` — never worker owner IDs, prompts, or traces.
   - `hypercoop record-qa` (MCP: `record_qa`) records pass/fail verdicts, optional Layer 0 `hypercomp show` evidence pointers (`--hc-ref` / `evidence_refs`), and optional usage entries, escalating after `max_qa_retries` failures.
   - `hypercoop complete` (MCP: `complete_task`) acquires `.hypercoop/integration.lock`, tests mergeability in-memory with `git merge-tree --write-tree`, optionally runs the integration test gate (`--test-cmd`, `test_cmd`, or `integration_test_cmd`) inside a temporary detached `_gate_<TASK_ID>` worktree before touching `main`, merges on success, removes the worktree/branch, and checks off `[x]` in `docs/TASKS.md`. For `research` tasks, it verifies a non-empty regular `.hypercoop/artifacts/<TASK_ID>.md` file.
   - `hypercoop record-usage` / `hypercoop usage` / `hypercoop status` track per-task and run-level tokens, USD, and quota without erasing earlier non-null fields.

<h2 id="client-setup">Client Alignment & Layer 0 Coexistence</h2>

| Client | Managed Files & MCP Config | Hypercompact (`hypercomp`) Coexistence |
| --- | --- | --- |
| **Codex** | `AGENTS.md`, `.agents/rules/workflow.md`, `.agents/skills/discovery/SKILL.md`, `.codex/agents/*.toml`, `.codex/config.toml` | Preserves `# BEGIN hypercompact-skills MCP ... # END hypercompact-skills MCP` verbatim (aborts safely on malformed markers) |
| **Claude Code** | `CLAUDE.md`, `.claude/rules/workflow.md`, `.claude/skills/discovery/SKILL.md`, `.claude/agents/*.md`, `.mcp.json`, `.claude/settings.json` | Preserves `mcpServers.hypercompact-skills` and `hooks` (`PreToolUse`, `PostToolUse`, `SessionStart`) |
| **Antigravity (`agy`)** | `AGENTS.md`, `.agents/rules/workflow.md`, `.agents/skills/discovery/SKILL.md`, `.agents/agents/*/agent.md`, `~/.gemini/config/mcp_config.json` (`--global`) | Coexists with `.agents/plugins/hypercompact/` and `~/.gemini/config/plugins/hypercompact/` |


<h2 id="documentation"><img alt="Documentation" src="docs/assets/headings/h2-documentation.svg" height="44"></h2>

- [Architecture](ARCHITECTURE.md) — Rust crate boundaries, state directory, security invariants, and Layer 0 integration
- [Contributing](CONTRIBUTING.md) — Build, lint, test, and verification instructions
- [Acceptance](ACCEPTANCE.md) — Automated non-headless gate & manual live-client verification checklist (`claude`, `codex`, `agy`)
- [Agent instructions](AGENTS.md) — Repository rules for coding agents
- [Archive](docs/archive/KICKOFF.md) — Historical Python-era design notes and skill snapshot
- [License](LICENSE) — GNU General Public License v3.0
