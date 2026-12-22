# Shared sessions

[Documentation](README.md) · [Setup](setup.md) · [Platform support](#platform-support)

Team sessions are optional, and the local workflow needs none of this. Use `hypercoop serve` to follow work or coordinate a team over HTTPS. The dashboard is read-only for ordinary members. Hosts have additional controls. Everyone can see the task graph, current claims, and work ready to start. For local CLI work you can skip the server.

Each participant needs a separate clone, matching validated contracts, and an `origin` remote that identifies the same repository. The server manages task reservations and progress. Each clone runs its own agents and Git operations.

**Keep one session per repository and team.** [Revise the plan](#revise-the-plan) when the scope changes. Create a new session only for a different repository or team. A session persists until the server operator removes it through the [admin dashboard](#admin-dashboard).

## Ask your agent

Ask “Join a session on https://coop.example.org for this project” or “Create a session on https://coop.example.org”. The agent calls `session_connect` with the project root, action and server. Keep the agent running on the machine with your browser. In the local form, verify the project and exact server address before entering the session name, your display name and the invitation key (join) or server admin token (create, Linux only). Never enter the key in chat. Cancel if the address is unfamiliar.

In a project that is not linked to a session, `session_connect` is the only session tool the MCP server lists. Once the server has seen a linked project, either its working directory or the `root` of a tool call, it also lists `session_create`, `session_join`, `session_plan` and `session_progress`, and tells the client that the tool list changed. It notices a link made through the local form at the next tool call, normally `action=status`. Hidden tools still work when called by name. If your client does not refresh its tool list or has no browser, run `hypercoop session create`, `join`, `plan` or `progress` in a terminal. `hypercoop session --help` lists every session, server and admin command.

The form waits up to three minutes. The listener closes before remote login, on cancellation or on timeout. Closing an unused tab requests cancellation when the browser can deliver it. After submission the client can finish even if you close the tab. On success, open the signed-in dashboard. After creation the invitation is saved to `<config>/hypercoop/last-invitation`. Share it privately. If you cancel or the form expires, ask the agent to start again. The agent can check `session_connect` with `action=status` and the same root in the same MCP process. The form does not grant permanent trust to the server. See the [local connection service](../src/session_connect.rs) and [MCP tools](../src/mcp.rs).

### Existing private files

For automation with private files, use `session_create` or `session_join`, by name if your client does not list them yet, or `hypercoop session create|join --secret-file <path>` from a terminal. Configure these once:

1. **Create:** save the admin token in `<config>/hypercoop/admin-token`, where `<config>` is `$XDG_CONFIG_HOME` or `~/.config`. Make the directory and file private: `mkdir -p -m 700 ~/.config/hypercoop`, then `umask 077` and write the token there (mode 600). Run `hypercoop session trust <your-server>` once so Hypercoop is allowed to send the token to that server.
2. **Join:** save the invitation key you received in `<config>/hypercoop/invitation` (mode 600) and, if the server is not on your machine, run `hypercoop session trust <your-server>` once.

Loopback servers (`127.0.0.1`, `[::1]`, `localhost`) are always trusted. Any other server must use HTTPS and be listed in `<config>/hypercoop/trusted-servers`, one origin per line. Blank lines and `#` comments are allowed; one malformed line makes Hypercoop ignore the whole file and refuse. If the server is not trusted yet and your MCP client supports form elicitation (protocol 2025-06-18 or later), the tool asks you through the client's own prompt to approve that exact HTTPS origin; the prompt appears only when a valid secret file exists, and it shows only the origin. Only an explicit accept adds the origin to `trusted-servers` and continues. Decline, cancel, no answer within 120 seconds, or a client without elicitation ends in an error naming the origin and the `hypercoop session trust <origin>` command to run instead. While the prompt is open, Hypercoop answers no other requests. The agent cannot approve for you: no tool or argument adds a trusted server, and the approval only travels through the client's prompt. Instead of the default file you can also tell the agent a path: both tools accept a `secret_file` argument, and the CLI accepts `--secret-file <path>`.

Hypercoop refuses a secret file, or a `trusted-servers` file, that is a symbolic link, is not a regular file, is not owned by you, is readable by anyone else, is larger than 4096 bytes (64 KiB for `trusted-servers`), or does not contain only the secret. On these failures the tool returns an error that names the problem, never the content; it does not fall back to asking for the secret in chat. It falls back to returning the terminal command only when no secret file exists at all. On Windows the same rules apply through ACLs (see [Platform support](#platform-support)).

The invitation created by the tool is written to `<config>/hypercoop/last-invitation` (mode 600) and only the path is shown. Open the file yourself and share its contents privately; invitations expire. After the action succeeds, the browser opens on your dashboard already signed in.

Be clear about what this protects. The trusted-servers list stops a tool call or a prompt injection that reaches the agent through MCP from making Hypercoop send your token to a server of its choosing. It does not stop an agent that can write files: an agent with file-write access can edit `trusted-servers`, or read your secret files directly. Only give file-write access to an agent you trust with those secrets. The approval prompt is only as good as your reading of it: a client configured to auto-accept prompts defeats the check, so approve only an origin you recognize.

Serving and the task loop can be driven the same way:

- **Serve.** Ask the agent to start the server. It can create the admin token file without printing it (`umask 077; openssl rand -hex 32 > <file>`), run `hypercoop serve` in the background, and check `/api/health`.
- **Work.** Once the clone is linked, ask the agent to claim, release, and list ready tasks; the `get_ready_tasks`, `claim_task`, and `release_task` MCP tools use the session. `session_progress` reports progress on a task you hold (see [Progress](#progress)).
- **Plan.** Ask the agent to preview or push a plan revision with the `session_plan` tool (see [Revise the plan](#revise-the-plan)).
- **Dashboard.** `hypercoop session dashboard` prints your credential to standard output, so run it yourself in a terminal rather than through the agent.

Without a secret file, the tools return the exact `hypercoop session create|join` command. Run it in a terminal and type the secret at the hidden prompt. The prompt uses the terminal device directly, so the secret never enters the conversation. With no terminal and no `--secret-file`, the command fails.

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

Enter the admin token at the hidden prompt, or pass `--secret-file <path>` to read it from a private file. After a successful `create` or `join`, the CLI opens your browser on the dashboard already signed in, using a single-use ticket that expires after 60 seconds. The ticket travels in the URL fragment, so the server never receives it in a request, and the page removes it from the address bar immediately. Your credential never appears in that URL or in the command's output. The CLI tries `wslview`, `explorer.exe` (under WSL only), `xdg-open`, and `open` in turn (or only the program named in `HYPERCOOP_BROWSER`), waiting up to 3 seconds for each and moving on when one fails. If none works, the link is written to your terminal when there is one and to standard error otherwise, and the command still succeeds. Pass `--no-browser` to skip this step. To sign in manually, `session dashboard` prints the dashboard address, the session name, and your credential. Open the address, `http://127.0.0.1:8787/`, and sign in with the session name and credential. From then on, `ready`, `claim`, `release`, and the MCP tools in this clone go through the session, and the dashboard updates as you work. You can ignore the invitation key unless you later invite someone.

## Collaborate with a team

To share a session, the server must be reachable by everyone over HTTPS. Plain HTTP is accepted only from loopback clients. The recommended setup is a Cloudflare Tunnel whose origin is `http://127.0.0.1:8787` on the server itself; see the [systemd service example](#systemd-service-example). Restrict local access to the origin: it trusts the tunnel and does not authenticate the proxy separately. Configure the tunnel hostname to route to that origin and test `/api/health` through HTTPS. Never expose the origin directly to the network.

From the host's clone, run the following in a terminal. Enter the admin token at the hidden prompt (or use `--secret-file`; run `hypercoop session trust https://<your-server>` first). Share the server, name and invitation key privately with participants; invitations expire. In a terminal the invitation is printed there; without one it is saved to `<config>/hypercoop/last-invitation` and only the path is printed.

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

`ready`, `claim`, and `release` now use shared state. MCP tools use the same linked session; MCP create and join read private secret files, or else return a terminal command, so secrets stay outside agent conversations. Credentials are stored in private user configuration outside the repo. `hypercoop session leave` removes the local link; it does not release a server reservation. Release first or ask the host to recover it.

The host can run `hypercoop session rotate` to invalidate the previous invitation and display a new one privately. To revoke a member, run `hypercoop session revoke MEMBER_ID`; this invalidates the member credential and releases their reservations. A participant can obtain their member ID via `hypercoop ready --json` and provide it to the host. Revocation and invitation rotation are distinct operations.

## Open the dashboard

Run `hypercoop dashboard` in your project, or ask the agent to open the dashboard via `open_dashboard` (optional `root`). The local view uses the project's Markdown contracts and task records and works without a login or a shared server. MCP startup leaves browser tabs closed. The terminal command keeps the board alive until you stop it with Ctrl+C. Pass `--no-browser` to print its loopback URL without opening a browser tab.

For the authenticated shared view, use `hypercoop session open` in the linked project. That command mints a single-use sign-in ticket and opens the browser on it.

The shared command returns the session name, the server origin and `dashboard_opened`. When the dashboard did not open, they also return `reason` and `hint`. The CLI prints the session, server, `dashboard_opened` and `reason` lines to standard output and the hint to standard error. `hypercoop session open` exits with a non-zero status whenever the dashboard did not open. Neither the result nor the output ever contains the ticket, the URL fragment or your credential.

| `reason` | When | Hint |
| --- | --- | --- |
| `not_linked` | The project has no linked session. | Call `session_connect`. |
| `server_unreachable` | The linked server is down and cannot be started. | Start the server, then run `hypercoop session open`. |
| none | A browser could not be started. `dashboard_opened` is `false`. | Run `hypercoop session dashboard` in a terminal, because it prints your credential. |

When the linked server is on loopback and does not answer `/api/health`, Hypercoop starts it from the record that `hypercoop serve` writes on each loopback start to `<config>/hypercoop/local-server.json` (mode 600). The record holds the listen address, the absolute database path and the absolute admin token file path. It never holds the token. Autostart runs only when the record's listen port matches the linked server's port. Without a record, with a different port, or on Windows, the result is `reason: "server_unreachable"`.

The server starts detached as `hypercoop serve` with the recorded listen address, database and token file. Its output is appended to `<db>.log`, for example `sessions.sqlite.log`. Hypercoop waits at most 5 seconds for `/api/health`.

## Dashboard

The server's root page is a dashboard with read-only access for ordinary members for the linked session. Each member signs in with their own credential: run `hypercoop session dashboard` in your linked clone and paste the session name and credential into the sign-in form. The credential is the same one the CLI uses, so keep it out of chats and agent prompts. Signing in sets a cookie that lasts 12 hours and is only sent to the dashboard's own API; signing out removes it.

#### Session host controls

New sessions have five seats including the host. Existing sessions keep their previous capacity of 64. The host can set a limit between current membership and 64. A seat represents a registered membership, including when offline. Clients in separate worktrees of a linked clone share one seat and the same permissions. Give each concurrent editor its own worktree and branch. Joining again from an independent clone uses another seat. See [membership storage](../src/session_store.rs) and [clone binding](../src/session_client.rs).

The host can revoke a member to free their seat and release their claims, or release one claim to let someone else take over. Coordinate first because local edits stay on the original machine. Rotate the invitation to invalidate the old key, then copy the replacement before dismissing it and share it privately. Rotation leaves existing memberships intact. See [host actions](../src/session_server.rs).

The dashboard shows:

- **Needs you:** a ranked list of what deserves attention, each with its reason: stalled claims, ready tasks the finish waits on, in-progress work on the critical path, and ready tasks nobody has claimed.
- **Team:** each member's role, current load, completed tasks, and the client they work from.
- **Tree:** the project, its areas and sub-areas (from each task's `milestone:` path), and their tasks, with completed and total counts per area and what is in progress or ready. Select an area to fold it; select a task to inspect it. Arrow keys, Home, End and Enter work. The dashboard opens here when at least one task has an area and on the Board otherwise, then remembers the view you pick and the folded areas in this browser.
- **Map:** the task graph from left to right, with the critical path drawn as a thick trunk. Select a task to dim everything except what it waits on and what it unlocks. Tasks added or changed in the latest plan revision are marked. See below for the controls.
- **Board:** the same tasks in Ready, In progress, Blocked, and Integrated columns, with search and filters. The local board also shows Ready to integrate after a QA pass.
- **Plan revision:** the header shows the current plan revision; select it to open the revision history.
- **Inspector:** a task's description, status and time in state, holder and client, what it waits on and unlocks, its acceptance criteria IDs, and the files it touches, with its progress bar, note, and a read-only subtask checklist.

Progress appears as a bar on each task in the map, the board, and the inspector, labelled "integrated" for an integrated task, "subtasks n/total" when it is derived from the finished subtasks, and "self-reported" when it is a percent the holder reported. Tasks with no percent show no bar.

Map controls:

- Drag the background to pan; drag a task to move it, and its edges follow. A movement under 4 pixels is a click that selects.
- Zoom with the mouse wheel (or trackpad scroll) from 25% to 400% around the pointer. There is no pinch gesture.
- **Fit** shows the whole graph; **Reset layout** discards your moved nodes.
- With the map focused: arrow keys pan, `+` and `-` zoom, `0` fits.
- Moved nodes are remembered per session in this browser (`localStorage`, no secrets) and never sent to the server. Animations follow the `prefers-reduced-motion` setting.

Changes arrive live over Server-Sent Events, with no polling, and stay marked until you hover, focus, or select them. Claims, completions and local releases run through the CLI or MCP tools. Session hosts can release shared claims using the host controls.

Each credential can keep up to 4 live dashboard streams open, for example one per tab or screen. Opening another closes that credential's oldest stream, so reloading a page never waits for its previous connection to time out. Revoking a member closes their streams and signs them out.

## Admin dashboard

The admin dashboard is for the server owner, the person who holds the admin secret. It lives at `/admin`, is separate from every session, and is not reachable with a member credential or a session dashboard cookie. Use it to see which sessions exist and to delete the ones you no longer need.

Open it with:

```sh
hypercoop admin dashboard [--server <origin>] [--secret-file <path>]
```

`--server` defaults to the server of the session linked in the current clone and is required when none is linked. `--secret-file` defaults to `<config>/hypercoop/admin-token`, the file used by `create`. The same checks apply as for `create`: the file must be private (mode 600) and the server must be trusted (`hypercoop session trust <your-server>`; loopback is always trusted). The browser opens on `/admin` already signed in, or the link is printed if no browser can be started. There is no field to type the admin secret into the page. After a page reload the list still loads while the sign-in cookie lasts (up to an hour), but Delete stays disabled; run `hypercoop admin dashboard` again to delete, because the delete token lives only in page memory.

The page lists every session with its name, repository identity, member count, tasks integrated over total, plan revision, stored size, last activity, and status, and shows the session count and the total database size on disk (the database file plus its `-wal`, `-shm`, and `-journal` files). The list can be sorted by name, size, or last activity and refreshes every 30 seconds while the tab is visible. Status comes from the last successful change to the session (reads and plan previews do not count): `active` within the last 24 hours, `idle` within 7 days, and `dormant` otherwise. A session with no recorded activity is shown as `dormant`, with its last activity as unknown. The size is the stored session state in bytes.

From a terminal:

```sh
hypercoop admin list [--json] [--server <origin>] [--secret-file <path>]
hypercoop admin delete <name> [--server <origin>] [--secret-file <path>]
```

`admin list` prints the same table (last activity as a Unix time), or JSON with `--json`. `admin delete` shows what will be removed and asks you to type the session name on the terminal. It fails when there is no terminal, and no flag skips the confirmation. In the dashboard, Delete opens a panel where you must type the exact session name.

Deleting a session is irreversible. It removes the session, its members, and their credentials in one step and ends that session's open dashboard and event streams within one heartbeat. Create a new session and invitations if the team needs one again.

### Security model

- The admin secret is read only from a private secret file. It never appears in a URL, a log, the page, or the command line.
- The CLI trades the secret for a single-use ticket that expires after 60 seconds. For the browser, the ticket is carried in the URL fragment, so the server never receives it in a request, and the page removes it from the address bar.
- The ticket is exchanged for a cookie that is `HttpOnly`, `Secure`, and `SameSite=Strict`, is limited to the admin path, and lasts at most 1 hour. It authorizes only the admin reads and the delete.
- Delete also requires a per-login CSRF token held in page memory, a matching `Origin` header, a JSON request, and the typed session name.
- Admin responses carry no member credentials, tokens, or invitation material, and are sent with `Cache-Control: no-store`.
- The server writes one line to its standard error for every deletion, with the session name and time and never a secret.

The cookie is `Secure`, so put TLS in front of any server that is not on loopback. Modern browsers also accept it on `http://127.0.0.1` for local testing.

Trust limit: the secret file (mode 600) and the terminal confirmation protect against other users, accidents, and scripted mistakes, such as an agent passing a flag or piping an answer. They do not protect against a process running as the same user, which can read the secret file or drive a pseudo-terminal to answer the prompt. If that boundary matters, run the server and keep its admin secret under a separate account.

Requires a server upgraded to this release: an older server answers 404 on `/admin` and `/api/v1/admin`. See [Upgrades](#upgrades).

## Revise the plan

The plan stays in Git; the session holds the validated snapshot of the host's checkout. When the plan changes, for example at a hackathon where the goal shifts, any active member revises the live plan instead of creating a session:

1. Edit `docs/TASKS.md` (and the PRD and architecture if needed) in your clone.
2. Preview with `hypercoop session plan check`. It sends the plan to the server and lists the added, changed, removed, and released tasks, plus warnings (critical path length before and after, new tasks without `files:`). Nothing is written.
3. Apply with `hypercoop session plan push`. The terminal command reads the live revision when it runs and sends it with the plan, so a push is rejected only if the plan changes between that read and the server's check. Run `check` first to see what you are about to apply. In the agent chat the push is bound to the exact plan and revision that the human approved, so a concurrent change gives a conflict instead of applying something unreviewed.

```sh
hypercoop session plan check [--release-claims] [--json]   # --release-claims: host only
hypercoop session plan push [--release-claims] [--json]
```

A push bumps the plan revision, and the dashboard shows the new revision and keeps a history of the last 50 revisions (revision, time, member, and the added, changed, and removed task IDs). The server applies a revision completely or rejects it whole. It refuses a plan that:

- has duplicate task IDs, a dependency on an unknown task, a task depending on itself, or a dependency cycle;
- removes a task that remaining tasks depend on (the error names the dependents);
- removes or changes an integrated task, or gives one an unfinished dependency. The server's own record of what is integrated decides, so `[x]` marks in your file are ignored for integrated tasks, and marking a task `[x]` that the server has not integrated is rejected;
- removes a claimed task or changes its dependencies, files, class, or criteria, or gives it a dependency that is not yet integrated, unless the host passes `--release-claims`, which releases those claims in the same transaction (releasing other members' claims is host only, and any other member passing it gets an error). A description-only change to a claimed task is allowed;
- adds file scopes that overlap the files of other active claims (this check applies to implementation tasks and skips research tasks);
- has more than 200 tasks, more than 20 subtasks on a task, or is identical to the live plan (a no-op does not bump the revision);
- is based on a stale revision, or belongs to a different repository identity.

Any active member can run `plan check` and `plan push`; revoked members cannot. Only `--release-claims` is host only. Both work even though your checkout differs from the live plan, and after a push the pusher's checkout is the live plan, so other members update theirs from Git. The preview and the push response list every task the push would remove or change, so a stale checkout is visible before it applies. Other members keep working with read-only commands such as `hypercoop ready`, which print a notice when their checkout differs from the live plan. A mutating call (`claim`, `release`, `progress`) fails with an error that names the live revision; update the checkout (pull the pusher's commit with the new contracts) and retry. Claims released by `--release-claims` disappear from their holders, who see it on their next `ready`.

From the agent chat, the `session_plan` MCP tool takes `action` of `check` or `push` and an optional `release_claims`. `check` returns the preview. `push` asks the human to approve through the client's own prompt, which names the session, the revision numbers, and the counts and IDs of added, changed, removed, and released tasks and the warnings. Only an explicit accept applies the revision. If you decline or cancel, or the client has no elicitation support, the tool returns an error that includes the `hypercoop session plan push` command to run in a terminal. A non-host member who asks for `release_claims` gets an error that includes the `hypercoop session plan push --release-claims` command, because only the host can release claims; the host runs it in a terminal. No argument can approve the push.

A server and clients that predate plan revisions cannot read a `TASKS.md` that uses `subtasks:`; upgrade them together (see [Upgrades](#upgrades)).

## Progress

A task line can list subtasks, separated by semicolons (up to 20 texts of at most 200 characters, none containing `|`):

```text
- [ ] T005: Build the login flow | depends: T001 | accepts: AC-004 | files: src/login.rs | subtasks: form; validation; session cookie; error states
```

The holder of a claim reports progress while working:

```sh
hypercoop session progress T005 --subtasks 0,1 --note "validation in review"
hypercoop session progress T006 --percent 40
```

`--subtasks` lists the zero-based indexes of the finished subtasks (0 is the first subtask, so `--subtasks 0,1` marks the first two; the `1,2` in the command's usage line is only a format example) and replaces the earlier list; indexes must be in range. `--percent` (0 to 100) is accepted only for a task with no subtasks. `--note` is at most 140 characters, without control characters. The MCP tool `session_progress` takes `task`, `subtasks_done`, `percent`, and `note`, and uses your live claim. Only the claim holder can report, and only on a claimed task: unclaimed and integrated tasks are rejected.

The server derives the displayed percent. An integrated task is 100. A task with subtasks shows finished subtasks over total. Any other task shows the self-reported percent, or no percent if none was reported; Hypercoop does not invent a number. Progress is self-reported by the holder and labelled that way on the dashboard; only integration is verified. It is cleared when the claim is released, revoked, or completed, and when a plan revision changes the task's subtasks.

## Platform support

| Platform | Support |
| --- | --- |
| Linux (amd64, arm64) | Full: server, admin, and client |
| Windows 11 (amd64) | Client only |
| macOS | Not supported |

Here "admin" means the server operator, who holds the admin secret. The host and client split follows from that:

- **Server operator, Linux only:** `serve`, every `admin` command, and creating a session (`session create`, MCP `session_create`). On Windows these fail before any file or network access, with a non-zero exit and one line naming the command and saying it needs Linux.
- **Client, Linux and Windows:** the local contract workflow (`init`, `validate`, `dispatch`, `ready`, `claim`, `record-qa`, `complete`, `release`, `setup`, `doctor`, `update`), `session join`, `leave`, `dashboard`, `trust`, `plan check`, `plan push`, `progress`, and `session complete`, with the matching MCP tools.
- **By role, not platform:** `session rotate` and `session revoke` need the host role and work from Windows too.

Line endings never change a contract or plan hash, so LF and CRLF checkouts (including Git `autocrlf`) agree across platforms.

### Windows setup

1. Install from PowerShell with `scripts/install.ps1` (checksum-verified), or later with `hypercoop update`. Download the script from the repository first and read it before running it.
2. Install Git for Windows; the Git hooks need it.
3. Join with `hypercoop session join --secret-file <path>`. There is no private terminal prompt on Windows, so `--secret-file` is the only way to give the invitation key. Where there is no terminal device the dashboard link is printed to standard error.
4. Hypercoop keeps credentials, the invitation, and `trusted-servers` under `%USERPROFILE%\.config\hypercoop`.

Private-file rule: a credential or secret file, and its directory, must be owned by you or Administrators, and only you, SYSTEM, and Administrators may have access. Everyone, Users, and Authenticated Users are refused, as are links, reparse points, and volumes without ACLs. Any failure of the check is a refusal, and the message never includes a token or file contents.

Windows caveats:

- Each ACL check starts PowerShell and takes 1 to 3 seconds.
- The check runs by path right after the file is opened, so a small swap window remains if another account can write to the parent directory.
- PowerShell constrained-language mode blocks the check, and Hypercoop fails closed.
- Gate commands run there use `cmd` syntax, not `sh`.

## Upgrades

The client and server upgrade together. The HTTP API lives under `/api/v1`, and the health check is `/api/health`; releases before the dashboard used `/v1` and `/health`, which are gone. A newer client cannot talk to an older server, and an older client cannot talk to a newer one. Upgrade the server and every participant's `hypercoop` binary at the same time, then, if the plan changed, the host revises it (see [Revise the plan](#revise-the-plan)); a new session is not needed. The admin dashboard and `hypercoop admin` commands need the upgraded server: an older one answers 404 on them.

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

Install the unit as `hypercoop.service`, then `sudo systemctl daemon-reload` and `sudo systemctl enable --now hypercoop`. Check `systemctl status hypercoop` and `curl --fail http://127.0.0.1:8787/api/health` on the host. Restart with `sudo systemctl restart hypercoop`; retain the state directory and token across restarts. Protect and back up the SQLite database and token according to the operator's environment. Take backups with the SQLite online backup API (for example `sqlite3 sessions.sqlite ".backup backup.sqlite"`) or copy the database while the service is stopped, and keep them in a private location because they hold membership and task metadata.

### Restore

A restore returns the session to the moment of the backup. Membership credentials are stored in the database, so a member revoked or an invitation rotated after the backup works again once the backup is restored, and later reservations and completions disappear. This is a known limit. Close it before reopening access:

1. Stop the service and keep the public hostname disabled. Restore into a clean state directory with mode 0600 on the database, and check `sqlite3 sessions.sqlite "PRAGMA integrity_check"` returns `ok`.
2. Start the service on loopback with the same admin token file.
3. Reapply every revocation made after the backup and rotate the invitation. Check the member list against your records.
4. Reconcile coordination state with Git: compare reservations and completed tasks with the task branches and `main`, and release or re-record tasks as needed.
5. Verify an authenticated read of a known session from a member clone (for example `hypercoop session plan check`, which requires an active member credential) before re-enabling the public hostname.

## Deployment checklist

Checks to perform on your own deployment:

- Confirm the binary and service start on the host, and the public HTTPS hostname reaches the intended loopback origin. Check health locally and from outside.
- From two clones, create and join a session, compare ready tasks, race to claim one task, verify one winner and the reported owner, then release it.
- Restart the service while a reservation exists and confirm the reservation persists with an authenticated read from a member clone, not only the anonymous health check. Stop the service while a participant has committed local work; verify a claim fails closed and the branch and commit remain intact. Restart and inspect state.
- Review, test and integrate the participant's commit, record completion with `--qa-passed`, and verify the dependent task becomes ready on both clients.
- Rehearse the restore procedure above on a copy of a backup, including a member revoked after the backup.
- Rotate the invitation, verify the old invitation fails, revoke a participant by member ID, and confirm their credential no longer works and their reservation is freed.
- Sign in to the dashboard through the public HTTPS hostname. Claim a task from another clone and confirm the dashboard updates within a few seconds without reloading, which shows the event stream passes through the tunnel unbuffered. Revoke a member with the dashboard open and confirm their page returns to sign-in.
