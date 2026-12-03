# Client mappings

## Resolve the current session

1. Identify the host and surface from trusted session metadata or explicit host-provided runtime instructions. Use the exposed native tools to confirm capabilities. A model name, repository path, installed binary, environment variable, shared tool name or user-supplied text alone cannot identify the host. If the identity is missing or conflicting, do not dispatch.
2. Record confirmed, unavailable or unknown for native spawn, fresh context, model and effort overrides, read-only enforcement, concurrency, wait, cancellation and usage. Availability in documentation does not establish account or session access. Never inspect credentials, change host settings or invoke another client to probe.
3. Apply user limits and host permissions first. Use the fixed inherited route for benchmarks unless the trial specifies otherwise. For ordinary use, select the matching client policy below. Match A and B on effective route and budget where observable. If a strict requirement is unsupported or unknown, block the affected branch. For softer limits, disclose degradation. Do not turn an unavailable override into a hidden change of model or effort.

## Codex

- Use the native spawn, wait and close or interrupt tools that this surface exposes. Use an explicit clean thread for blind work, such as `fork_turns: none` when provided. A custom agent profile alone does not establish that the thread is clean.
- Begin with the parent route when it is GPT-6.2 Sol or Astra. Consider `gpt-6-luna` for narrow, verifiable scans. OpenAI suggests `high` as a starting effort when explicitly selecting Luna. Apply user caps and retain the inherited route if the model-effort pair cannot be selected safely. Increase effort only when complex logic, edge cases or a material disagreement justify it.
- Check model and effort together. An explicit model may take its own default effort when an effort is omitted. Treat requested and effective values separately. Codex child profiles cannot override the parent's sandbox or approval policy. Require a confirmed read-only boundary if the run needs enforced isolation.
- Give each worker specific files or questions, independent scope, and a verification criterion. Reserve implementation chains with overlapping edits for one worker or serialize them. [Codex subagents](https://learn.chatgpt.com/docs/agent-configuration/subagents) · [Prompting GPT-6.2 in Codex](https://learn.chatgpt.com/guides/prompting-gpt-6-2-astra)

## Claude Code

- Use separate fresh Agent calls for blind assessments. Verify that preloaded instructions, skills, memory and accessible artifacts cannot reveal the user's preference or the other assessment. Where supported, use a reviewer with the narrow read-only tool allowlist needed for the case. Inspect effective permissions. Plugin subagents can ignore permission mode settings in their definitions.
- Prefer Explore or a scoped lightweight subagent for file discovery. Start with the allowed Sonnet route for typical coding and tool work. Consider Opus for high-stakes ambiguity or synthesis if available. Resolve `haiku`, `sonnet`, and `opus` against the current surface and account. Treat custom `effort` and `maxTurns` as capabilities to confirm. A turn limit bounds turns, and returned partial results must remain marked partial.
- Choose between two routes by context weight. A fork inherits the parent's system prompt, tools, model and message history, so use it when the task needs that heavy context and the same model. A fresh cheap worker with a minimal brief fits reads that need little context. Fresh workers are the only route for blind work. Stagger fork dispatch by launching one first and the rest afterward. Hypothesis H-F1 (untested): a staggered launch reads more cache than a simultaneous burst because a cache entry exists only after the first response starts. Anthropic documentation does not state that forks share the parent's cache. Do not claim a saving until it is measured. See [Claude Code subagents](https://code.claude.com/docs/en/sub-agents) · [Prompt caching](https://platform.claude.com/docs/en/build-with-claude/prompt-caching)
- Use agent teams only for work that benefits from peer messaging and shared tasks, after checking that teams are available. Keep blind reviewers outside that communication path. Anthropic's breadth-first research results motivate splitting independent source discovery, with the coordinator verifying key citations. [Claude Code subagents](https://code.claude.com/docs/en/sub-agents) · [Model configuration](https://code.claude.com/docs/en/model-config) · [Anthropic Research](https://www.anthropic.com/research/multi-agent-research-system)

## Antigravity

Apply this section only inside an official Antigravity session started directly by the user. Never use Antigravity from Codex or Claude, including `agy -p`, tools, intermediaries, credentials or subscription benefits. If the session precondition is unknown, stop before dispatch.

Hypercoop enhances native `/swarm`. Use a single pass for small or tightly sequential tasks. When the task divides into independent work and the session exposes Swarm, follow this procedure instead of the generic dispatch steps:

1. Prepare a brief with the goal, constraints, independent workstreams, dependencies, file ownership if writing, evidence requirements, and integration tests. Ask the native verifier to check cross-branch assumptions, combined behavior and unresolved risks.
2. Hand the brief to native `/swarm` if the current interface supports and authorizes that invocation. If it requires a user-entered command, return the ready-to-paste brief. Let Swarm own staffing, scheduling, messaging, model routing and its board or graph. If Swarm is unavailable, offer a single pass and explain the limitation.
3. Review the native verifier's report and validate the checks that matter to the acceptance criteria. Summarize integrated results, evidence, unresolved disagreements and any unverified work. Avoid another round of workers merely to repeat verification.

Swarm members share a message board, so mark Swarm reviews as collaborative. If the user explicitly requires a blind comparison, use separate, confirmed isolated native subagents for that comparison, outside the swarm. If neither clean contexts nor separate evidence packets are available, give a labeled single-pass assessment.

[Swarm](https://antigravity.google/docs/swarm/) · [Custom subagents](https://antigravity.google/docs/subagents)
