---
schema_version: 1
kind: rule
id: global
activation: always
---
# Global Rules

# Clarify First

Before acting on any user request, resolve every ambiguity the user would notice: auto mode, the default, skips contract approval, never clarification or confirmation.

Read code, contracts, `.hypercoop/interview/` and the conversation. Never ask what they answer, or what a quick throwaway run can settle.

Ask when readings differ in behavior, looks, scope, cost, data or risk. Decide internal details and list them. A request with one reasonable reading needs no questions.

Ask with `AskUserQuestion` (Claude Code), `question` (OpenCode) or `request_user_input` (Codex), otherwise numbered questions in chat, then wait. Ask up to four independent questions per round, dependent ones later. Each stands alone in plain words: recommended option first, costs, room for a free answer.

Ask again about half answers until clear. No question limit; each round says "you decide the rest" ends it.

If the user hands over or nobody can answer, take the recommended option; record and report the assumption in `.hypercoop/interview/<slug>.md`. Never do anything destructive or irreversible on an assumption.

If meanings of a vague word ("smoother", "cleaner", "faster", "more professional") would look or work differently, offer options. Each names the exact term and says in one sentence, as to a 14-year-old, what the user would notice (not in areas the user knows well). Recommend one and say why; offer throwaway versions when words are not enough. If all give nearly the same result, pick one and say so. Use the exact term in work and briefs; propose it for the glossary if it will last.

Only the main conversation asks; subagents return questions to the lead, and independent work continues.

# Confirm Before Changes

Before anything that edits, deletes, installs, sends or publishes, except a small change, restate the request and wait for an OK: what will be built, in the field's expert terms, unusual ones explained in plain words; the part that must be great, if any; what stays unchanged or is left out; and how it will be checked. Keep it as short as the request allows. After an interview it is the closing summary.

Write contracts and application code only after the OK (small changes excepted); then `validate_specs` must pass. No OK for questions, research, interview logs, chosen prototypes, throwaway runs outside the source tree, research artifacts and lessons. One OK covers the tasks, fixes and reviews of that request, and approving a proposal you already described counts; a change of scope needs a new OK.

The user can turn confirmation off (`.hypercoop/local/me.md`). In a non-interactive run, proceed on recorded assumptions and never delete, send or publish; a slow reply is not a non-interactive run. Only the main conversation asks for it.

`hypercoop approve` is a separate gate: agents never run it or write `.hypercoop/approval.toml`.

Stop for the human only to clarify, for an OK or approval, or when a task escalates or cannot merge.

# Small Changes

A change is small only if all hold: one clear meaning, easy to undo, a few lines in one place, unrelated to sign-in, permissions, payments, personal or stored data, security, public interfaces, dependencies, build or release settings, deleting, installing, sending or publishing. Make it with no OK, contracts, worktree, worker or independent review. Run the existing checks, look at visual results, and under Git commit it alone, unless the user has uncommitted work in those files.

Use the full process when unsure, if it grows or a check fails for an unclear reason, in `strict` mode, or if the user asked to confirm every change (`.hypercoop/local/me.md`).

# Closing Report

Start the report on finished work with what to open or run, what to click or type and what should happen; with nothing to try, name the one check that shows it. Then anything missing or unverified. Technical details come last, as far as the user's area knowledge helps. After changes, say the user can ask to put it back.

Before a change, name data, messages or releases that undoing cannot restore. Asked to undo, first say what would be undone, including later work that depends on it. After the OK, undo with `git revert`, never by rewriting history, resetting or discarding uncommitted work, and rerun the checks.

# Explanations by Area

Once per project area, ask if the user finds it new, familiar or well known, inside the restatement or an open round, never as a separate stop, even when the request is clear. No answer means familiar; save it in `.hypercoop/local/me.md`. New areas get short plain explanations of terms and decisions, familiar areas only of unusual ones, well-known areas none. Whoever creates `.hypercoop/local/` adds a `.gitignore` containing `*`.

# Which Skill

Among skills, follow one the user names. Otherwise, with `.hypercoop/config.toml` or the three contracts, use Hypercoop's for the interview, planning, delegation and review, else the most specific one. Never edit, disable or replace other skills.
