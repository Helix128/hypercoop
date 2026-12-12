![Hypercoop with a violet branching mark on a dark grid](docs/assets/hypercoop-branches.png)

Coding agents are good at the next edit and bad at running a project. Ask one to build a feature and it will start coding on a half-understood request, let parallel workers overwrite each other's files, grade its own work with the context that produced it, and merge whatever is on the branch. When the session ends, the plan and the decisions go with it.

**Hypercoop** is a workflow engine and MCP server written in Rust that puts those steps under explicit contracts. It works with `claude`, `codex`, and `agy`. You and the agent first agree on written requirements and a task graph. Hypercoop then decides how many workers can safely run in parallel, gives each one its own Git worktree, hands a reviewer a packet with only the acceptance criteria and the diff, and merges only when the result passes. Local workflow state lives in files inside the repository; optional shared sessions coordinate task state through a server.

Hypercoop never launches an AI client itself. The client keeps the conversation, its own subagents, and its permission model, and calls Hypercoop through MCP or the CLI. It pairs with [Hypercompact](https://github.com/Helix128/hypercompact) (`hypercomp`), which folds noisy command and test output underneath and keeps the original recoverable. Hypercompact is optional.

[Install and setup](#install-and-launch) · [3-Phase workflow](#example) · [Client alignment](#client-setup) · [Documentation](#documentation)

<h2 id="install-and-launch"><img alt="Install and launch" src="docs/assets/headings/h2-install-and-launch.svg" height="44"></h2>

Install the latest release (Linux, checksum-verified; installs to `~/.local/bin` and configures your agents):

```sh
curl -fsSL https://raw.githubusercontent.com/Helix128/hypercoop/main/scripts/install.sh | sh
```

Set `HYPERCOOP_VERSION` to pin a tag and `HYPERCOOP_INSTALL_DIR` to change the destination. Optionally install [Hypercompact](https://github.com/Helix128/hypercompact) (`hypercomp`) as Layer 0 token compaction and recoverable evidence:

```sh
curl -fsSL https://raw.githubusercontent.com/Helix128/hypercompact/main/scripts/install-release.sh | sh && hypercomp install
```

On Windows 11 (client only, see [platform support](docs/sessions.md#platform-support)), run `scripts/install.ps1` from PowerShell; it also checksum-verifies the release. macOS is not supported.

Or build from source (Rust 2024 edition): `cargo install --path . --locked`.

The installer also sets Hypercoop up for your user, so it works in every project without per-repo setup: it registers the MCP server (`~/.claude.json`, `~/.codex/config.toml`, `~/.gemini/config/mcp_config.json`) and writes the rules, the `discovery` skill and the agent profiles under `~/.claude` and `~/.codex`/`~/.agents`. Set `HYPERCOOP_SKIP_SETUP=1` to skip that step. To redo it by hand:

```sh
hypercoop setup --global --target all
hypercoop init --global --target all   # Antigravity has no user-level rules path, so it only gets the MCP server

# Verify installation, MCP registration, contracts, and advisory Layer 0 status
hypercoop doctor --target all
```

The `discovery` skill writes `docs/PRD.md`, `docs/ARCHITECTURE.md` and `docs/TASKS.md` in whichever project you start from, and `.hypercoop/config.toml` is optional (defaults apply). If you would rather keep everything inside one repository, `hypercoop init --target all` plus `hypercoop setup --target <client> --local` still does that.

`hypercoop init` only adds a short block to `AGENTS.md` and `CLAUDE.md`, between `<!-- BEGIN hypercoop --> ... <!-- END hypercoop -->` markers. Anything you already wrote there is left as it was, and the full workflow rules go in `.agents/rules/workflow.md` (`codex`, `agy`) and `.claude/rules/workflow.md` (`claude`).

<h2 id="example"><img alt="Example" src="docs/assets/headings/h2-example.svg" height="44"></h2>

<h3 id="how-it-works"><img alt="How it works" src="docs/assets/headings/h3-how-it-works.svg" height="32"></h3>

Say you ask the agent to add rate limiting to an API.

Before any code, the agent runs the `discovery` skill. It interviews you for a few rounds about edge cases and constraints, then writes three short files: `docs/PRD.md` with numbered acceptance criteria, `docs/ARCHITECTURE.md` with the interfaces, and `docs/TASKS.md` with the work as a graph. `hypercoop validate` checks that every task points at a real criterion and that the graph has no cycles.

```text
- [ ] T001: Add token-bucket limiter | depends: - | accepts: AC-001 | files: src/limiter.rs
- [ ] T002: Wire limiter into middleware | depends: T001 | accepts: AC-002 | files: src/middleware.rs
- [ ] T003: Document limits in the API guide | depends: - | accepts: AC-003 | files: docs/api.md
- [ ] T004: Survey existing limiter crates | depends: - | accepts: AC-001 | class: research
```

Then `hypercoop dispatch` reads that graph and decides how much parallelism is safe:

```text
priority: balanced | tasks: 4/4 | critical_path: 2 | waves: 2
impl: strategy=parallel_waves, order=producer_to_consumer, cap=4, tasks=3, max_width=2, gain=1
impl_tiers: worker=standard, qa=standard, escalation=strong, worker_effort=medium, qa_effort=medium
impl_reason: disjoint explicit-files impl waves (width=2, gain=1); producer-to-consumer cap=4
research: cap=12, tasks=1, model_tier=cheapest_viable, effort=low, context=fresh_clean, no_heavy_fork=true
research_qa: mode=sampled, sample=8, model_tier=cheapest_viable, effort=low, retry=delta, escalate=standard
```

T001 and T003 touch different files, so they run side by side, each in its own Git worktree. T002 waits for T001. T004 only reads, so it skips the worktree, runs on a cheaper model with a clean context, and writes its findings to `.hypercoop/artifacts/T004.md`. If the graph were small or tightly coupled, Hypercoop would fall back to one worker plus a reviewer.

```mermaid
flowchart LR
    Spec["PRD + TASKS\n(validated)"] --> Disp["dispatch"]
    Disp --> Work["workers\n(one worktree each)"]
    Work --> QA["QA packet:\ncriteria + diff only"]
    QA -- "fail, up to max_qa_retries" --> Work
    QA -- "pass" --> Gate{"git merge-tree\n+ optional test cmd"}
    Gate -- "clean" --> Main["merge to main,\ncheck off task"]
    Gate -- "conflict or red" --> Work
```

When a worker finishes, a reviewer gets `hypercoop qa-packet T001`: the acceptance criteria, the diff, and some test hints. It never sees the worker's prompts or traces. The verdict goes in with `hypercoop record-qa`, and after `max_qa_retries` failures the task escalates. `hypercoop complete T001` then checks in memory that the branch merges cleanly, runs your test command in a throwaway worktree if you passed one, and only then touches `main`.

If a technical decision is contested, `hypercoop ab-eval --save` can judge two isolated positions in both presentation orders and records a `tie` when the verdict flips. Token and cost usage per task is tracked with `hypercoop record-usage` and shown by `hypercoop usage` and `hypercoop status`.

Task lines also accept an optional `milestone: <name>` and, on `class: impl` tasks only, `boost: N` (1 to 3). A boosted task adds up to N challenger rounds: each runs at `standard` tier and `low` effort in a clean context, must deliver an executable repro or test rather than an opinion, and stops when a round finds no new failing evidence. `strong` is used only after a disputed verdict. The rounds show up as `boost_tasks` in `dispatch --json` and as `boost` in `ready --json` and `qa-packet`.

The `qa-auditor` verdict rests on literal evidence: the exact test command and its real output. Skipped, ignored or mocked tests without a justification in `docs/PRD.md` fail the task and the finding names the test. The `discovery` skill has a grill mode: it reads the code first, asks one question at a time with a recommended answer first, stops after 12 questions by default, and logs each decision in `.hypercoop/interview/<slug>.md`. At each wave boundary the lead writes `.hypercoop/handoff/wave-N.md` (done, decisions, open risks, next wave) and the next wave starts from that file, not from the transcript.

`hypercoop graph [--format mermaid] [--edges depends,files,ac,state]` prints the task graph as a Mermaid flowchart without a server: one lane per milestone (or per class), solid `depends:` edges, dashed edges for shared `files:` or shared AC, and a style per status. `--edges` defaults to `depends`. The dashboard draws the same graph with lanes, toggles for the `depends`, `files` and `ac` edges (only `depends` on by default), link highlighting on hover, a claim and QA overlay on the nodes (owner, QA attempts, escalated), and a task card with class, milestone, boost rounds, owner, QA attempts, escalated, progress, usage cost, the accepted AC text and `files:`. QA attempts, escalated, usage cost, boost rounds and missing AC text that the session does not track show as `n/d`, never as 0 or false. In the CLI, `--edges state` adds owner and QA to the node labels rather than drawing edges.

[ARCHITECTURE.md](ARCHITECTURE.md) maps every command to its MCP tool and describes each module.

<h2 id="client-setup">Client Alignment & Layer 0 Coexistence</h2>

Each client gets its own files. `hypercoop setup` leaves existing Hypercompact configuration in place.

| Client | Managed Files & MCP Config | Hypercompact (`hypercomp`) Coexistence |
| --- | --- | --- |
| Codex | `AGENTS.md`, `.agents/rules/workflow.md`, `.agents/skills/discovery/SKILL.md`, `.codex/agents/*.toml`, `.codex/config.toml` | Preserves `# BEGIN hypercompact-skills MCP ... # END hypercompact-skills MCP` verbatim (aborts safely on malformed markers) |
| Claude Code | `CLAUDE.md`, `.claude/rules/workflow.md`, `.claude/skills/discovery/SKILL.md`, `.claude/agents/*.md`, `.mcp.json`, `.claude/settings.json` | Preserves `mcpServers.hypercompact-skills` and `hooks` (`PreToolUse`, `PostToolUse`, `SessionStart`) |
| Antigravity (`agy`) | `AGENTS.md`, `.agents/rules/workflow.md`, `.agents/skills/discovery/SKILL.md`, `.agents/agents/*/agent.md`, `~/.gemini/config/mcp_config.json` (`--global`) | Coexists with `.agents/plugins/hypercompact/` and `~/.gemini/config/plugins/hypercompact/` |

### Model and effort per role

By default every role keeps the model and effort of its shipped profile. A project can set them per role and per client in `.hypercoop/config.toml`. Claude and Codex are configured independently, and Antigravity keeps its Orchestrator. This example is only an illustration, not a default or a rule: architect and qa-auditor on the strongest tier at medium effort, product-analyst and worker on a mid tier at medium, researcher on the cheapest tier at low.

```toml
[roles.architect.claude]
model = "opus"
effort = "medium"
[roles.architect.codex]
model = "gpt-6.2-sol"
effort = "medium"

[roles.qa-auditor.claude]
model = "opus"
effort = "medium"
[roles.qa-auditor.codex]
model = "gpt-6.2-sol"
effort = "medium"

[roles.product-analyst.claude]
model = "sonnet"
effort = "medium"
[roles.product-analyst.codex]
model = "gpt-6.1-terra"
effort = "medium"

[roles.worker.claude]
model = "sonnet"
effort = "medium"
[roles.worker.codex]
model = "gpt-6.1-terra"
effort = "medium"

[roles.researcher.claude]
model = "haiku"
effort = "low"
[roles.researcher.codex]
model = "gpt-6-luna"
effort = "low"
```

Both keys are optional. `model` is 1 to 64 ASCII letters, digits, `.`, `-` or `_`; `effort` is `low`, `medium`, `high`, `xhigh` or `max`. Role ids are the shipped agents (`architect`, `worker`, `qa-auditor`, `researcher`, `product-analyst`); unknown roles, clients, fields or values are rejected, and `init` and `status` then fail without changing any file. Model availability depends on the client and your plan: Hypercoop validates only the shape, not that the client can run the model. `hypercoop init` writes the values into the Claude profile (`model`, `effort`) and the Codex profile (`model`, `model_reasoning_effort`), and `hypercoop status` reports `modified` when the files drift from the config. `init --global` ignores project config. `dispatch_plan` shows the configured values as `configured_role_selection`; they are what the config says, not verified against the client.

<h2 id="documentation"><img alt="Documentation" src="docs/assets/headings/h2-documentation.svg" height="44"></h2>

- [Architecture](ARCHITECTURE.md) — Rust crate boundaries, state directory, security invariants, and Layer 0 integration
- [Contributing](CONTRIBUTING.md) — Build, lint, test, and verification instructions
- [Acceptance](ACCEPTANCE.md) — Automated non-headless gate & manual live-client verification checklist (`claude`, `codex`, `agy`)
- [Agent instructions](AGENTS.md) — Repository rules for coding agents
- [License](LICENSE) — GNU General Public License v3.0

## Shared sessions and dashboard

`hypercoop serve` runs an HTTP server with a live dashboard with [session host controls](docs/sessions.md#session-host-controls). Run it locally to follow your own work in the browser: the task graph and its critical path, what needs you, and what is ready next. Or host it for a team so independent clones share task reservations over HTTPS, while Git integration stays local:

Ask your agent to create or join a session at your HTTPS server. The [guided session form](docs/sessions.md#ask-your-agent) opens locally through `session_connect`. Enter the key there and keep it out of chat.

For file-based automation, the `session_create` and `session_join` tools do it for you and never see a secret, as long as you have done the one-time setup: put the admin token in `<config>/hypercoop/admin-token` (mode 600), run `hypercoop session trust <your-server>` once, or, to join, save the invitation key you received to `<config>/hypercoop/invitation` (mode 600). Loopback servers are always trusted. If the server is not trusted yet and your client supports MCP elicitation, the tool asks you to approve that origin in the client's own prompt; the agent cannot approve it for you, and a client that auto-accepts prompts defeats this check. Without a secret file the agent hands you a command to run, and you type the secret at its hidden prompt. The trusted-servers list protects against prompt injection through tool calls, not against an agent that can write files: such an agent can edit `trusted-servers`, so only give file-write access to an agent you trust. The CLI accepts `--secret-file <path>` too.

From the CLI:

```sh
hypercoop serve --admin-token-file /path/to/admin-token      # listens on 127.0.0.1:8787
hypercoop session create --server http://127.0.0.1:8787 --name my-project --owner Me
hypercoop session dashboard                                  # prints the address and your sign-in
```

After `session create` or `session join`, the CLI opens the dashboard in your browser already signed in through a single-use, 60-second ticket; pass `--no-browser` to skip it.

A session is a long-lived workspace for one repository and one team, not a snapshot of one plan. When the plan changes, any active member edits `docs/TASKS.md` and runs `hypercoop session plan check` to preview (added, changed, removed, and released tasks) and `hypercoop session plan push` to apply a new plan revision (only `--release-claims` is host only); the same works from the agent chat through the `session_plan` tool, with the human approving the push. Create a new session only for a different repository or a different team. Claim holders report progress with `hypercoop session progress` or the `session_progress` tool, using the optional `subtasks:` field on task lines, and the dashboard labels each bar as integrated, derived from subtasks, or self-reported.

The server owner, who holds the admin secret, also has a separate admin dashboard that lists every session with its status and size and can delete one after typing its name. Open it with `hypercoop admin dashboard`, or use `hypercoop admin list` and `hypercoop admin delete <name>` in a terminal. Deletion is irreversible, and the server must be upgraded first because an older one answers 404 on the admin routes. The secret is read only from a private file, never from a URL or the page, and a process running as the same user can still reach it; see the [admin dashboard](docs/sessions.md#admin-dashboard) for the security model and trust limit.

Linux supports everything. Windows 11 is client only: it can join, leave, use the dashboard, trust, plan, progress, and complete, and rotate or revoke by role, but `serve`, `admin *`, and `session create` need Linux and fail with a one-line message. "Admin" means the server operator. macOS is not supported.

See [shared sessions](docs/sessions.md) for solo and team setup, plan revisions, progress, the dashboards, upgrades, recovery, and the deployment checklist.
