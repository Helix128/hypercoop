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

Global setup registers MCP in `~/.claude.json`, `~/.codex/config.toml`, and `~/.gemini/config/mcp_config.json`. Global initialization installs rules, skills, and agent profiles for Claude Code and Codex. Run project initialization for Antigravity as described above. Restart your client and review its trust prompts.

## Client configuration

Project initialization manages the block between `<!-- BEGIN hypercoop -->` and `<!-- END hypercoop -->` in the client instructions. Your text outside the block stays in place. Review any reported conflicts before replacing customized files.

| Client | Project files | MCP configuration |
| --- | --- | --- |
| Codex CLI | `AGENTS.md`, `.agents/rules/`, `.agents/skills/`, `.codex/agents/` | `.codex/config.toml` |
| Claude Code | `CLAUDE.md`, `.claude/rules/`, `.claude/skills/`, `.claude/agents/`, `.claude/settings.json` | `.mcp.json` |
| Antigravity | `AGENTS.md`, `.agents/rules/`, `.agents/skills/`, `.agents/agents/` | `~/.gemini/config/mcp_config.json` |

Hypercoop preserves Hypercompact’s MCP entries, hooks, and plugins. A malformed managed block in the Codex configuration stops setup. Check `hypercoop doctor --target all` for configuration issues. The Hypercompact check is advisory.

## Model and effort per role

Each role uses its shipped defaults unless you configure it in `.hypercoop/config.toml`. The example below selects models separately for Claude Code and Codex. Antigravity keeps its Orchestrator. Check your account for model availability.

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

Both fields are optional. A model name accepts 1–64 ASCII letters, digits, dots, hyphens, or underscores. Effort accepts `low`, `medium`, `high`, `xhigh`, or `max`. Unknown roles, clients, fields, or invalid values cause `init` and `status` to fail without writing files.

Run project `init` to apply the selection. Claude profiles use `model` and `effort`. Codex profiles use `model` and `model_reasoning_effort`. Global initialization ignores project choices. Use `hypercoop status` to identify modified profiles. The `configured_role_selection` field in `dispatch_plan` reflects configuration only.
