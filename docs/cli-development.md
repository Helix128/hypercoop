# Hypercoop CLI development and release gates

The office workflow turns an open request into testable requirements, schedules independent native workers, and hands over verifiable software. The skill body has a fixed budget of **750 tokens** using tiktoken 0.12.0 and o200k_base.

## 1. Agree on scope

1. Record the affected user, intended outcome, priorities, constraints, exclusions, and an example of success.
2. Resolve open facts using repository evidence. Ask the user only about decisions that change scope, risk, authority, or acceptance.
3. Give each requirement an observable criterion and a responsible owner. Record assumptions, decisions, and evidence references.
4. Start in read-only mode. Enable local Git implementation only with explicit authorization and effective host isolation. Keep publishing and deploying under their own authorization.

## 2. Connect the client and CLI

1. Resolve the executable from the managed project path, then the user path. Compare its release and schema versions to the skill metadata before dispatching.
2. Import an English structured plan. Reject duplicate IDs, missing dependencies, dependency cycles, and unassigned criteria before persisting it.
3. Save project-bound SQLite state outside the source tree. Protect access and preserve prior decisions and attempts during revision.
4. Use the [workflow reference](../skills/hypercoop/references/workflow.md) for commands and the [client profiles](../skills/hypercoop/references/clients.md) for native behavior.

## 3. Run the virtual office

1. The coordinator assigns work using dependency order, effective client capacity, and the run budget. Reports record per-attempt token, cache and USD usage; optional `tokens` and `usd` limits block new claims once recorded usage reaches them. `dispatch` is a pure advisory function (HC-Dispatch v0) whose constants (`alpha` 1.9, `jaccard` 0.5, `hub` 0.4, class caps) are uncalibrated priors pending H-E3 and H-E4.
2. The analyst validates requirements. The designer records design and migration trade-offs. The implementer works within authorized path scopes. QA runs acceptance and regression checks. The security reviewer examines applicable defenses. The maintainer verifies reproducibility, handoff, and recovery.
3. Claim tasks transactionally. Attach the current attempt to every report. Preserve history on failure, block, retry, cancellation, and revision.
4. Confirm native worker liveness after an interruption before retrying. Preserve the same evidence contract in sequential mode.
5. Compare report evidence against original sources. Record review and acceptance separately. Reject stale evidence after content or requirement changes.

## 4. Integrate authorized changes

1. Capture the base Git revision, approval, and allowed paths. Assign independent worktrees. Serialize changes to shared contracts.
2. Verify each worker revision and path scope. Integrate compatible work locally in a temporary revision and identify that revision for testing.
3. Preserve the user's checkout and block on unresolved conflicts. Accepted commits merge with `git merge-tree --write-tree` (Git 2.40+) outside any checkout; conflicts exit 3 with a structured report. Repeat affected checks on a changed revision.
4. Verify functionality, compatibility, and rollback. Record maintenance ownership, reproducible commands, and residual risks.

## 5. Review security and compliance

1. Inventory data, users, countries, sector, processors, and accountable owners.
2. Select applicable controls and record the official source, version or effective date, evidence type, reviewer, and review date. Track exceptions and decisions.
3. Check defensive behavior with test data, least privilege, static analysis, dependency review, and secret handling as applicable. Associate results with controls and the exact reviewed content.
4. Use [NIST SSDF](https://csrc.nist.gov/pubs/sp/800/218/final) for secure development practices and [ISO/IEC 27001](https://www.iso.org/standard/27001) where the organization has defined an applicable management-system scope. Escalate legal interpretation and certification decisions to qualified reviewers.

## 6. Package and install

1. Build a release archive containing the executable sources, skill and references, installer, and version. Generate the SHA-256 manifest.
2. Preview selection, scope, version, and all affected destinations. Check the archive before extraction and reject unsafe entries.
3. Install one executable per scope and one skill per selected client. Stage files, guard the update with a lock and journal, and recover interrupted installation.
4. Migrate historical managed skills and preserve third-party files. Update compatible components together. Remove the executable after the last managed client is removed and retain run history.
5. Verify direct invocation by absolute path and report a missing PATH entry without editing shell configuration.

## 7. Qualify the release

| Gate | Evidence |
|---|---|
| Skill and CLI contract | Count exactly 750 tokens. Validate invalid plans, cycles, concurrent claims, duplicate reports, recovery, cancellation, and revision. |
| Read-only workflow | Exercise the same requirement in native Codex and Claude sessions. Include a sequential fallback and compare repository state before and after. |
| Installer | Exercise single and dual clients, both scopes, legacy migration, partial uninstall, collisions, symlinks, and interruption. |
| Packaged installer | Automated tests cover the TUI in a pseudoterminal, argument mode, cancellation, checksum rejection, and installation from the release archive. |
| Authorized write workflow | Exercise compatible changes, conflict, stale evidence, incomplete verification, and maintenance handoff. |
| Publication | Record results in the [validation log](benchmarks/status.md). A release owner authorizes publication after required gates pass. |
