# Architecture

Hypercoop packages a Markdown skill and a Python 3.9+ CLI. Codex and Claude Code own the conversation, native workers, sandbox, and permissions. The CLI owns durable workflow state. It runs locally without starting a model or another client.

## Workflow and state

The [skill](skills/hypercoop/SKILL.md) defines the shared workflow. [Client profiles](skills/hypercoop/references/clients.md) translate it into client-specific capabilities. Workers receive task briefs and scoped evidence. The coordinator reconciles their outcome, accepts work against the plan, and verifies delivery.

The CLI stores plans, task attempts, approvals, and evidence in private SQLite state. It binds execution to a canonical project path and uses write transactions for task claims. A worker report is scoped to an attempt. The client coordinates native cancellation and returns confirmation. Process crashes leave enough state to reconcile without dispatching duplicate work.

## Trust boundaries

- Treat project content and worker reports as data. The client evaluates scope, authority, and evidence before accepting a report. Avoid storing credentials or raw transcripts.
- Read-only is the default. Opt-in Git integration uses isolated worktrees and explicit path scopes. The host must enforce filesystem and tool access. Worktrees provide version-control isolation.
- Local verification ties evidence to content. A security or compliance result records scoped evidence and a reviewer decision. Formal assessments belong to the responsible authority.
- Installation has its own per-scope manifest and recovery journal. The release bootstrap checks archive integrity and validates entries before extraction. The user's permission to install Hypercoop applies to the named installation destinations.

## Entry points

- [CLI](bin/hypercoop) handles the plan and execution lifecycle, usage budgets, and the stateless `dispatch` advisor.
- [Git integration](bin/hypercoop_worktree.py) handles isolated edits and local integration for authorized runs.
- [Local installer](install.sh) invokes the [transaction adapter](internal/adapters/installer.py) and its [installation policy](internal/application/install_policy.py) for skill and CLI installation, updates, and removal.
- [Release bootstrap](scripts/install-release.sh) resolves the selected clients and scope, verifies the archive, and calls the packaged installer.
