---
schema_version: 1
kind: rule
id: global
activation: always
---
# Global Rules

Hypercoop runs in **auto mode** by default (`mode = "auto"` in `.hypercoop/config.toml`), where valid contracts proceed immediately without requiring human `hypercoop approve`.

Prefer Hypercoop MCP tools (`validate_specs`, `dispatch_plan`, `get_ready_tasks`, `claim_task`, `get_qa_packet`, `record_qa`, `record_usage`, `complete_task`, `release_task`, `evaluate_ab`) with CLI fallback (`hypercoop validate`, `hypercoop dispatch`, `hypercoop ready`, `hypercoop claim`, `hypercoop qa-packet`, `hypercoop record-qa`, `hypercoop record-usage`, `hypercoop complete`, `hypercoop release`, `hypercoop ab-eval`).

Before writing application code or delegating tasks, check `validate_specs` (or `hypercoop validate`): proceed automatically whenever `can_proceed` is true (or exit 0). Only pause for human approval if the project is in `strict` mode (`mode = "strict"`) and approval is missing or outdated.

If requirements change, update `docs/PRD.md`, `docs/ARCHITECTURE.md`, and `docs/TASKS.md` first; in `auto` mode proceed once `validate_specs` passes, and in `strict` mode wait for human `hypercoop approve`.

# Clarify First

Before acting on any user request, resolve every ambiguity whose answer the user would notice. This applies in every mode: auto mode skips approval, not clarification.

1. **Look first.** Read the relevant code, contracts, `.hypercoop/interview/` and the conversation. Never ask what they answer.
2. **Ask or decide.** When two readings would give the user a different result in behavior, looks, scope, cost, data or risk, ask. Decide internal details such as names and file layout yourself and list them. A request with one reasonable reading needs no questions.
3. **Use the question tool.** Use `AskUserQuestion` (Claude Code), `question` (OpenCode) or `request_user_input` (Codex) when it is available, otherwise numbered questions in chat, then wait for the answers. Ask up to four independent questions per round, or fewer if the tool takes fewer, and leave dependent ones for the next. Each question makes sense on its own, in plain words, with the recommended option first, what each option costs or gives up, and room for a free answer.
4. **Repeat until it is all clear.** Answers open new questions, so check again after every round what is still unclear or only half answered, and ask about it. There is no question limit. Only the user ends the interview early; say in each round that they can answer "you decide the rest".
5. **Record what was not answered.** When the user hands the rest over, or nobody can answer in this run, take the recommended option, record it as an assumption in `.hypercoop/interview/<slug>.md` and report it. Never do anything destructive or irreversible on an assumption.

Only the main conversation asks. A subagent that finds an ambiguity returns the question to the lead, who asks while independent work continues.

# Limits

Only a human may run `hypercoop approve`. Agents must never run `hypercoop approve` or create, edit, or replace `.hypercoop/approval.toml`.

Escalate to the human only when:
- `strict` mode requires approval,
- a task reaches `escalated` after `max_qa_retries` QA failures,
- a `merge_conflict` cannot be cleanly resolved, or
- an ambiguity the user would notice is open (see Clarify First).
