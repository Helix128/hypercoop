# Shared sessions architecture

## Stack

Rust and JSON over HTTP, with a single-instance server and local SQLite, running on ARM64 or the local machine. The client keeps the existing CLI and MCP. On a deployed host, systemd runs the server under a dedicated user and an HTTPS tunnel such as Cloudflare Tunnel publishes HTTPS to loopback.

## Directory Structure

- `src/session_store.rs` owns state, transactions, and session rules.
- `src/session_server.rs` exposes the API and dashboard and enforces authentication and input limits.
- `src/session_client.rs` owns transport, the repo binding, and local credentials.
- `src/main.rs` and `src/mcp.rs` adapt both usage modes.
- `src/dashboard/` holds `index.html`, `app.css`, and `app.js`, embedded with `include_str!`.
- `tests/sessions_*.rs` verify the protocol, persistence, and coexistence with local mode.

## Data Model

A session has a name unique per server, a normalized remote identity, and a validated snapshot of tasks, dependencies, and the contract fingerprint. The snapshot is fixed; a plan change requires a new session with the updated contracts. Progress marks in TASKS.md are excluded from the fingerprint so integrating a task does not invalidate the binding. Members have host or participant roles and their own credentials. Invitations expire and rotate. The host authenticates with an admin secret provisioned out of band to create sessions. Only digests of high-entropy random secrets are persisted. Client credentials live in private configuration outside the repository.

Contract validation and fingerprinting reuse `contracts.rs`; eligibility and overlap rules reuse `specs.rs`. Session creation supports projects in auto mode. Claims and closes are SQLite transactions. Each claim has a fresh ID that must match on release. Revoking a member invalidates their credential and releases their claims in the same transaction. The server decides eligibility from the snapshot and returns a conflict if the task is already claimed on another machine. A repeated operation by the same holder returns its current state. The host can manually recover abandoned claims.

For the dashboard, `Session` gains `version: u64`, `completed_by` (task to the member who held it when integrated), and `revoked` (up to 64 revoked members without credential digests, leaving the member limit and slot reuse unchanged). `Reservation` gains `client` and `claimed_at` (Unix seconds), and `Session` gains `integrated_at` (task to Unix seconds). Stalled means claimed longer than a threshold the browser derives from the session's median claim duration, with a 45 min floor. All new fields use `#[serde(default)]` so existing state still loads. `view` and `SessionView` are unchanged; the dashboard uses a separate `dashboard(name, token) -> DashboardView` method. `update()` bumps the version after every successful operation and the store exposes `version(name)`. A repeated idempotent claim also bumps the version and emits an event with no visible change, which is accepted.

Merge authority stays in Git and its QA. The integrator reviews and integrates through a Git PR or the local QA flow, then runs `hypercoop session complete T001 --commit SHA --integration-ref refs/heads/main --qa-passed` to declare that QA passed. The CLI verifies the SHA is reachable from the configured integration ref. The server authorizes the host, records the SHA, and closes idempotently. A merge made offline can be recorded when the server returns.

## API/CLI Contracts

- `hypercoop serve --listen 127.0.0.1:8787` starts the API and dashboard. `GET /api/health` returns availability only.
- Versioned API under `/api/v1` with operations to create, join, list eligible tasks, claim, release, record integration, rotate the invitation, and revoke a member. Writes check authentication and role. The API limits join attempts and input size. Only the client sends credentials over HTTPS to the remote hostname.
- CLI: `session create`, `session join`, `session leave`, `session dashboard`, and host operations to close, rotate, and revoke. With an active binding, `ready`, `claim`, and `release` use the remote session. A shared claim returns the holder and task ID. The participant works on a local branch and hands off to the integrator through Git. Shared mode names the backend in its responses so the client can tell a remote claim from a local assignment. Local mode keeps its worktrees and current behavior.
- MCP keeps its local tools and uses the bound session to read or claim remote work. When create or join is invoked over MCP, the tool returns the interactive command without secrets. The human runs it in their terminal, and MCP detects the repo binding on its next call. The shareable invitation contains server, name, and key. Entry uses hidden terminal input.
- The server stores coordination metadata only. Code, test commands, provider credentials, and Hypercompact references stay in the environments that produced them.

## Subagent configuration

In the second phase, add optional per-client, per-role configuration in `.hypercoop/config.toml`. Models are native Codex or Claude identifiers validated against each client's capabilities. Profile emitters and dispatch consume the same configuration. Model and effort are independent, and dispatch recommendations are distinguished from what the client can apply. AGY keeps its Orchestrator.

## API protection

The origin applies bounded quotas for joins and credentials, with a global limit to keep capacity under abuse. Quota keys use secret digests and their storage has a maximum size with safe behavior when full. Traffic with arbitrary credentials has a global quota. IP headers are not trusted without an explicit trust boundary. Cloudflare WAF is an extra layer whose configuration depends on the account. Tests check cross-session isolation, revocation, and absence of secrets in errors and logs.

## Dashboard

Stack: framework-free HTML, CSS, and JavaScript with no build step, embedded in the binary and served by the same hyper server. The server emits JSON and events only; the browser renders. No new crates; only the `channel` feature of `http-body-util` is enabled for the streaming body. Routes `/`, `/app.css`, `/app.js`, and `/fonts/barlow-condensed-700.woff2` serve assets with `Content-Security-Policy: default-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'`, `X-Content-Type-Options: nosniff`, and `Referrer-Policy: no-referrer`. JS renders text with `textContent` and the graph with DOM-created SVG nodes, never `innerHTML` or `setAttribute('style')`; styling goes through classes or `el.style`. `state` refetches are coalesced to at most one every 2 s so they do not drain the quota shared with the CLI. The graph layout assigns layers by longest path from roots. Visual design follows the Attention Desk direction in `.impeccable/surfaces/src-dashboard-index-html.md` and product context in `PRODUCT.md`: dark only, a ranked "Needs you" queue, the dependency map, and an inspector that overlays the map on narrow widths. Headings and task IDs use Barlow Condensed 700 (SIL OFL), shipped as a Latin-subset WOFF2 in `src/dashboard/fonts/` with its license and served at `/fonts/barlow-condensed-700.woff2`; body text uses the system UI stack. Live changes use scoped view transitions with a reduced-motion fallback and stay marked until seen. Implementation follows Modern Web Guidance for dark mode, color contrast, accessibility, spatial navigation, and element transitions.

Browser authentication:
- `POST /api/v1/dashboard/login` accepts only `application/json` with `{session, token}`. It validates the credential under the `join` limit and responds with `Set-Cookie: hc_dash=<session>:<token>; HttpOnly; Secure; SameSite=Strict; Path=/api/v1/dashboard; Max-Age=43200`. Requiring JSON blocks form-based CSRF. It returns 401 with the same body whether the session is missing or the credential is wrong.
- `POST /api/v1/dashboard/logout` clears the cookie.
- The cookie is accepted only on `GET /api/v1/dashboard/state` and `GET /api/v1/dashboard/events`. Write routes ignore cookies and require Bearer. Every request revalidates the credential against the store.
- The server rejects multiple `Cookie` headers or multiple `hc_dash` values and validates the format `^[a-z0-9-]{1,48}:[0-9a-f]{64}$`. On dashboard routes it uses only the cookie, even if Bearer is also present.
- The cookie holds the member's full credential. This is accepted because it is `HttpOnly`, `SameSite=Strict`, path-scoped, and served under a strict CSP.
- A valid cookie counts against the per-credential quota. Heartbeat and event revalidations query the store without consuming quota. Static assets and `/api/health` count only against the global quota.
- `hypercoop session dashboard` reads the private binding and prints URL, session, and credential to the terminal only.
- Chromium and Firefox treat `127.0.0.1` and `localhost` as secure contexts, so `Secure` works locally. Safari may drop it over HTTP; use the HTTPS tunnel there.

`GET /api/v1/dashboard/state` returns the session view: tasks with dependencies, derived status, holder, client, commit, `claimed_at`, and `integrated_at`; members with name, role, active claims, integrated tasks, and revocation; and the current version. It never returns digests, invitations, or credentials.

Events: after each successful write (create, join, claim, release, complete, rotate, revoke) the server publishes `(session, version)` on a `tokio::sync::broadcast`, and each stream filters for its session. `RecvError::Lagged` triggers a refetch, not a close. `GET /api/v1/dashboard/events` responds with `text/event-stream`, `retry: 3000`, `version` events with no session data, a heartbeat comment every 15 s, and a 10 min maximum lifetime. On each heartbeat or event the stream revalidates the credential and closes if it was revoked. The browser uses `EventSource` and re-reads `state` on a new version. At most 16 streams globally and 4 per credential, with their own semaphore; a new stream past the per-credential cap closes that credential's oldest stream instead of being refused, so a page reload never waits for the dead stream's heartbeat, separate from the 32 CLI and MCP connections. The connection permit is passed into the service as `Arc<Mutex<Option<OwnedSemaphorePermit>>>`. The SSE handler validates the cookie, takes a global SSE slot with `try_acquire` (503 if none), and only then releases the connection permit and extends the 20 s deadline to 10 min via `tokio::select!` with a `watch`. No stream opens without valid authentication. The response type moves from `Full<Bytes>` to a boxed body (`BoxBody`) that covers both cases. SSE responses send `Cache-Control: no-cache` and `X-Accel-Buffering: no` to avoid proxy buffering.

Client per claim: `claim` accepts an optional `client` field of up to 32 characters in `[a-z0-9._-]`. The CLI sends `cli`. MCP stores the normalized `clientInfo.name` from `initialize` in a process-wide `OnceLock` and sends it with each claim without changing tool schemas. Normalizing means lowercasing, replacing any character outside `[a-z0-9._-]` with `-`, and truncating to 32; empty means none. The client normalizes and the server rejects invalid values with 400. Without a value the server stores `unknown`. A new client against an old server fails on routes and fields, so both upgrade together. The model is not recorded, because the agent would have to declare it and spend tokens.
