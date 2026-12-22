# Hypercoop workflows

[Documentation](README.md) · [Setup](setup.md) · [Shared sessions](sessions.md)

Release `v1.0.0` includes discovery, task planning, review, integration, and the three named skills below. After upgrading from an earlier release, run `hypercoop init` again for your client to install them. They are instructions your coding agent loads. They do not add CLI subcommands or replace native slash commands. Ask for a skill by its full name in chat. The interview and contracts skill, formerly `discovery`, is now `hypercoop-discovery`, so it does not collide with other skills of that name. `hypercoop init --force` removes the old copy if you never edited it, and tells you about it when run without `--force`.

## From ready to runnable

Open the project with `hypercoop dashboard` or ask the agent to open the local board. Start with Ready or Needs you. Each build task should describe an outcome you can try, the smallest write scope that delivers it, and the acceptance check. If the first runnable result needs several tightly coupled changes, keep one owner for that slice.

Create a `class: research` task when an unknown changes a concrete decision. State the question in the title or acceptance criteria, timebox the investigation, and write the conclusion, primary source links, limits and next check in `.hypercoop/artifacts/<TASK_ID>.md`. Add it to `depends:` only if the build must wait for the decision.

Use separate worktrees for independent writers. File overlap, directory overlap, and unscoped implementation claims constrain concurrency. Ship a small tested increment, then revisit the plan. Read the [research and comparisons](research/local-delivery.md) for the origin and limits of these defaults.

## Interview before building

Your agent asks before it builds whenever your request can be read in two ways that would give you a different result. It reads the code first, asks up to four questions at a time with a recommended option, and keeps going until nothing is unclear. A request with one reasonable reading gets no questions. Internal details, such as function names, are its own decision.

There is no question limit. Answer "you decide the rest" to stop at any point. The agent then takes its recommended options and lists them as assumptions in `.hypercoop/interview/<slug>.md`.

Claude Code and OpenCode show the questions in a dialog. Codex shows a dialog in Plan mode and otherwise asks in chat. These are instructions to the agent, so `hypercoop validate` does not check for open questions.

The first discovery of a project also asks about budget, preferred models, project type and what would make the result excellent. The answers are in `.hypercoop/interview/project.md`. Edit or delete that file to change them.

## Confirmation, prototypes and lessons

Before it edits, deletes, installs, sends or publishes anything, your agent restates what it will build, what it leaves alone and how it will check the result, then waits for your OK. One OK covers that request; a change of scope asks again. Questions and research run directly. To turn the confirmation off, tell the agent; it saves the choice in `.hypercoop/local/me.md`. That folder is ignored by Git.

When a choice depends on how something looks or feels, the agent can offer three throwaway versions to compare. They live in `.hypercoop/local/prototypes/` and are never merged.

When a request first touches an area of your project, the agent asks whether it is new, familiar or well known to you, and explains accordingly.

If you correct something likely to come up again, the lead agent adds a line to `docs/LESSONS.md`. Commit it like any file so your team gets it. An uncommitted change to it does not block integration or a research task.

## Grill Me

This is the same interview, one question at a time. You can also ask `hypercoop-discovery` to use grill mode. Discovery records choices and evidence in `.hypercoop/interview/<slug>.md`. Keep credentials out of answers.

> Use hypercoop-grill-me to challenge the design of our API rate limit. Ask me one question at a time and recommend an answer.

Start here when a design choice can change the implementation. For example, should two API keys on one account share a quota? The answer determines the storage key and which tests belong in the plan. Resolve that decision before moving to the next one.

## Teamwork

> Use hypercoop-teamwork to implement account-level rate limits, test HTTP 429 responses, and update the guide. Have a separate reviewer check the result.

Choose this for an end-to-end feature. The coordinator checks the requirements, plans dependencies, and hands each completed task to an independent reviewer. Your client controls access to tools and workers. Hypercoop never starts another AI client.

## Swarm

> Use hypercoop-swarm on the validated plan. Run independent work in parallel within the available budget. Report what must wait.

Choose this when the tasks are already defined. The coordinator checks `hypercoop dispatch` and `hypercoop ready` before assigning work. Overlapping files or a dependency chain can reduce the plan to one worker and a reviewer. If independent review is unavailable, keep the task open for review.

## Background subagents

Some clients, such as OpenCode, run subagents in the background. The lead starts every worker of a wave in one batch, does not sleep or poll, and waits for the client's completion notice. To continue a failed task, it resumes the same child session with the QA findings, unless the audit asked for a [step up](#model-and-effort-choice). It gives each worker its claimed worktree path.

## Model and effort choice

The lead agent chooses a model and effort for each task and starts low: a small model for search and mechanical edits, a standard one for implementation and its review. `hypercoop dispatch` prints these starting points and the accepted reasons to go above them.

A step up needs evidence. `hypercoop record-qa` returns `step_up: true` on the second failed review, or earlier when only one attempt is left. The lead then starts a fresh worker one step up in the same worktree. A disputed verdict or a named risk, such as a data migration, also counts. The next task starts low again. A budget saved in the [first interview](#interview-before-building) changes only where implementation starts: `save` uses a small model for fully specified work and `best quality` uses a strong one.

Record why with `hypercoop record-usage T001 --model <name> --effort high --reason "second failed review"`, and read it back with `hypercoop usage --task T001`. To fix a model for a role instead, see [Model and effort per role](setup.md#model-and-effort-per-role).

## Rate limit example

The `hypercoop-discovery` skill writes numbered, testable criteria to `docs/PRD.md` and the interface choices to `docs/ARCHITECTURE.md`. The following excerpt from `docs/TASKS.md` assumes those three criteria already exist.

```text
- [ ] T001: Pick a limiter and serve an observable HTTP 429 in the test route | depends: T004 | accepts: AC-001 | files: src/limiter.rs
- [ ] T002: Wire limiter into middleware | depends: T001 | accepts: AC-002 | files: src/middleware.rs
- [ ] T003: Document limits in the API guide | depends: - | accepts: AC-003 | files: docs/api.md
- [ ] T004: Check which existing limiter supports the test clock and record the choice | depends: - | accepts: AC-001 | class: research
```

Run `hypercoop validate` to check the task graph and acceptance references. In strict mode only a human can approve the contracts. In auto mode, valid contracts proceed once you have confirmed the request.

Run `hypercoop dispatch` to see which tasks can run concurrently. T003 can use a separate worktree while T004 investigates the clock requirement. T001 starts once the decision is available. T002 then reuses T001's integrated implementation. The client may impose tighter limits than the plan recommends.

## Challenge a change

Add `| boost: 2` to an implementation task for up to two independent challenge rounds. The allowed range is 1 to 3. A challenger supplies an executable reproduction or test. Stop when a round finds no new failing evidence. Inspect `boost_tasks` in `hypercoop dispatch --json`.

## Inspect the graph

Add `| milestone: API` to group related tasks, or a path such as `| milestone: app/auth/login` to place them on a branch of the project's area tree. `hypercoop graph --format tree` prints that tree with progress for each area. Dependencies still decide the order of work and may cross areas. Run `hypercoop graph --edges depends,files,ac,state` for Mermaid output with dependencies, shared files, shared criteria, and status labels. The default shows dependencies only. In the [dashboard](sessions.md#dashboard), toggle edges and select a task for details. A value of `n/d` means the session lacks that data.

## Review and integration

```mermaid
flowchart LR
    Spec["PRD + TASKS\n(validated)"] --> Disp["dispatch"]
    Disp --> Work["workers\n(one worktree each)"]
    Work --> QA["QA packet:\ncriteria + diff only"]
    QA -- "fail, up to max_qa_retries" --> Work
    QA -- "pass" --> Gate{"git merge-tree\n+ optional test cmd"}
    Gate -- "clean" --> Main["merge to main,\ncheck off task"]
    Gate -- "conflict or red" --> Work
```

Use `hypercoop qa-packet T001` for the reviewer. Check the acceptance criteria and test hints. Provide the actual diff or research artifact alongside the packet. A diff summary alone is insufficient. Include the exact test command and its output. Explain skipped, ignored, or mocked checks in the PRD before accepting them. Give the reviewer a clean context without the worker’s conversation. Record the verdict with `hypercoop record-qa`. Failed reviews return to the same worker, or to a fresh one after a [step up](#model-and-effort-choice), until the configured retry limit triggers escalation.

After a pass, use `hypercoop complete T001 --test-cmd 'cargo test'` for a Rust project. Substitute the project’s own test command. For worktree changes, Hypercoop checks the proposed merge with `git merge-tree` and runs the supplied command in a temporary worktree before updating `main`. Omitting the command skips that test step.

At each wave boundary, write completed work, decisions, risks, and next steps to `.hypercoop/handoff/wave-N.md`. Start the next wave from that file.

## Decisions and usage

Use `hypercoop ab-eval --save` to record a comparison of two positions judged in both presentation orders. A verdict that flips becomes a tie. Record measured costs and tokens with `hypercoop record-usage` and inspect the totals with `hypercoop usage` or `hypercoop status`.

See the [architecture](../ARCHITECTURE.md) for the CLI and MCP interfaces.
