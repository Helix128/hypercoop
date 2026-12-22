# Set up Hypercoop

[Documentation](README.md) · [Quick start](../README.md#install-and-launch) · [Windows 11](sessions.md#windows-setup)

Release binaries need glibc 2.35 or newer, such as Debian 12 or Ubuntu 22.04. The Linux installer checks the release archive against its SHA-256 checksum. By default it installs `hypercoop` in `~/.local/bin`. Set `HYPERCOOP_VERSION` to pin a release tag and `HYPERCOOP_INSTALL_DIR` to choose the destination. Make sure that directory is on your `PATH`.

## One project

To install the Linux binary without touching user configuration, set `HYPERCOOP_SKIP_SETUP` on the shell that runs the script. Then initialize your project. This example uses Codex. Substitute `claude` for Claude Code.

```sh
curl -fsSL https://raw.githubusercontent.com/Helix128/hypercoop/main/scripts/install.sh | HYPERCOOP_SKIP_SETUP=1 sh
export PATH="$HOME/.local/bin:$PATH"
hypercoop init --target codex
hypercoop setup --target codex --local
hypercoop doctor --target codex
```

Antigravity reads project rules and skills but requires user-level MCP registration. Run `hypercoop init --target agy` in the repository and `hypercoop setup --target agy --global` once for your account.

For OpenCode, see [OpenCode](#opencode).

## From source

In a checkout containing the [workflow skills](workflows.md), use a Rust toolchain that supports the 2024 edition.

```sh
cargo install --path . --locked
```

Check `command -v hypercoop` on Linux if you already have a release installed. Ensure your shell resolves the Cargo binary before proceeding. In the project you want to manage, run the `init`, `setup`, and `doctor` commands above, or follow the global steps below.

## All projects

The release installer normally runs both setup commands. Use these commands after a source build or to repeat setup.

```sh
hypercoop setup --global --target all
hypercoop init --global --target all
hypercoop doctor --target all
```

Global setup registers MCP in `~/.claude.json`, `~/.codex/config.toml`, and `~/.gemini/config/mcp_config.json`. Global initialization installs rules, skills, and agent profiles for Claude Code and Codex. Run project initialization for Antigravity as described above. The `all` target does not include OpenCode. The release installer sets up OpenCode globally only when `opencode` is on your `PATH` or `~/.config/opencode` exists. Restart your client and review its trust prompts.

## Client configuration

Project initialization manages the block between `<!-- BEGIN hypercoop -->` and `<!-- END hypercoop -->` in the client instructions. Your text outside the block stays in place. Review any reported conflicts before replacing customized files.

| Client | Project files | MCP configuration |
| --- | --- | --- |
| Codex CLI | `AGENTS.md`, `.agents/rules/`, `.agents/skills/`, `.codex/agents/` | `.codex/config.toml` |
| Claude Code | `CLAUDE.md`, `.claude/rules/`, `.claude/skills/`, `.claude/agents/`, `.claude/settings.json` | `.mcp.json` |
| Antigravity | `AGENTS.md`, `.agents/rules/`, `.agents/skills/`, `.agents/agents/` | `~/.gemini/config/mcp_config.json` |
| OpenCode | `AGENTS.md`, `.agents/rules/`, `.agents/skills/`, `.opencode/agents/` | `opencode.jsonc` or `opencode.json` |

Hypercoop preserves Hypercompact’s MCP entries, hooks, and plugins. A malformed managed block in the Codex configuration stops setup. Check `hypercoop doctor --target all` for configuration issues. The Hypercompact check is advisory.

## OpenCode

OpenCode is opt-in. The `all` target does not include it, so existing setups gain no new files.

```sh
hypercoop init --target opencode
hypercoop setup --target opencode
hypercoop doctor --target opencode
```

Project `init` writes `AGENTS.md`, `.agents/rules/workflow.md`, `.agents/skills/`, and one `.opencode/agents/<role>.md` per role. The shared files are identical to the Codex ones. Each agent is a subagent with permissions derived from its role. Every role denies `subagent`, so workers never start more workers. Read-only roles deny `edit`, and roles that do not run tests deny `shell`.

`setup --target opencode` registers `mcp.servers.hypercoop` in the project `opencode.jsonc`, or in an existing `opencode.json`. With `--global` it edits `~/.config/opencode/` instead and adds `~/.agents/rules/workflow.md` to `instructions`. Edits keep comments, trailing commas, line endings, and other entries. A different existing `hypercoop` entry is kept unless you pass `--force`. `init --global --target opencode` writes the agents under `~/.config/opencode/agents/` and the shared rule and skills under `~/.agents/`. It writes no `AGENTS.md`, so your `~/.claude/CLAUDE.md` fallback stays visible.

`doctor --target opencode` reports MCP registration and agent profiles. The subagent limit does not apply. It also reports whether the Hypercompact OpenCode plugin is present (`plugins/hypercompact.js`, globally or in `.opencode/`, or a `plugins` entry naming it). That check is informational. Hypercompact stays Layer 0 for OpenCode, and Hypercoop never edits its plugin.

OpenCode runs subagents in the background. The lead starts every worker of a wave in one batch and waits for the completion notice. It resumes a failed task by continuing the same child session, unless the audit returned `step_up: true`. See [workflows](workflows.md#background-subagents).

## Dashboard opening

Run `hypercoop dashboard` from the project, or explicitly ask your agent to open it. The local dashboard requires a browser and uses loopback without a login. If the project is linked to an optional team session, `hypercoop session open` shows the separate shared view. See [Open the dashboard](sessions.md#open-the-dashboard).

## Model and effort per role

Hypercoop ships starting points, and the lead agent chooses the model and effort for each task. Claude Code and OpenCode apply the value from the spawn request over the profile. Their starting points are: architect on Opus at `medium`; qa-auditor, worker, and product-analyst on Sonnet at `medium`; researcher on Haiku at `medium`. OpenCode uses `anthropic/claude-opus-5-6`, `anthropic/claude-sonnet-5-6`, and `anthropic/claude-haiku-5-5`.

Codex applies the role file over the spawn request, so its profiles carry no model or effort unless you configure them. A `[roles.<id>.codex]` entry is therefore a pin: the lead cannot change it for a task. Codex profiles generated by earlier versions keep pinning effort until you replace them with `hypercoop init --target codex --force` (add `--global` for the ones in your home directory), which also overwrites other Hypercoop files you edited by hand. When neither the profile nor the spawn request names a model, Codex uses `agents.default_subagent_model` from your `config.toml` and otherwise inherits the session model. Setting an inexpensive default there avoids running every subagent on a large session model. It applies to all Codex subagents, so Hypercoop never writes it. `hypercoop doctor --target codex` shows the current value.

A `[roles.<id>.<client>]` table replaces the starting point for that role and client. Configure only the roles you want to fix. The example below shows the format for Claude Code and Codex. Antigravity keeps its Orchestrator. OpenCode is shown after the example. Check your account for model availability.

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
effort = "medium"
[roles.researcher.codex]
model = "gpt-6-luna"
effort = "high"
```

Both fields are optional. A model name accepts 1–64 ASCII letters, digits, dots, hyphens, or underscores. Effort accepts `low`, `medium`, `high`, `xhigh`, or `max`. Unknown roles, clients, fields, or invalid values cause `init` and `status` to fail without writing files.

OpenCode uses `provider/model` names. Each role accepts the same two fields.

```toml
[roles.worker.opencode]
model = "anthropic/claude-sonnet-5-6"
effort = "medium"
```

With both fields, the agent profile gets `model: anthropic/claude-sonnet-5-6#medium`, so effort is passed as the model variant. Without `effort`, only the model is written. `effort` alone is ignored for OpenCode. A model accepts up to 96 characters from letters, digits, `.`, `_`, `:`, `-`, and `/`, such as `openrouter/anthropic/claude-sonnet-5-6`.

Run project `init` to apply the selection. Claude profiles use `model` and `effort`. Codex profiles use `model` and `model_reasoning_effort`. Global initialization ignores project choices. Use `hypercoop status` to identify modified profiles. The `configured_role_selection` field in `dispatch_plan` reflects configuration only.
