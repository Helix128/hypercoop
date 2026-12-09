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

Only a human may run `hypercoop approve`. Agents must never run `hypercoop approve` or create, edit, or replace `.hypercoop/approval.toml`.

Escalate to the human only when:
- `strict` mode requires approval,
- a task reaches `escalated` after `max_qa_retries` QA failures,
- a `merge_conflict` cannot be cleanly resolved, or
- a blocking business ambiguity cannot be inferred.
