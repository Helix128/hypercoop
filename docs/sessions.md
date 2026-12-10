# Shared sessions

`hypercoop serve` runs a small HTTP server with two jobs:

- **See your own work.** Run it on your machine and open the dashboard in a browser to follow the task graph, what is in progress, and what is ready next, without reading `docs/TASKS.md` or JSON output.
- **Work with other people.** Host it where your team can reach it. Everyone links their clone to the same session, claims tasks through the server so two people never take the same one, and watches the same live dashboard.

Shared sessions coordinate task state, not source files or remote execution. Each participant needs a separate clone of the same repository, matching validated contracts and an `origin` remote identifying that repository. The session snapshots the plan; create a new session if the plan changes. Existing local mode continues when no session is linked.

## Do it from your agent chat

Serving, creating or joining a session, and the task loop can all be driven from your agent chat, so you only touch a terminal for the secret prompts:

- **Serve.** Ask the agent to start the server. It can create the admin token file without printing it (`umask 077; openssl rand -hex 32 > <file>`), run `hypercoop serve` in the background, and check `/api/health`.
- **Create or join.** Ask the agent to create or join a session. It calls the `session_create` or `session_join` MCP tool, which returns the exact command and never handles a secret. Run that command in a terminal, then type the admin token or invitation key at the hidden prompt. The prompt and the invitation key use the terminal device directly rather than standard output, so they never enter the conversation. The command needs a real terminal; a shell without one, including an agent's background shell, fails with "No such device or address".
- **Work.** Once the clone is linked, ask the agent to claim, release, and list ready tasks; the `get_ready_tasks`, `claim_task`, and `release_task` MCP tools use the session.
- **Dashboard.** `hypercoop session dashboard` prints your credential to standard output, so run it yourself in a terminal rather than through the agent.

The sections below show the underlying commands.

## Run the server

Run the server with a persistent database and an admin token file containing a high-entropy secret, such as the output of `openssl rand -hex 32` (64 lowercase hexadecimal characters):

```sh
hypercoop serve --listen 127.0.0.1:8787 --db sessions.sqlite --admin-token-file /path/to/admin-token
```

`--listen` defaults to `127.0.0.1:8787` and `--db` to `sessions.sqlite`. The server only listens on loopback. Check it with `curl --fail http://127.0.0.1:8787/api/health`.

## Use it on your own

With the server above running, link your clone to a session on it. Plain HTTP is fine here because the server is on your machine:

```sh
hypercoop session create --server http://127.0.0.1:8787 --name my-project --owner Me
hypercoop session dashboard
```

Enter the admin token at the hidden prompt. After a successful `create` or `join`, the CLI opens your browser on the dashboard already signed in, using a single-use ticket that expires after 60 seconds. The ticket travels in the URL fragment, so the server never receives it in a request, and the page removes it from the address bar immediately. Your credential never appears in that URL or in the command's output. If no browser can be opened, the link is written to the terminal only. Pass `--no-browser` to skip this step. To sign in manually, `session dashboard` prints the dashboard address, the session name, and your credential. Open the address, `http://127.0.0.1:8787/`, and sign in with the session name and credential. From then on, `ready`, `claim`, `release`, and the MCP tools in this clone go through the session, and the dashboard updates as you work. You can ignore the invitation key unless you later invite someone.

## Collaborate with a team

To share a session, the server must be reachable by everyone over HTTPS. Plain HTTP is accepted only from loopback clients. The recommended setup is a Cloudflare Tunnel whose origin is `http://127.0.0.1:8787` on the server itself; see the [systemd service example](#systemd-service-example). Restrict local access to the origin: it trusts the tunnel and does not authenticate the proxy separately. Configure the tunnel hostname to route to that origin and test `/api/health` through HTTPS. Never expose the origin directly to the network.

From the host's clone, run the following in a terminal. Enter the admin token at the hidden prompt, then share the displayed server, name and invitation key privately with participants; invitations expire.

```sh
hypercoop session create --server https://<your-server> --name <session-name> --owner Host
```

From each participant's clone, use the same server and name, with a distinct owner. Enter the invitation key at the hidden prompt:

```sh
hypercoop session join --server https://<your-server> --name <session-name> --owner Alice
hypercoop ready --json
hypercoop claim T001 --json
hypercoop release T001
```

After `join`, the browser opens on your dashboard signed in, as described above; add `--no-browser` to `create` or `join` to prevent it. An expired or reused ticket fails like a wrong credential, and you can still sign in with the credential from `session dashboard`.

`ready`, `claim`, and `release` now use shared state. MCP tools use the same linked session; MCP create and join return a terminal command so secrets stay outside agent conversations. Credentials are stored in private user configuration outside the repo. `hypercoop session leave` removes the local link; it does not release a server reservation. Release first or ask the host to recover it.

The host can run `hypercoop session rotate` to invalidate the previous invitation and display a new one privately. To revoke a member, run `hypercoop session revoke MEMBER_ID`; this invalidates the member credential and releases their reservations. A participant can obtain their member ID via `hypercoop ready --json` and provide it to the host. Revocation and invitation rotation are distinct operations.

## Dashboard

The server's root page is a read-only dashboard for the linked session. Each member signs in with their own credential: run `hypercoop session dashboard` in your linked clone and paste the session name and credential into the sign-in form. The credential is the same one the CLI uses, so keep it out of chats and agent prompts. Signing in sets a cookie that lasts 12 hours and is only sent to the dashboard's own API; signing out removes it.

The dashboard shows:

- **Needs you:** a ranked list of what deserves attention, each with its reason: stalled claims, ready tasks the finish waits on, in-progress work on the critical path, and ready tasks nobody has claimed.
- **Team:** each member's role, current load, completed tasks, and the client they work from.
- **Map:** the task graph from left to right, with the critical path drawn as a thick trunk. Select a task to dim everything except what it waits on and what it unlocks. On narrow screens, use the "Earlier tasks" and "Later tasks" buttons to page through columns.
- **Board:** the same tasks in Blocked, Ready, In progress, and Integrated columns.
- **Inspector:** a task's description, status and time in state, holder and client, what it waits on and unlocks, its acceptance criteria IDs, and the files it touches.

Changes arrive live over Server-Sent Events, with no polling, and stay marked until you hover, focus, or select them. The dashboard cannot change anything: claims, releases, and completions still go through the CLI or MCP tools.

Each credential can keep up to 4 live dashboard streams open, for example one per tab or screen. Opening another closes that credential's oldest stream, so reloading a page never waits for its previous connection to time out. Revoking a member closes their streams and signs them out.

## Upgrades

The client and server upgrade together. The HTTP API lives under `/api/v1`, and the health check is `/api/health`; releases before the dashboard used `/v1` and `/health`, which are gone. A newer client cannot talk to an older server, and an older client cannot talk to a newer one. Upgrade the server and every participant's `hypercoop` binary at the same time, then create a new session if the plan changed.

## Git integration and recovery

A shared claim coordinates ownership but does not create a worktree or branch. Create a local branch, commit and share it through your normal Git workflow. If the server becomes unreachable, the command fails without silently claiming locally. Keep working on the branch; reconnect and inspect shared state before continuing coordination. The host may release an abandoned reservation with `hypercoop release T001`.

After review and QA pass, the host integrates the commit into the local integration ref, then records it:

```sh
hypercoop session complete T001 --commit <integrated-sha> --integration-ref refs/heads/main --qa-passed
```

`--qa-passed` is the host's declaration that QA passed. The CLI checks that the commit is reachable from the supplied integration ref; only a recorded completion unlocks dependent tasks. If disconnected after merging, record the integrated commit after connectivity returns.

## systemd service example

Install the binary (an ARM64 build for a board such as a Raspberry Pi, or the build for your host) at `/usr/local/bin/hypercoop`, provision the admin token as a root-readable file at `/etc/hypercoop/admin-token`, and configure Cloudflare Tunnel separately. A systemd unit can keep the database persistent while limiting service privileges:

```ini
[Unit]
Description=Hypercoop shared sessions
After=network.target

[Service]
DynamicUser=yes
StateDirectory=hypercoop
LoadCredential=admin-token:/etc/hypercoop/admin-token
WorkingDirectory=/var/lib/hypercoop
ExecStart=/usr/local/bin/hypercoop serve --listen 127.0.0.1:8787 --db sessions.sqlite --admin-token-file %d/admin-token
Restart=on-failure

[Install]
WantedBy=multi-user.target
```

Install the unit as `hypercoop.service`, then `sudo systemctl daemon-reload` and `sudo systemctl enable --now hypercoop`. Check `systemctl status hypercoop` and `curl --fail http://127.0.0.1:8787/api/health` on the host. Restart with `sudo systemctl restart hypercoop`; retain the state directory and token across restarts. Protect and back up the SQLite database and token according to the operator's environment.

## Deployment checklist

Checks to perform on your own deployment:

- Confirm the binary and service start on the host, and the public HTTPS hostname reaches the intended loopback origin. Check health locally and from outside.
- From two clones, create and join a session, compare ready tasks, race to claim one task, verify one winner and the reported owner, then release it.
- Restart the service while a reservation exists and confirm the reservation persists. Stop the service while a participant has committed local work; verify a claim fails closed and the branch and commit remain intact. Restart and inspect state.
- Review, test and integrate the participant's commit, record completion with `--qa-passed`, and verify the dependent task becomes ready on both clients.
- Rotate the invitation, verify the old invitation fails, revoke a participant by member ID, and confirm their credential no longer works and their reservation is freed.
- Sign in to the dashboard through the public HTTPS hostname. Claim a task from another clone and confirm the dashboard updates within a few seconds without reloading, which shows the event stream passes through the tunnel unbuffered. Revoke a member with the dashboard open and confirm their page returns to sign-in.
