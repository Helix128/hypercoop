![Hypercoop with a violet branching mark on a dark grid](docs/assets/hypercoop-branches.png)

# Hypercoop

**Hypercoop** turns a feature request into tasks your coding agents can work on and a reviewer can check. It tracks dependencies, isolates changes in Git worktrees and checks the proposed merge before updating `main`. Use it from Claude Code, Codex CLI, Antigravity or OpenCode through MCP, or run the CLI yourself.

[Documentation](https://helix128.github.io/hyperai/docs/coop/) · [Install](https://helix128.github.io/hyperai/docs/coop/install/) · [First feature](https://helix128.github.io/hyperai/docs/coop/usage/)

## Install and launch

```sh
curl -fsSL https://raw.githubusercontent.com/Helix128/hypercoop/main/scripts/install.sh | sh
```

This installs the latest [release](https://github.com/Helix128/hypercoop/releases) on Linux (amd64 or arm64, glibc 2.35 or newer) and sets up your clients. Windows 11 (amd64) supports the local workflow and joining team sessions. macOS is not supported. See [Install and set up](https://helix128.github.io/hyperai/docs/coop/install/) for Windows, one-project setup and OpenCode.

A user-wide setup changes little of your own files. Claude Code gets the MCP server from a folder of its own, `~/.claude/skills/hypercoop/`, when `claude plugin list` shows it, and from an entry in `~/.claude.json` otherwise, for example when `~/.claude/skills` is a link or read-only, or with `setup --global --in-settings`. With the folder, the rules load from `~/.claude/rules/` and `~/.claude/CLAUDE.md` is left alone. The other entries are added in place, and a private copy of each shared file is kept in `~/.config/hypercoop/backups/` until it has been cleaned.

`hypercoop uninstall` removes what it set up for you and keeps your projects and edited files; `--dry-run` lists it first.

## Example

Ask your agent to plan a feature:

> Use hypercoop-discovery to plan a rate limit for our API. Allow 60 requests per minute per account. Return HTTP 429 on the next request. Include tests and API documentation.

The agent asks what is unclear, waits for your OK and writes the plan to `docs/`. Check which tasks can start:

```sh
hypercoop validate
hypercoop ready
```

Everything runs on your machine. [Team sessions](https://helix128.github.io/hyperai/docs/coop/sessions/) are optional.

## HyperAI

Hypercoop works on its own. You can pair it with [Hypercompact](https://github.com/Helix128/hypercompact), which shortens long tool output and keeps the original, so a review can point to the exact lines.

## Documentation

[User guides](https://helix128.github.io/hyperai/docs/coop/) · [Contributor documents](docs/README.md) · [Contributing](CONTRIBUTING.md) · [GPL-3.0](LICENSE)
