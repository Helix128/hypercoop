---
schema_version: 1
kind: skill
id: hypercoop-swarm
description: Execute an existing Hypercoop task graph in bounded waves with independent verification. Use when I request Hypercoop Swarm or parallel execution of a validated plan.
context: main
writes: [workflow]
---
# Swarm

Example request — “Use hypercoop-swarm on the current tasks with at most two workers.”

Stay in the main conversation and follow the installed workflow rules. Use Hypercoop MCP tools or the CLI equivalents below. Delegate only through the host client within its permissions. Never launch AI clients or let workers recursively expand the team.

1. Run `hypercoop validate` before dispatch. If contracts are missing or invalid, report the gap and suggest Teamwork. If strict approval is missing or stale, wait for a human. Never approve or bypass a gate. Confirm the restated request once, unless the user already has; that OK covers every claim, fix and review in it.
2. Read `hypercoop dispatch --json` and `hypercoop ready --json` each wave. Respect the smallest applicable dispatch, user and client limits. Count active and pending agents across branches, including reviewers. Reserve capacity before spawning. Use one worker at a time for coupled tasks, unclear file boundaries, sequential dispatch or limited capacity.
3. Claim each ready task with `hypercoop claim TASK_ID` before assigning it. Skip failed claims and refresh. Give each implementation worker its own claimed worktree, allowed files, criteria and tests. Parallelize only disjoint ready scopes. Before implementation, pass the artifact paths from direct research dependencies and ensure the worker reads them. Give research workers clean contexts and only their assigned `.hypercoop/artifacts/TASK_ID.md` for output. Research should answer a material question and end when it informs a testable slice. If delegation is unavailable, work sequentially within the same claim rules.

   Put small changes that do not touch each other in one task, with one worktree and one review, unless one carries a named risk or must be undone separately. Open another worktree only for work that really runs at the same time, and state the reason in one line. Builds are what cost, so workers use a shared cache that the project already has; two open worktrees never share one Cargo target folder, because Cargo can then run the code of the other one. `dispatch` limits parallel workers to what the machine takes: pass `impl_max` or `--max` only when the user asked.

4. Follow the plan’s boost rounds and research review policy. Send the criteria from `hypercoop qa-packet TASK_ID`, the actual diff or research artifact, and test commands with literal results to a fresh independent reviewer. Exclude worker conversations. If independent review is unavailable, leave the task pending for human review. Never self-certify. Use `hypercoop record-qa` for the verdict and `hypercoop record-usage` for known usage. Return failures to the same worker with precise findings until `step_up` or escalation.
5. After a pass, integrate one task at a time with `hypercoop complete TASK_ID`, supplying the project's integrated test command via `--test-cmd` for implementation. Preserve failed worktrees. Report conflicts or escalation and continue independent tasks. Write the wave handoff to `.hypercoop/handoff/wave-N.md` with completed work, decisions, risks and next steps. Stop when nothing can advance. Report integrated, pending and blocked task IDs with the next action and test results.

Background subagents (for example OpenCode): launch every worker of a wave in one batch, then wait for the client's completion notice; never sleep or poll. Give each worker its claimed worktree path explicitly in its brief. When QA fails, continue the task by resuming the same child session with the exact QA findings. Start a new worker only when `step_up` is true. Choose model and effort at each spawn by the delegation policy in the workflow rules.

Keep delegation prompt-cache friendly: start every brief with the stable role text and put task data last (worktree path, task ID, files, criteria, tests). Do not repeat the agent profile in briefs. Ask workers and auditors for compact reports. Do not edit client config, plugins or instruction files mid-wave, because it rewrites every cached prompt. Recover folded Hypercompact output with `hypercomp show` or the `artifact_evidence` MCP tool instead of re-running commands or guessing.
