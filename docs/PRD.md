# Hypercoop shared sessions

## Objective

Let a team coordinate tasks from several computers, through the CLI or their agent, using a Hypercoop server on a host the team can reach (for example a small ARM64 board) or on a local machine.

## Scope

A host creates a session with a readable name and generates an invitation. Teammates join from other machines and share task state. Each participant uses their own clone, credentials, and local tools. A deployment uses its own hostname, such as `https://<your-server>`, with Cloudflare Tunnel forwarding to `127.0.0.1:8787` on the server host. Docs, tests, and commits use example hostnames only.

The server root serves a read-only, live dashboard of the session: task board, dependency graph, and members.

## Out of Scope

Write actions from the dashboard, token and cost analytics, an activity timeline, agent-declared models, LAN discovery, managed hosting, multiple replicas, running agents or commands on the server host, file sync, and remote merges.

## User Stories

- As a host, I want to create a session with a simple name and share an invitation I can renew.
- As a teammate, I want to paste the invitation outside the chat and claim a task from my agent or the CLI.
- As an integrator, I want to control which changes land and record the integrated commit before dependents unlock.
- As a member, I want to keep my branch if the server goes down or I have to hand a task back.
- As a member, I want to open the server in a browser, sign in with my credential, and watch the task board, dependency graph, and members of my session update live.
- As a host, I want to see which client each member uses without the agent spending tokens to report it.

## Edge Cases

Two users claim the same task. The server restarts mid-operation. An invitation expires or is revoked. The clone belongs to another repo or its contracts differ from the snapshot. The server is unreachable. A member loses their credential or abandons a claim. The host tries to close a task without verifying the integrated result. An open dashboard loses its connection or its member is revoked. Many open dashboards compete with CLI claims. A member name or task title contains HTML.

## Acceptance Criteria

- AC-001: An authenticated host creates a session with a readable name, repo, and validated plan snapshot. A generated, time-limited, revocable invitation lets several teammates join and issues individual credentials. A visitor without credentials can neither read tasks nor create sessions.
- AC-002: Two clients in different clones see the same state. A race for the same task yields one claim and tells the other client who holds it. Only the holder or the host can release it. State and claims survive a restart.
- AC-003: The client confirms repo and plan version when using a session. Local mode keeps working. On connection loss it warns, without creating a fallback local claim or losing the branch.
- AC-004: CLI and MCP can create, join, list, claim, and release. Secrets are entered or shown to the human outside the chat and are excluded from MCP results and logs. The host can rotate invitations and revoke a member.
- AC-005: The host records the integrated result per task, referencing a commit verified through the repo's QA and integration flow. Only then do its dependents unlock. The coordination API has no remote execution.
- AC-006: The deployed server serves a health check without internal details and an authenticated API behind an HTTPS tunnel such as Cloudflare Tunnel. Two clients run the join, collision, release, and integration walkthrough. Persistence is verified after a restart, and local work continues through an outage.

- AC-007: In a second phase, a project can configure model and effort per subagent role for Codex and Claude independently. Hypercoop shows the selection in dispatch and applies it through native profiles where the client supports it. Without configuration it keeps current values. Antigravity keeps its Orchestrator and current flow.

- AC-008: The API limits join attempts and authenticated requests without trusting arbitrary IP headers, keeps memory bounded, and never leaks data across sessions. Secrets do not appear in error responses or logs. Revocation invalidates requests started after the transaction commits. Tests cover abuse, isolation, and revocation.

- AC-009: The API lives under `/api/v1` and health under `/api/health`. The `/v1` and `/health` routes no longer exist. CLI, MCP, tests, and docs use the new routes, and local mode is unaffected.

- AC-010: A member signs in to the dashboard with their credential, or with a single-use ticket (AC-014), and receives an `HttpOnly`, `Secure`, `SameSite=Strict` cookie with a bounded lifetime. The cookie only authorizes dashboard reads and its event stream; every write requires `Authorization: Bearer`. Sign-in shares the `join` attempt limit. Every request revalidates the credential, and revocation closes that member's open streams. `hypercoop session dashboard` shows the member's URL, session, and credential in the terminal only, never through MCP. The dashboard works on `http://127.0.0.1` in Chromium and Firefox, and behind the HTTPS tunnel in any browser.

- AC-011: The root `/` serves a read-only dashboard, embedded in the binary, following the approved design brief. It shows the task board by status (blocked, ready, claimed, integrated) with holder, client, and commit; an SVG dependency graph colored by status; and members with role, active claims, integrated tasks (those they held when integrated), and revoked members. Selecting a task reveals its dependencies, the tasks it unlocks, whether it lies on the critical path (longest remaining chain), its description, class, acceptance criteria IDs, files, holder, client, commit, and time in its current state. The dashboard makes ready-but-unclaimed tasks, critical-path blockers, member load, and stalled claims impossible to miss. Labels use plain language rather than internal jargon. It exposes only the signed-in member's session. User-supplied text renders as text, served under a strict CSP with no inline scripts. It meets WCAG 2.2 AA for contrast, keyboard use, and reduced motion.

- AC-012: The dashboard updates through Server-Sent Events, without polling. Each committed change to a session emits an event carrying only its version, and the browser re-reads state through the API. Streams have global and per-credential caps, a periodic heartbeat, and a maximum lifetime with reconnection, and they do not consume the capacity reserved for CLI and MCP. The stream is verified through an HTTPS tunnel on the deployed server.

- AC-013: On claim, the server records the member's client: `cli` from the CLI, and the `clientInfo` name from the MCP handshake from the MCP, with bounded length and characters. MCP tools gain no new parameters, so recording costs no agent tokens.

- AC-014: After a successful `session create` or `session join`, the CLI opens the member's dashboard already signed in, by default. It mints a single-use sign-in ticket valid for 60 seconds and opens the browser at `<server>/#ticket=<ticket>`. The ticket sits in the URL fragment, so it is never sent to the server in a request, and it is cleared from the address bar before the page does anything else. The dashboard exchanges it for the normal cookie, under the `join` attempt limit. In this flow the credential itself never appears in a URL, in standard output, or in MCP results. The ticket is visible in the browser launcher's arguments for at most its 60-second life, and single use and expiry are the mitigation. If no browser can be opened, the CLI writes the link as AC-015 describes. `--no-browser` skips the step. An expired, reused, or unknown ticket fails like a wrong credential.

- AC-015: Creating and joining a session is as easy as asking the agent. The `session_create` and `session_join` MCP tools perform the action themselves when the human has put the secret in a private file, and return no secret: only the session name, whether the dashboard opened, and, for create, the path of the private file holding the invitation. The admin token defaults to `admin-token` and the invitation key to `invitation` in the `hypercoop` directory of the user's config; the CLI accepts `--secret-file <path>` for the same purpose. A secret file must be a regular file readable only by its owner and contain only the secret, and its secret is only ever sent to a server origin the human has trusted, either with `hypercoop session trust <origin>` or by approving it through the client's own prompt as AC-016 describes (loopback origins are always trusted), so a tool call cannot send it elsewhere without the human. Without a secret file, the tools and CLI fall back to the hidden terminal prompt or the returned command. The invitation of a created session is written to a private file, not to standard output, when no terminal is present. Opening the browser tries each launcher in turn, waits briefly for its exit status, and falls through to the next one when it fails, so a launcher that cannot show a window never counts as success. If none works, the link is written to the terminal device when there is one and to standard error otherwise, and the command still succeeds.

- AC-016: The human can approve a new server from inside the agent chat, with no command to type. When `session_create` or `session_join` meets an origin that is neither loopback nor trusted, and the MCP client supports elicitation, the tool asks the human through the client to approve that exact origin, shown as ASCII; the prompt appears only when a valid secret file exists, and its text never includes tool arguments. Only an explicit accept adds it to the trusted servers and continues; decline, cancel, a timeout, a closed connection, or a client without form elicitation returns a tool error that names the origin and the `hypercoop session trust <origin>` command. The model cannot approve for the human: no MCP tool takes an approval argument or adds a trusted origin, and the approval travels only through the client's own prompt. An approved origin is written with the same owner-only checks as `session trust`, and an origin that is not https is never offered for approval. While the prompt is pending, other requests except `ping` get a busy error.
