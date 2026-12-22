---
schema_version: 1
kind: skill
id: hypercoop-teamwork
description: Guide a feature from requirements through implementation and independent review. Use when I request Hypercoop Teamwork for a project.
context: main
writes: [workflow]
---
# Teamwork

Example request — “Use hypercoop-teamwork to add rate limiting, test concurrent requests and update the API guide.”

Coordinate in the main conversation under the installed Hypercoop workflow rules. Respect client permissions and the user's requested stopping point. Use native delegation only. Never start another AI client.

1. **Define success.** Inspect the project and current contracts. Clarify the outcome, exclusions, unacceptable shortcuts and test command with the `hypercoop-discovery` interview until its coverage map is clear. Its closing summary is the restated request: get that one OK before writing contracts; it covers the tasks, fixes and reviews that follow. For a contested design, use the Grill Me interview one question at a time. Use hypercoop-discovery to capture missing requirements in `docs/PRD.md`, interfaces in `docs/ARCHITECTURE.md` and dependent tasks with file scopes in `docs/TASKS.md`.
2. **Review the plan.** Run `hypercoop validate` before delegating. Proceed only if validation permits it. In strict mode only a human can approve changed contracts. For a planning-only request, stop with the plan and its validation result. Otherwise ask a read-only architect to check coverage, dependencies and overlapping writes when available. Resolve gaps and validate again after changes.
3. **Deliver in waves.** Read and follow the sibling `../hypercoop-swarm/SKILL.md`, including its sequential fallback, claim limits and independent QA. Before an implementation task with research dependencies, inspect the corresponding `.hypercoop/artifacts/<TASK_ID>.md` files and use them to shape a small testable slice. Keep coordination in this conversation. Share a short update when a wave integrates or a decision blocks work. In background-subagent clients (for example OpenCode), launch each wave in one batch, wait for the client's completion notice, never sleep or poll, give each worker its claimed worktree path, and continue a failed task in the same child session with its exact QA findings unless `step_up` is true. Choose model and effort at each spawn by the delegation policy in the workflow rules. Keep each brief's stable prefix first with task data last, do not repeat the agent profile in briefs, ask workers for compact reports, make no client config edits mid-wave, and recover folded output with `hypercomp show` or `artifact_evidence` instead of re-running commands.
4. **Verify the result.** Run the project's full tests on the integrated branch. Report each acceptance criterion with its test or artifact, any blocked tasks and remaining risks. Identify skipped checks explicitly. Never report unreviewed work as accepted.
