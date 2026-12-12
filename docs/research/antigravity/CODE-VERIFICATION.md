# T005 proposals verified against Hypercoop code (hypercoop `main` at the time, 2026-12-12)

Facts from a read-only Haiku scan; the load-bearing ones (marked *) were re-checked by grep by the lead.

| Proposal (T005) | Verdict | Evidence | Cost class | Plan |
|---|---|---|---|---|
| Test-evidence rule in qa-auditor | Confirmed missing* | blueprints/agents/qa-auditor.md:14-29 requires exact test command + outcome only; no mock/skip rule | blueprint | AC-036 / T066 |
| Grill mode | Confirmed: discovery.md already does 3-4 question rounds, no one-at-a-time, no log | blueprints/skills/discovery.md:13; no ask-user tool in code | blueprint | AC-037 / T066 |
| Wave handoff file | Confirmed missing: waves are computed, never stored | src/state.rs:380-381 compute_waves; no handoff file | blueprint | AC-038 / T066 |
| Boost rounds attribute | Corrected: needs parser change; unknown fields are rejected* | src/specs.rs:152 "unexpected field; expected files:, class:, or subtasks:" | Rust | AC-040 / T067, T068 |
| Milestone lanes | Needs new optional field (user chose it) | src/specs.rs:39-48 Task has no milestone | Rust | AC-039 / T067 |
| Graph visualization | Corrected: exists only in the `serve` dashboard, no CLI graph* | src/dashboard/index.html:121, app.js:667-789 (drawEdges :758); no mermaid/dot/ascii in src/ | Rust + JS | AC-041, AC-042 / T069-T071 |
| `hypercoop session progress` | Confirmed | src/main.rs:1778, session_client.rs:338 | n/a | reused only by dashboard |
| Config caps | Confirmed | src/config.rs:147 max_qa_retries, :150 impl_max_parallel, :152 research_max_parallel | n/a | none |
| Swarm monitor / stall check | Corrected: no runtime wave loop exists in Rust (loop lives in workflow rules) | state.rs computes waves only; progress timestamps live in session_store.rs | Rust | deferred |
| Swarm board (board.jsonl) | Confirmed missing, no store | no board code found | Rust | deferred (user scoped out) |
| Per-client emission | Confirmed | src/emitters/{claude,codex,agy}.rs | n/a | blueprints flow through emitters |
