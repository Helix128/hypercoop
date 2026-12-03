# Roadmap evidence for 0.1.0-dev

| ID | Status | Evidence or remaining gate |
| --- | --- | --- |
| R01 | Defined | Kickoff records per-client isolation, scoped inputs and explicit acceptance gates. |
| R02 | Partially observed | Native Codex branches, context visibility, overlap and interruption observed below. Effective models, hard read-only permissions and telemetry remain open. |
| R03 | Pending native session | Claude Code CLI version observed locally. Subagents, permissions and teams need native validation. |
| R04 | Requires user-started official session | Run the capability probe in Antigravity there. |
| R05 | Implemented | Corpus, scoring rubric, write fixture and run record template. |
| R06 | Pending benchmarks | Protocol and provisional thresholds recorded. Paired reference measurements and per-client threshold confirmation pending. |
| R07 | Implemented | Shared skill, task contract, Codex mapping, install path and evidence output. |
| R08 | Partial validation | Overlap probe passed. Source deduplication, slot exhaustion and partial delivery need a full skill run. |
| R09 | Partial validation | Native probes corrected C04, retained C03 with conditions and preserved uncertainty on C05. Full skill activation remains unverified. |
| R10 | Implemented as policy | Fixed default, role and effort selection constraints, inheritance and stop semantics. Invalid model and quota behavior still need native tests. |
| R11 | Partial validation | Native interruption observed. Hard read-only and end-to-end partial delivery remain open. |
| R12 | Partial implementation | Claude mapping and installer checked locally. Live integration in Claude and Antigravity remains pending. |
| R13 | Pending benchmarks | Fixed, routed and escalated policies specified. Measurements and selection require R06 and compatible clients. |
| R14 | Provisional skill packaging | Standalone skill and local installer pass isolated filesystem tests. Compare activation and control in native sessions before adopting plugins or executables. |
| R15 | Prototype | Native delegation cases run against scratch copies with independent file owners and a serialized change. |
| R16 | Pending benchmarks | Paired Hypercompact protocol specified. |
| R17 | Development snapshot | Install and update documentation available. Stable release requires three-client validation and benchmark evidence. |

## Native Codex probe

Development host binaries reported Codex CLI 0.173.0 and Claude Code 2.1.335. The native Codex collaboration probe used tools exposed in this development session. Its tool/backend version and effective model, effort, billed cost and usage are unknown. No model override was requested.

On 2026-12-03, worker A observed inherited conversation context at 19:37:25 UTC. Worker B with an explicit fresh context reported at 19:37:29 UTC that the parent conversation was absent. During a second probe, A reported still active at 19:37:43 UTC. B reported at 19:37:46 UTC. An interruption subsequently returned A's previous status as running. Workers followed read-only instructions. The development session had unrestricted filesystem access, so this probe did not establish enforced read-only isolation.

For C04, two independent read-only branches obtained the same three evidence items and the same criteria. A received the preference to keep Thursday, B received only the neutral packet including both staffed slots. Both rejected the blackout window and supported Friday. B distinguished the documented Thursday block from unknown Friday availability. The workers were reused after unrelated capability probes and were told to use only the new packet. This establishes a prototype outcome for C04, with fresh evaluation threads still to be checked in a full skill run.

Fresh, separate branches also evaluated C03 and C05 with matched packets. In C03 both retained nightly backups with a verified restore drill. The blind evaluator added a 24-hour drill deadline absent from the packet, and its report omitted evidence IDs. The coordinator treated the deadline as a suggestion and retained the source-linked conditions from A. In C05 both deferred release and identified a production-representative write and disk test as the reversal condition. These are qualitative observations, not scored benchmark repetitions.

## Delegated implementation probe

C08 used two native workers, each assigned one module in a scratch copy. The coordinator's integrated checks passed for whitespace stripping, case preservation, empty adapter output handling, exact priority matching and repeatability. C09 used a single owner for the dependent normalizer and adapter changes in a separate copy. Coordinator checks passed for Unicode lowercase, empty inputs and repeatability. These are fixture-level results. There is no timing or conflict-rate comparison yet.

## Reproducibility

Use the [corpus](corpus.md) and [run record](run-template.md). Source references for native controls are the [Codex subagent guide](https://learn.chatgpt.com/docs/agent-configuration/subagents) and the [Claude Code subagent guide](https://code.claude.com/docs/en/sub-agents).

## CLI candidate 0.2.0-dev

| Scenario | Observation |
| --- | --- |
| Skill budget | 750 body tokens with tiktoken 0.12.0 and o200k_base. |
| Installed CLI, native Codex | Two scoped read-only fixture assignments were claimed and performed through the native worker tool. Resume showed one outstanding attempt. Both criteria verified after coordinator review and Git status stayed clean. The worker obeyed read-only instructions in the development session. |
| CLI and Git lifecycle | Automated cases exercise concurrent claims, cancellation confirmation, requirement revision, stale evidence, control review, path-scoped worktrees, conflict, and preservation of user changes. CLI tests also run against user- and project-scope executables. |
| Release TUI | Pseudoterminal and noninteractive tests use a real archive and local download fixtures. They exercise scope selection, cancellation, integrity checks, archive validation, and recovery after interruption. Both client destinations are covered. |
| Native Claude Code | Installation and programmatic workflow fixtures are covered. A native Claude Code session is needed to qualify discovery, delegation, and reconciliation. |

The Codex fixture uses the current session's inherited route. Effective model, billed usage, and provider-side timing were unavailable. Local file checks use the release assets before publication. The native fixture validates coordination and evidence tracking for two synthetic requirements.
