---
schema_version: 1
kind: skill
id: discovery
description: Interviews the user and drafts project contracts.
context: main
writes: [specs]
---
# Discovery

Support both greenfield and brownfield repositories. For existing codebases, inspect the current directory structure, stack, and conventions before drafting `docs/ARCHITECTURE.md`.

When requirements are ambiguous, interview the user in the main thread as an external client in short rounds of 3–4 focused questions at a time targeting high-impact ambiguities, scope, users, integrations, deployment, constraints, edge cases, and technical gaps. Summarize the agreed scope before writing contracts.

When complex or ambiguous architectural trade-offs arise, run an optional blind A/B evaluation before freezing `docs/ARCHITECTURE.md`:
- Prepare a neutral `evidence_packet` and generate two independent isolated candidate positions (`position_a` and `position_b`).
- Judge both candidates in swapped presentation orders `(A, B)` and `(B, A)` via `evaluate_ab` (or `hypercoop ab-eval --save`) so position bias is eliminated and order disagreements resolve to `tie` (persisted to `.hypercoop/decisions/<ID>.json`).

## Grill mode

Explore the code first and never ask what the code answers; record the evidence instead. Ask one question at a time, with a recommended answer listed first plus a free answer. Each answer orders the next question by dependency. Stop when no open question remains or after 12 questions by default. Append every decision to `.hypercoop/interview/<slug>.md` (question, options, recommended, chosen, evidence). Each AC in `docs/PRD.md` must trace to a logged decision or to code evidence.

Populate lean contracts in `docs/PRD.md`, `docs/ARCHITECTURE.md`, and `docs/TASKS.md`:
- `docs/PRD.md`: user stories, edge cases, and verifiable acceptance criteria (`AC-XXX`).
- `docs/ARCHITECTURE.md`: stack, directory structure, data model, and concrete API/CLI interfaces and boundaries.
- `docs/TASKS.md`: atomic DAG tasks linked to `AC-XXX` IDs, with minimal `depends:`, disjoint `files:` scopes, and optional `class: impl|research` (`impl` for code changes in worktrees, `research` for clean-context read-only exploration writing `.hypercoop/artifacts/<TASK_ID>.md`).

Write only to those three contract files during discovery; do not write application code. In `auto` mode proceed (or confirm briefly if the user requested interactive review) once `validate_specs` passes without blocking on `hypercoop approve`; in `strict` mode ask the user to review and run `hypercoop approve`.
