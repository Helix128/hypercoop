![Hypercoop with a violet branching mark on a dark grid](docs/assets/hypercoop-branches.png)

# Hypercoop

Hypercoop turns a feature request into tasks that your coding agents build in separate Git worktrees and an independent reviewer checks. Use it from Claude Code, Codex CLI, Antigravity or OpenCode through MCP, or run the CLI yourself.

[Documentation](https://helix128.github.io/hyperai/docs/coop/) · [Install guide](https://helix128.github.io/hyperai/docs/coop/install/) · [First feature](https://helix128.github.io/hyperai/docs/coop/usage/) · [Team sessions](https://helix128.github.io/hyperai/docs/coop/sessions/) (optional)

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/Helix128/hypercoop/main/scripts/install.sh | sh
```

- **Systems:** Linux (amd64 or arm64, glibc 2.35 or newer) with Git. Windows 11 (amd64) supports the local workflow and joining team sessions; its steps are in the install guide. macOS is not supported.
- **Setup:** the command configures Claude Code, Codex CLI and Antigravity, plus OpenCode if it finds it. It keeps your other entries and the files you edited. Restart your client afterwards.
- **Uninstall:** `hypercoop uninstall` lists what it will delete and asks, then removes what it installed for your user and the program. Your projects and edited files stay.

## Example

Ask your agent to plan a feature (illustrative):

> Use hypercoop-discovery to plan a rate limit for our API. Allow 60 requests per minute per account. Return HTTP 429 on the next request. Include tests and API documentation.

The agent asks what is unclear, waits for your OK and writes the plan to `docs/`. Check the plan and see which tasks can start:

```sh
hypercoop validate
hypercoop ready
```

After review, `hypercoop complete` checks the proposed merge before it updates `main`.

## With Hypercompact

Hypercoop works on its own. Pair it with [Hypercompact](https://github.com/Helix128/hypercompact), which shortens long tool output and keeps the original, so a review can point to the exact lines.

## More

[Contributing](CONTRIBUTING.md) · [Contributor documents](docs/README.md) · [GPL-3.0](LICENSE)
