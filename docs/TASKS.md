# Shared sessions implementation

## Tasks

- [x] T001: Implement SQLite state, membership, invitations, and claim and close transactions with race and restart tests | depends: - | accepts: AC-001, AC-002, AC-005 | files: Cargo.toml, Cargo.lock, src/lib.rs, src/session_store.rs, tests/sessions_store.rs
- [x] T002: Expose an authenticated HTTP API with health, input controls, and permission tests | depends: T001 | accepts: AC-001, AC-002, AC-005, AC-006 | files: Cargo.toml, Cargo.lock, src/lib.rs, src/session_server.rs, tests/sessions_http.rs
- [x] T003: Implement the client and local binding with repo identity, plan fingerprint, and disconnect handling | depends: T002 | accepts: AC-002, AC-003, AC-004 | files: Cargo.toml, Cargo.lock, src/lib.rs, src/session_client.rs, tests/sessions_client.rs
- [x] T004: Integrate serve and session operations into the CLI with private invitation handling and commit-based close | depends: T003 | accepts: AC-003, AC-004, AC-005, AC-006 | files: src/main.rs, tests/sessions_cli.rs
- [x] T005: Integrate shared sessions into MCP and hand secret entry to the secure human flow | depends: T003 | accepts: AC-003, AC-004 | files: src/mcp.rs, tests/sessions_mcp.rs, tests/cli.rs
- [x] T006: Verify CLI and MCP across two clones, document Git recovery, and verify an ARM64 build, using example hostnames only in docs and tests and driving the e2e test through the client or CLI instead of raw HTTP routes | depends: T004, T005 | accepts: AC-002, AC-003, AC-004, AC-005 | files: README.md, docs/sessions.md, tests/sessions_e2e.rs

- [ ] T007: Second phase, configure model and effort per role for Codex and Claude and reflect it in dispatch and native profiles | depends: T014 | accepts: AC-007 | files: src/config.rs, src/dispatch.rs, src/setup.rs, src/emitters/mod.rs, src/emitters/codex.rs, src/emitters/claude.rs, tests/ab_eval_and_dispatch.rs, tests/cli.rs, README.md

- [x] T008: Harden API limits, isolation, and secret handling, with abuse and revocation tests | depends: T002 | accepts: AC-008 | files: src/session_server.rs, src/session_store.rs, tests/sessions_http.rs, tests/sessions_store.rs

- [x] T009: Move the API to `/api/v1` and health to `/api/health` in server and client, with tests that `/v1` and `/health` return 404 | depends: - | accepts: AC-009 | files: src/session_server.rs, src/session_client.rs, tests/sessions_http.rs
- [x] T010: Record per-session version, per-claim client and claim time, integration time, integration author, and revoked members in the store, with a secret-free `dashboard` method and an optional `client` field on the claim route | depends: T009 | accepts: AC-011, AC-013 | files: src/session_store.rs, src/session_server.rs, tests/sessions_store.rs, tests/sessions_http.rs
- [x] T011: Send the client on claim from the CLI and from MCP via `clientInfo` without changing tool schemas, and add `session dashboard` to show URL, session, and credential in the terminal only | depends: T010 | accepts: AC-010, AC-013 | files: src/session_client.rs, src/main.rs, src/mcp.rs, tests/sessions_client.rs, tests/sessions_mcp.rs
- [x] T012: Add cookie sign-in, dashboard state, SSE stream with broadcast, caps, and revocation close to the server, and serve static assets under CSP | depends: T010 | accepts: AC-010, AC-011, AC-012 | files: Cargo.toml, Cargo.lock, src/session_server.rs, src/dashboard/index.html, src/dashboard/app.css, src/dashboard/app.js, src/dashboard/fonts/barlow-condensed-700.woff2, src/dashboard/fonts/OFL.txt, tests/sessions_dashboard.rs
- [x] T013: Build the read-only Attention Desk dashboard (needs-you queue, team load, dependency map, status board, task inspector) following PRODUCT.md, the surface brief, and Modern Web Guidance, then run the Impeccable detector and finish review | depends: T012 | accepts: AC-011, AC-012 | files: src/dashboard/index.html, src/dashboard/app.css, src/dashboard/app.js, DESIGN.md
- [x] T014: Document the dashboard, redeploy the server, and verify sign-in, SSE, and revocation through an HTTPS tunnel, run the join, claim race, release, and integration walkthrough, noting that client and server upgrade together | depends: T006, T011, T013 | accepts: AC-006, AC-009, AC-010, AC-011, AC-012, AC-013 | files: README.md, docs/sessions.md
- [ ] T015: Add single-use dashboard sign-in tickets: server ticket route and ticket login, fragment handling in the dashboard, and automatic browser sign-in after `session create` and `session join` with a `--no-browser` flag, with expiry, reuse, quota, and no-secret-in-stdout tests, and document it | depends: T014 | accepts: AC-010, AC-014 | files: src/session_server.rs, src/session_client.rs, src/main.rs, src/dashboard/app.js, tests/sessions_http.rs, tests/sessions_dashboard.rs, tests/sessions_client.rs, tests/sessions_cli.rs, docs/sessions.md, README.md

## Deployment notes

To verify a deployment, run the server as a dedicated user service on loopback, check the origin and public hostname, run the walkthrough, and restart the server to confirm persistence. Check that the host can revoke a member and that teammates keep their branches during a simulated outage.
