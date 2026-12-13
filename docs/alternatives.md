# Hypercoop and open-source alternatives

[Documentation](README.md) · [Workflows](workflows.md) · [Setup](setup.md)

The main choice is where you want to manage work. All three projects support planning. They give the developer different ways to supervise execution.

| Start with | When you want | What to try |
| --- | --- | --- |
| [GitHub Spec Kit](https://github.com/github/spec-kit) · MIT | A specification that guides planning and implementation, with customizable workflows and extensions | Initialize a project with `specify init` and follow the [spec-driven workflow](https://github.com/github/spec-kit#readme). |
| [Agent Orchestrator](https://github.com/OrchestratorInc/agent-orchestrator) · Apache-2.0 | A dedicated workspace to launch and monitor agents through pull request review | Try its [desktop workflow](https://github.com/OrchestratorInc/agent-orchestrator#readme) with independent worktrees and follow a change through CI. |
| [Hypercoop](../README.md) · GPL-3.0 | To keep your existing client in charge of execution and inspect a task graph, review packet, and proposed merge from the CLI or MCP | Run [the rate limit example](workflows.md#rate-limit-example). Check which tasks can start, inspect the reviewer’s evidence, and run the project tests against the proposed merge. |

Hypercoop’s local workflow needs no coordination server. The optional [shared server](sessions.md) coordinates claims and progress across clones. Each participant still runs their own client and handles Git locally. Check [platform support](sessions.md#platform-support) before choosing a host.

## Compare on your own project

Use the same commit, task, model, and test suite for each tool. Include two independent edits and one change that depends on both. Record elapsed time, interventions, total model usage including retries, and whether a fresh reviewer can reproduce a failing test. Repeat with a deliberately conflicting change. The comparison above covers documented workflows as of December 2026. It makes no performance or cost ranking.
