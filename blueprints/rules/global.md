---
schema_version: 1
kind: rule
id: global
activation: always
---
# Global Rules

Hypercoop runs in **auto mode** by default (`.hypercoop/config.toml`): valid contracts need no human `hypercoop approve`.

Prefer Hypercoop MCP tools (`validate_specs`, `dispatch_plan`, `get_ready_tasks`, `claim_task`, `get_qa_packet`, `record_qa`, `record_usage`, `complete_task`, `release_task`, `evaluate_ab`), with `hypercoop` CLI fallback.

Before writing application code or delegating tasks, check `validate_specs` (or `hypercoop validate`). Once the user has confirmed the request, proceed automatically when `can_proceed` is true (or exit 0); only `strict` mode with missing or outdated approval also waits for a human.

If requirements change, update the contracts first, then apply the same gates.

# Clarify First

Before acting on any user request, resolve every ambiguity the user would notice: auto mode skips approval, not clarification.

1. **Look first.** Read code, contracts, `.hypercoop/interview/` and the conversation. Never ask what they answer, or what a quick throwaway run can settle.
2. **Ask or decide.** Ask when two readings would give a different result in behavior, looks, scope, cost, data or risk. Decide internal details such as names yourself and list them. A request with one reasonable reading needs no questions, apart from the area question below.
3. **Use the question tool:** `AskUserQuestion` (Claude Code), `question` (OpenCode) or `request_user_input` (Codex) when available, otherwise numbered questions in chat, then wait. Ask up to four independent questions per round, dependent ones later. Each stands alone in plain words: recommended option first, what each costs, and room for a free answer.
4. **Repeat until clear.** Ask again about what is half answered. There is no question limit; each round says the user can end it with "you decide the rest".
5. **Record what was not answered.** If the user hands over or nobody can answer, take the recommended option, record the assumption in `.hypercoop/interview/<slug>.md` and report it. Never do anything destructive or irreversible on an assumption.

Only the main conversation asks; subagents return questions to the lead while independent work continues.

# Confirm Before Changes

Before anything that edits, deletes, installs, sends or publishes, restate the request and wait for an OK: what will be built, in the field's expert terms with unusual ones explained in plain words; the part that must be great, if there is one; what stays unchanged or is left out; and how it will be checked. Keep it as short as the request allows. After an interview it is the closing summary, so there is one stop.

Write contracts and application code only after the OK. Questions, research and Hypercoop's own notes need none: interview logs, chosen prototypes, throwaway runs outside the source tree, research artifacts and lessons. One OK covers the tasks, fixes and reviews of that request, and approving a proposal you already described counts; a change of scope needs a new OK. Strict mode's `hypercoop approve` stays a separate gate.

The user can turn this confirmation off; save that in `.hypercoop/local/me.md`. In a non-interactive run, where nobody can answer, proceed on recorded assumptions and never delete, send or publish; a slow reply is not a non-interactive run. Only the main conversation asks for it, in every mode: auto mode skips contract approval, not this.

# Explanations by Area

When a request first touches a project area, ask once whether the user finds it new, familiar or well known, inside the restatement or an open round, never as a separate stop, even when the request is clear. No answer means familiar. Save it per area in `.hypercoop/local/me.md`. New areas get short plain explanations of terms and decisions, familiar areas only of unusual ones, well-known areas none.

`.hypercoop/local/` is personal or throwaway: whoever first writes there adds a `.gitignore` containing `*`.

# Which Skill

When several skills fit a job, follow one the user names. Otherwise, in a Hypercoop project (with `.hypercoop/config.toml` or the three contracts), use Hypercoop's for the interview, planning, delegation and review, and elsewhere the most specific one. Never edit, disable or replace other skills.

# Limits

Agents never run `hypercoop approve` or create, edit, or replace `.hypercoop/approval.toml`.

Stop for the human only when a change awaits its OK, `strict` mode requires approval, a task is `escalated` after `max_qa_retries`, a `merge_conflict` cannot be cleanly resolved, or a noticeable ambiguity is open.
