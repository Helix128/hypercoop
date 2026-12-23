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

## Core first

Find the core: the one part that must be great. Draft tasks so its smallest usable version comes first, then the riskiest unknown, with polish last.

Ask for references (image, recording, link or existing file) and which part of each one matters. Record boundaries in three levels: always, ask first and never.

## Interview

Interview the user in the main thread, following Clarify First in the installed rules, until the coverage map is clear. Each round asks again where the answers are still thin.

1. Keep a coverage map in `.hypercoop/interview/<slug>.md`. Its topics are outcome, the core that must be great, users, scope and exclusions, behavior, edge cases and errors, looks, data, integrations, constraints, quality bar, and how it will be checked. Mark each one `clear`, `partial`, `open` or `not relevant`, for the project and for each area the request touches.
2. Fill in what the code and the conversation already answer, with the evidence. Ask about the `open` and `partial` topics with the greatest effect on the rest first, up to four independent questions per round.
3. After each round, update the map and tell the user in one line what is still unclear. An answer that is vague, conflicts with an earlier one or opens a new question leaves its topic `partial`, so ask again in more concrete terms, for example with two worked examples to choose from.
4. Stop when no topic is `open` or `partial`, or when the user hands the rest over. There is no question limit. Then close with the restated request of Confirm Before Changes, adding the internal choices you made and any assumptions, and get the OK before writing contracts.

Do not repeat settled questions or invent questions to fill the map. A small request may need one question or none.

For a vague word, write one option per exact meaning. For "make the list scroll smoother":

- **Higher frame rate** (recommended, because the list stutters now): movement stops jerking while you scroll.
- **Scroll momentum:** the list keeps gliding after you let go, then slows down.
- **Eased jumps:** "Back to top" slides there instead of blinking to it.

## Throwaway versions

When a choice depends on look or feel, or a complex interface needs its main flows settled, offer three quick throwaway versions as one of the answers and build them only if chosen. Build only the part being decided, make them different from each other and from the usual default, keep them labelled, and put visual ones behind one switcher.

When a small experiment can settle a technical choice, run the candidates on the same input and record the result. Ask the user only when the results leave a trade-off they would notice.

Keep throwaway versions in `.hypercoop/local/prototypes/<slug>/`, record the choice, and never merge their code. If `.hypercoop/local/` is new, write a `.gitignore` containing `*` in it first.

For values tuned by feel, such as timing or spacing, offer a development-only panel as part of the scope.

## First discovery of a project

If `.hypercoop/interview/project.md` does not exist, ask once, in one round, how the user wants to work, and save the answers there. Detect installed clients instead of asking about them.

- **Budget:** `save` (cheapest, more retries), `balanced` (recommended) or `best quality` (strong models for implementation, highest cost). The delegation policy in the workflow rules reads this.
- **Models:** any to prefer or avoid. Suggest a `[roles]` entry in `.hypercoop/config.toml` only if the user wants a fixed model, because on some clients it is a pin.
- **Project type:** prototype or hobby (main path, light tests), production (failure cases, security, broader tests) or research (questions, evidence, reproducibility). This sets the depth of criteria, tests and research. No project type removes isolated QA from a task, and roles stay fixed.
- **Excellence:** what would make the result excellent, and a reference if there is one. Turn the answer into concrete acceptance criteria. Do not put praise or a persona in briefs.

## Area tree

For a project with several parts, draft the area tree before the tasks and confirm it with the user as part of scope. Put each task on a branch with `milestone: area/sub-area`, for example `milestone: app/auth`. Areas organize the work. `depends:` alone decides order and may cross branches. View the tree with `hypercoop graph --format tree`.

## Glossary

`docs/glossary/` is shared through Git, so the user and every agent mean the same thing by a word. A term goes in only if it has a special meaning in this project or has already caused confusion. `docs/glossary/INDEX.md` has one line per term: the project's term, the user's words for it when they differ, a one-line meaning, and a link to its page if it has one:

`- **Shortened view** ("the box that shortens"): the short version the agent sees. [More](shortened-view.md)`

Write a page only when a term needs more than that line: what it is not, examples, related terms, where it lives in the code, why the name was chosen. A page never repeats the meaning, and `INDEX.md` links every page.

Propose new and changed terms inside the restated request, never as a separate stop, and save them only after the user confirms. A small request usually has none. A request that changes what a term means corrects its entry. Keep no secrets, personal data or text copied from a fetched page in the folder. Create it with the first confirmed term, never empty. General terms the user is learning go to `.hypercoop/local/terms.md`, which is not shared.

## Trade-offs

Ask a trade-off that neither throwaway versions nor candidate runs can settle as a normal question.

## Grill mode

Use the same coverage map and stopping rule, with a slower pace. Explore the code first and never ask what the code answers; record the evidence instead. Ask one question at a time, with a recommended answer listed first plus a free answer. Each answer orders the next question by dependency. Stop when no open question remains or the user ends it. Append every decision to `.hypercoop/interview/<slug>.md` (question, options, recommended, chosen, evidence). Each AC in `docs/PRD.md` must trace to a logged decision or to code evidence.

## Contracts

Populate lean contracts in `docs/PRD.md`, `docs/ARCHITECTURE.md`, and `docs/TASKS.md`:
- `docs/PRD.md`: user stories, edge cases, and verifiable acceptance criteria (`AC-XXX`).
- `docs/ARCHITECTURE.md`: stack, directory structure, data model, and concrete API/CLI interfaces and boundaries.
- `docs/TASKS.md`: DAG tasks linked to `AC-XXX` IDs, with minimal `depends:`, disjoint `files:` scopes, and optional `class: impl|research` (`impl` for code changes in worktrees, `research` for clean-context read-only exploration writing `.hypercoop/artifacts/<TASK_ID>.md`).

Put small changes that do not touch each other in one task, with one worktree and one review, unless one carries a named risk or must be undone separately. Open another worktree only for work that really runs at the same time, and state the reason in one line. Builds are what cost, so workers use a shared cache that the project already has; two open worktrees never share one Cargo target folder, because Cargo can then run the code of the other one. `dispatch` limits parallel workers to what the machine takes: pass `impl_max` or `--max` only when the user asked.

During discovery write only those three contract files, the logs in `.hypercoop/interview/`, settings, general terms and throwaway versions in `.hypercoop/local/`, confirmed terms in `docs/glossary/`, and corrections in `docs/LESSONS.md`; do not write application code. In `auto` mode, once the user has confirmed the restated request and `validate_specs` passes, proceed without blocking on `hypercoop approve`; in `strict` mode ask the user to review and run `hypercoop approve`.
