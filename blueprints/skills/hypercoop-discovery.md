---
schema_version: 1
kind: skill
id: hypercoop-discovery
description: Use when a Hypercoop project needs requirements interviewed, or its PRD, architecture and task contracts drafted or changed.
context: main
writes: [specs]
---
# Discovery

Support both greenfield and brownfield repositories. For existing codebases, inspect the current directory structure, stack, and conventions before drafting `docs/ARCHITECTURE.md`.

## Interview

Interview the user in the main thread, following Clarify First in the installed rules, until the coverage map is clear. Work like someone taking a fingerprint: each round presses again where the print is still faint.

1. Keep a coverage map in `.hypercoop/interview/<slug>.md`. Its topics are outcome, users, scope and exclusions, behavior, edge cases and errors, looks, data, integrations, constraints, quality bar, and how it will be checked. Mark each one `clear`, `partial`, `open` or `not relevant`, for the project and for each area the request touches.
2. Fill in what the code and the conversation already answer, with the evidence. Ask about the `open` and `partial` topics with the greatest effect on the rest first, up to four independent questions per round.
3. After each round, update the map and tell the user in one line what is still unclear. An answer that is vague, conflicts with an earlier one or opens a new question leaves its topic `partial`, so ask again in more concrete terms, for example with two worked examples to choose from.
4. Stop when no topic is `open` or `partial`, or when the user hands the rest over. There is no question limit. Then summarize the agreed scope, the internal choices you made and any assumptions before writing contracts.

Do not repeat settled questions or invent questions to fill the map. A small request may need one question or none.

## First discovery of a project

If `.hypercoop/interview/project.md` does not exist, ask once, in one round, how the user wants to work, and save the answers there. Detect installed clients instead of asking about them.

- **Budget:** `save` (cheapest, more retries), `balanced` (recommended) or `best quality` (strong models for implementation, highest cost). The delegation policy in the workflow rules reads this.
- **Models:** any to prefer or avoid. Suggest a `[roles]` entry in `.hypercoop/config.toml` only if the user wants a fixed model, because on some clients it is a pin.
- **Project type:** prototype or hobby (main path, light tests), production (failure cases, security, broader tests) or research (questions, evidence, reproducibility). This sets the depth of criteria, tests and research. Isolated QA always runs, and roles stay fixed.
- **Excellence:** what would make the result excellent, and a reference if there is one. Turn the answer into concrete acceptance criteria. Do not put praise or a persona in briefs.

## Area tree

For a project with several parts, draft the area tree before the tasks and confirm it with the user as part of scope. Put each task on a branch with `milestone: area/sub-area`, for example `milestone: app/auth`. Areas organize the work. `depends:` alone decides order and may cross branches. View the tree with `hypercoop graph --format tree`.

## Trade-offs

When complex or ambiguous architectural trade-offs arise, run an optional blind A/B evaluation before freezing `docs/ARCHITECTURE.md`:
- Prepare a neutral `evidence_packet` and generate two independent isolated candidate positions (`position_a` and `position_b`).
- Judge both candidates in swapped presentation orders `(A, B)` and `(B, A)` via `evaluate_ab` (or `hypercoop ab-eval --save`) so position bias is eliminated and order disagreements resolve to `tie` (persisted to `.hypercoop/decisions/<ID>.json`).

## Grill mode

Use the same coverage map and stopping rule, with a slower pace. Explore the code first and never ask what the code answers; record the evidence instead. Ask one question at a time, with a recommended answer listed first plus a free answer. Each answer orders the next question by dependency. Stop when no open question remains or the user ends it. Append every decision to `.hypercoop/interview/<slug>.md` (question, options, recommended, chosen, evidence). Each AC in `docs/PRD.md` must trace to a logged decision or to code evidence.

## Contracts

Populate lean contracts in `docs/PRD.md`, `docs/ARCHITECTURE.md`, and `docs/TASKS.md`:
- `docs/PRD.md`: user stories, edge cases, and verifiable acceptance criteria (`AC-XXX`).
- `docs/ARCHITECTURE.md`: stack, directory structure, data model, and concrete API/CLI interfaces and boundaries.
- `docs/TASKS.md`: atomic DAG tasks linked to `AC-XXX` IDs, with minimal `depends:`, disjoint `files:` scopes, and optional `class: impl|research` (`impl` for code changes in worktrees, `research` for clean-context read-only exploration writing `.hypercoop/artifacts/<TASK_ID>.md`).

During discovery write only those three contract files and the logs in `.hypercoop/interview/`; do not write application code. In `auto` mode proceed once the interview has ended and `validate_specs` passes without blocking on `hypercoop approve`; in `strict` mode ask the user to review and run `hypercoop approve`.
