# HyperCoop

HyperCoop runs a roundtable of native subagents in a single client session. It gathers evidence in parallel, evaluates a proposal and its strongest alternative independently, and reports a recommendation with sources and unresolved disagreements.

**Version 0.1.0-dev.** The skill is ready for pilot use. The stable release requires native validation in Codex, Claude Code and Antigravity. [Roadmap and acceptance criteria](KICKOFF.md) · [Validation status](docs/benchmarks/status.md)

## Install

From a checkout on Linux, install the skill into the client you will use.

```sh
./install.sh install codex
./install.sh install claude
```

Codex uses `~/.agents/skills`. Claude Code uses `${CLAUDE_CONFIG_DIR:-$HOME/.claude}/skills`. For project installation, create `.agents/skills` or `.claude/skills` in the project and pass its absolute path as `HYPERCOOP_SKILLS_DIR`. Run the script with `update` to refresh a managed installation, or `uninstall` to remove it. Installation rejects an unmanaged skill at the same path. [Codex skills](https://learn.chatgpt.com/docs/build-skills) · [Claude Code skills](https://code.claude.com/docs/en/skills)

Open a session in the chosen client. Invoke `$hypercoop` in Codex or `/hypercoop` in Claude Code, followed by a question, constraints and optional limits. For example, ask whether to keep a database migration in one release, set a concurrency limit of two, and require a read-only recommendation with evidence.

Antigravity validation is performed only in a separate official session started directly by the user. Using Antigravity from Codex or Claude, including `agy -p`, is prohibited. [Agent instructions](AGENTS.md)

## How a run starts

HyperCoop first clarifies the outcome with you. It checks facts it can verify, explains viable options when the decision is open, and turns the selected direction into ordered steps with measurable checks. A planning request ends with that plan. If you have authorized execution, HyperCoop carries the plan into the native workflow and returns to you when new evidence changes a material choice.

## Controls and errors

The skill resolves the current client and its capabilities before dispatch, chooses a client-specific route, and uses at most two simultaneous workers by default. Benchmarks start from a fixed inherited route. [Routing evidence and rationale](docs/routing-evidence.md) Model, effort, telemetry and hard permission controls depend on the host. A run reports complete, partial or blocked. Supply a deadline, maximum dispatch count or allowed models when those limits matter. A strict limit beyond the host's controls blocks the affected dispatches. The run record stays in-session by default.

Hypercompact is optional. The paired benchmark protocol covers both enabled and disabled configurations. [Corpus and acceptance thresholds](docs/benchmarks/corpus.md)

Run `tests/install.sh` to verify installation, update, removal and conflict handling in temporary directories.
