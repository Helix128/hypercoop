![Hypercoop with a violet branching mark on a dark grid](docs/assets/hypercoop-branches.png)

Coding agents are good at the next edit and bad at running a project. Ask one to build a feature and it will start coding on a half-understood request, let parallel workers overwrite each other's files, grade its own work with the context that produced it, and merge whatever is on the branch. When the session ends, the plan and the decisions go with it.

**Hypercoop** is a workflow engine and MCP server written in Rust that puts those steps under explicit contracts. It works with `claude`, `codex`, and `agy`. You and the agent first agree on written requirements and a task graph. Hypercoop then decides how many workers can safely run in parallel, gives each one its own Git worktree, hands a reviewer a packet with only the acceptance criteria and the diff, and merges only when the result passes. All state lives in files inside the repository.

Hypercoop never launches an AI client itself. The client keeps the conversation, its own subagents, and its permission model, and calls Hypercoop through MCP or the CLI. It pairs with [Hypercompact](https://github.com/Helix128/hypercompact) (`hypercomp`), which folds noisy command and test output underneath and keeps the original recoverable. Hypercompact is optional.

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
# Emit rules, skills, agent profiles, and starter contracts
hypercoop init --target all

# Register MCP servers and subagent limits (preserving existing Hypercompact configs/hooks)
hypercoop setup --target codex --local
hypercoop setup --target claude --local
hypercoop setup --target agy --global

# Verify installation, MCP registration, contracts, and advisory Layer 0 status
hypercoop doctor --target all
```

`hypercoop init` only adds a short block to `AGENTS.md` and `CLAUDE.md`, between `<!-- BEGIN hypercoop --> ... <!-- END hypercoop -->` markers. Anything you already wrote there is left as it was, and the full workflow rules go in `.agents/rules/workflow.md` (`codex`, `agy`) and `.claude/rules/workflow.md` (`claude`).

<h2 id="example"><img alt="Example" src="docs/assets/headings/h2-example.svg" height="44"></h2>

<h3 id="how-it-works"><img alt="How it works" src="docs/assets/headings/h3-how-it-works.svg" height="32"></h3>

Say you ask the agent for a new feature. The work goes through three phases. This is the short version; [ARCHITECTURE.md](ARCHITECTURE.md) has the module-level detail.

**Phase 1: discovery and optional blind A/B evaluation.** The `discovery` skill interviews you in 3-4 focused rounds about ambiguities, constraints, and edge cases. It writes three short documents: `docs/PRD.md` with numbered acceptance criteria (`AC-XXX`), `docs/ARCHITECTURE.md` with concrete interfaces and boundaries, and `docs/TASKS.md`, a task graph where each task lists `depends:`, `files:`, and optionally `class: impl|research`.

If a decision is hard or contested, `hypercoop ab-eval --save` (MCP: `evaluate_ab`) judges two isolated positions in both presentation orders, `(A, B)` and `(B, A)`. If the verdict changes with the order, or a material error shows up, the result is forced to `tie`. The record is saved to `.hypercoop/decisions/<ID>.json`.

The read-only `architect` agent then reviews the contracts and the decomposition of the graph into waves, and `hypercoop validate` (MCP: `validate_specs`) checks structure and approval. In `auto` mode a valid set of contracts goes ahead; in `strict` mode a human has to run `hypercoop approve` first.

**Phase 2: the adaptive `dispatch` gate.** `hypercoop dispatch` (MCP: `dispatch_plan`) and `hypercoop ready` (MCP: `get_ready_tasks`) read the graph in `docs/TASKS.md` and sort tasks by class.

- Implementation tasks (`impl`) take the `S+V` fast path when the graph is small, tightly coupled, sequential, has empty `files:`, or uses `quota` priority: one sequential worker, then an isolated `qa-auditor`. When disjoint modules give a real critical-path gain, they run as 2-4 parallel workers in producer-to-consumer order, each in its own Git worktree (`hc/tXXX`).
- Research and read-only tasks (`research` / `read-only`) can run with much higher concurrency, up to 12-16 workers and never above what the client allows. They use the `cheapest_viable` model in a `fresh_clean` context (`no_heavy_fork: true`) and skip Git worktrees. Each writes its full findings to `.hypercoop/artifacts/<TASK_ID>.md` and returns only a short summary and a pointer. Strong models stay reserved for synthesis, verification, and failure escalation.

**Phase 3: isolated QA, the `git merge-tree` gate, and usage tracking.** When a worker finishes, `hypercoop qa-packet <TASK_ID>` (MCP: `get_qa_packet`) builds a packet for a reviewer with clean context. It has the `AC-XXX` criteria, the Git diff (or the research artifact status), and `test_hints`. It never includes the worker's ID, prompts, or traces.

`hypercoop record-qa` (MCP: `record_qa`) stores the pass/fail verdict, optional Hypercompact `hypercomp show` pointers as evidence (`--hc-ref` / `evidence_refs`), and optional usage entries. After `max_qa_retries` failures the task escalates.

`hypercoop complete` (MCP: `complete_task`) takes `.hypercoop/integration.lock` and checks in memory with `git merge-tree --write-tree` that the branch merges cleanly. If you pass a test command (`--test-cmd`, `test_cmd`, or `integration_test_cmd`), it runs in a temporary detached `_gate_<TASK_ID>` worktree before `main` is touched. On success it merges, removes the worktree and branch, and ticks `[x]` in `docs/TASKS.md`. For `research` tasks it checks instead that `.hypercoop/artifacts/<TASK_ID>.md` exists, is a regular file, and is not empty.

`hypercoop record-usage`, `hypercoop usage`, and `hypercoop status` track tokens, USD, and quota per task and for the whole run. Recording again never erases a field that was already set.

<h2 id="client-setup">Client Alignment & Layer 0 Coexistence</h2>

Each client gets its own files. `hypercoop setup` leaves existing Hypercompact configuration in place.

| Client | Managed Files & MCP Config | Hypercompact (`hypercomp`) Coexistence |
| --- | --- | --- |
| Codex | `AGENTS.md`, `.agents/rules/workflow.md`, `.agents/skills/discovery/SKILL.md`, `.codex/agents/*.toml`, `.codex/config.toml` | Preserves `# BEGIN hypercompact-skills MCP ... # END hypercompact-skills MCP` verbatim (aborts safely on malformed markers) |
| Claude Code | `CLAUDE.md`, `.claude/rules/workflow.md`, `.claude/skills/discovery/SKILL.md`, `.claude/agents/*.md`, `.mcp.json`, `.claude/settings.json` | Preserves `mcpServers.hypercompact-skills` and `hooks` (`PreToolUse`, `PostToolUse`, `SessionStart`) |
| Antigravity (`agy`) | `AGENTS.md`, `.agents/rules/workflow.md`, `.agents/skills/discovery/SKILL.md`, `.agents/agents/*/agent.md`, `~/.gemini/config/mcp_config.json` (`--global`) | Coexists with `.agents/plugins/hypercompact/` and `~/.gemini/config/plugins/hypercompact/` |


<h2 id="documentation"><img alt="Documentation" src="docs/assets/headings/h2-documentation.svg" height="44"></h2>

- [Architecture](ARCHITECTURE.md) — Rust crate boundaries, state directory, security invariants, and Layer 0 integration
- [Contributing](CONTRIBUTING.md) — Build, lint, test, and verification instructions
- [Acceptance](ACCEPTANCE.md) — Automated non-headless gate & manual live-client verification checklist (`claude`, `codex`, `agy`)
- [Agent instructions](AGENTS.md) — Repository rules for coding agents
- [Archive](docs/archive/KICKOFF.md) — Historical Python-era design notes and skill snapshot
- [License](LICENSE) — GNU General Public License v3.0
