![Hypercoop with a violet branching mark on a dark grid](docs/assets/hypercoop-branches.png)

# Hypercoop

**Hypercoop** turns a feature request into tasks your coding agents can work on and a reviewer can check. It tracks dependencies, isolates changes in Git worktrees, and checks the proposed merge before updating `main`. Use it from Claude Code, Codex CLI, Antigravity, or OpenCode through MCP, or run the CLI directly.

Part of [HyperAI](#hyperai). Use Hypercoop on its own or pair it with [Hypercompact](https://github.com/Helix128/hypercompact) to keep long tool outputs recoverable.

[Install](#install-and-launch) · [Example](#example) · [Alternatives](docs/alternatives.md) · [Documentation](docs/README.md)

<h2 id="install-and-launch"><img alt="Install and launch" src="docs/assets/headings/h2-install-and-launch.svg" height="44"></h2>

On Linux (amd64 or arm64, glibc 2.35 or newer such as Debian 12 or Ubuntu 22.04), install the latest [release](https://github.com/Helix128/hypercoop/releases). The installer verifies the archive checksum, writes to `~/.local/bin`, and configures your clients for all projects. It also configures OpenCode when `opencode` is on your `PATH` or `~/.config/opencode` exists. For a single repository, follow the [project setup guide](docs/setup.md#one-project) instead.

```sh
curl -fsSL https://raw.githubusercontent.com/Helix128/hypercoop/main/scripts/install.sh | sh
```

Add `$HOME/.local/bin` to your `PATH` if needed. In your project, run `hypercoop doctor --target all` to check registration. A new project may still need the three files created during discovery. Restart your client to load the new configuration. For Antigravity, run `hypercoop init --target agy` in the project to install its rules and skills. For OpenCode, run `hypercoop init --target opencode`. The `all` target does not include OpenCode.

[Windows 11](docs/sessions.md#windows-setup) supports the client on amd64. Hosting and administration require Linux. macOS is unsupported.

<h2 id="example"><img alt="Example" src="docs/assets/headings/h2-example.svg" height="44"></h2>

Ask your agent to plan a feature before editing code.

> Use hypercoop-discovery to plan a rate limit for our API. Allow 60 requests per minute per account. Return HTTP 429 on the next request. Include tests and API documentation. Show me the plan before implementation.

The skill records acceptance criteria in `docs/PRD.md`, interfaces in `docs/ARCHITECTURE.md`, and dependencies in `docs/TASKS.md`. Inspect the plan from the project root.

```sh
hypercoop validate
hypercoop dispatch
hypercoop ready
```

The limiter and API guide can start together if they touch separate files. Middleware waits for the limiter. Your client starts the workers and controls their permissions. Use the [review packet](docs/workflows.md#review-and-integration) to check the diff against the criteria. Supply a test command to check the integrated result before merging.

### Workflows

Your agent [interviews you](docs/workflows.md#interview-before-building) until the request is clear, then confirms it before changing anything. Use `hypercoop graph` to visualize dependencies, `hypercoop graph --format tree` to see progress by project area, and [boost](docs/workflows.md#challenge-a-change) to challenge an implementation.

Release `v1.0.0` includes three named skills. Use [Grill Me](docs/workflows.md#grill-me) to settle one design decision at a time, [Teamwork](docs/workflows.md#teamwork) to take a feature through review, or [Swarm](docs/workflows.md#swarm) to distribute an existing plan.

### Local dashboard and shared sessions

Run `hypercoop dashboard` in the project directory, or ask your agent to open the dashboard. It serves your local project board on loopback without a login or shared session. Use `--no-browser` to print the URL for manual opening. The board leads with ready work, gives local QA passes their own column, and keeps dependencies, acceptance checks and research evidence one click away.

See the [workflow](docs/workflows.md) and the [research behind it](docs/research/local-delivery.md).

Work locally by default. With [shared sessions](docs/sessions.md), teammates in separate clones can reserve tasks and follow progress on a dashboard. [Session hosts](docs/sessions.md#session-host-controls) manage seats and claims. Git integration stays local. Revise the plan when requirements change. Create a new session only for a different repository or team.

Ask your agent to create or join a session after [setting up private credentials](docs/sessions.md#ask-your-agent). Never paste tokens in chat. The dashboard opens with a single-use ticket unless you pass `--no-browser`. Use `hypercoop session open` to explicitly open the signed-in shared dashboard. Check [plan changes](docs/sessions.md#revise-the-plan) before pushing and use [progress reports](docs/sessions.md#progress) to distinguish reported work from integrated changes.

Upgrade the server before using the [admin dashboard](docs/sessions.md#admin-dashboard). Session deletion is permanent. Keep the admin token private, including from agents that can read files under your account.

## HyperAI

[Hypercompact](https://github.com/Helix128/hypercompact) folds repetitive output and saves the original locally. Hypercoop can attach a recovery reference to a review, so a reviewer with access to the original can inspect the exact lines. Neither tool requires the other.

<h2 id="documentation"><img alt="Documentation" src="docs/assets/headings/h2-documentation.svg" height="44"></h2>

[Documentation index](docs/README.md) · [Setup](docs/setup.md) · [Workflows](docs/workflows.md) · [Shared sessions](docs/sessions.md) · [Alternatives](docs/alternatives.md)

[Contributing](CONTRIBUTING.md) · [GPL-3.0](LICENSE)
