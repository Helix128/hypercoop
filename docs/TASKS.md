# Shared sessions implementation

## Tasks

- [x] T001: Implement SQLite state, membership, invitations, and claim and close transactions with race and restart tests | depends: - | accepts: AC-001, AC-002, AC-005 | files: Cargo.toml, Cargo.lock, src/lib.rs, src/session_store.rs, tests/sessions_store.rs
- [x] T002: Expose an authenticated HTTP API with health, input controls, and permission tests | depends: T001 | accepts: AC-001, AC-002, AC-005, AC-006 | files: Cargo.toml, Cargo.lock, src/lib.rs, src/session_server.rs, tests/sessions_http.rs
- [x] T003: Implement the client and local binding with repo identity, plan fingerprint, and disconnect handling | depends: T002 | accepts: AC-002, AC-003, AC-004 | files: Cargo.toml, Cargo.lock, src/lib.rs, src/session_client.rs, tests/sessions_client.rs
- [x] T004: Integrate serve and session operations into the CLI with private invitation handling and commit-based close | depends: T003 | accepts: AC-003, AC-004, AC-005, AC-006 | files: src/main.rs, tests/sessions_cli.rs
- [x] T005: Integrate shared sessions into MCP and hand secret entry to the secure human flow | depends: T003 | accepts: AC-003, AC-004 | files: src/mcp.rs, tests/sessions_mcp.rs, tests/cli.rs
- [ ] T006: Verify CLI and MCP across two clones, document Git recovery, and run the ARM64 field test, using example hostnames only in docs and tests and driving the e2e test through the client or CLI instead of raw HTTP routes | depends: T004, T005 | accepts: AC-002, AC-003, AC-004, AC-005, AC-006 | files: README.md, docs/sessions.md, tests/sessions_e2e.rs

- [ ] T007: Second phase, configure model and effort per role for Codex and Claude and reflect it in dispatch and native profiles | depends: T014 | accepts: AC-007 | files: src/config.rs, src/dispatch.rs, src/setup.rs, src/emitters/mod.rs, src/emitters/codex.rs, src/emitters/claude.rs, tests/ab_eval_and_dispatch.rs, tests/cli.rs, README.md

- [x] T008: Harden API limits, isolation, and secret handling, with abuse and revocation tests | depends: T002 | accepts: AC-008 | files: src/session_server.rs, src/session_store.rs, tests/sessions_http.rs, tests/sessions_store.rs

- [ ] T009: Move the API to `/api/v1` and health to `/api/health` in server and client, with tests that `/v1` and `/health` return 404 | depends: - | accepts: AC-009 | files: src/session_server.rs, src/session_client.rs, tests/sessions_http.rs
- [ ] T010: Record per-session version, per-claim client, integration author, and revoked members in the store, with a secret-free `dashboard` method and an optional `client` field on the claim route | depends: T009 | accepts: AC-011, AC-013 | files: src/session_store.rs, src/session_server.rs, tests/sessions_store.rs, tests/sessions_http.rs
- [ ] T011: Send the client on claim from the CLI and from MCP via `clientInfo` without changing tool schemas, and add `session dashboard` to show URL, session, and credential in the terminal only | depends: T010 | accepts: AC-010, AC-013 | files: src/session_client.rs, src/main.rs, src/mcp.rs, tests/sessions_client.rs, tests/sessions_mcp.rs
- [ ] T012: Add cookie sign-in, dashboard state, SSE stream with broadcast, caps, and revocation close to the server, and serve static assets under CSP | depends: T010 | accepts: AC-010, AC-011, AC-012 | files: Cargo.toml, Cargo.lock, src/session_server.rs, src/dashboard/index.html, src/dashboard/app.css, src/dashboard/app.js, tests/sessions_dashboard.rs
- [ ] T013: Build the read-only dashboard with task board, SVG graph, and members following the approved design brief | depends: T012 | accepts: AC-011, AC-012 | files: src/dashboard/index.html, src/dashboard/app.css, src/dashboard/app.js
- [ ] T014: Document the dashboard, redeploy on the host, and verify sign-in, SSE, and revocation through Cloudflare Tunnel, noting that client and server upgrade together | depends: T006, T011, T013 | accepts: AC-009, AC-010, AC-011, AC-012, AC-013 | files: README.md, docs/sessions.md
