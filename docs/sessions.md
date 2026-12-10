# Shared sessions

Shared sessions coordinate task state, not source files or remote execution. Each participant needs a separate clone of the same repository, matching validated contracts and an `origin` remote identifying that repository. The session snapshots the plan; create a new session if the plan changes. Existing local mode continues when no session is linked.

## Start and join

Run the server on a trusted machine with a persistent database and an admin token file containing a high-entropy secret. For local testing, for example:

```sh
hypercoop serve --listen 127.0.0.1:8787 --db sessions.sqlite --admin-token-file /path/to/admin-token
```

The public server must use HTTPS. HTTP is accepted only for loopback clients; the Cloudflare Tunnel origin should be `http://127.0.0.1:8787` on the server itself. Restrict local access to the origin: it trusts the tunnel and does not authenticate the proxy separately. Configure the tunnel hostname to route to that origin and test `/health` through HTTPS. Never expose the origin directly to the network.

From the host's clone, run the following in a terminal. Enter the admin token at the hidden prompt, then share the displayed server, name and invitation key privately with participants; invitations expire.

```sh
hypercoop session create --server https://<your-server> --name demo-team --owner Host
```

From each participant's clone, use the same server and name, with a distinct owner. Enter the invitation key at the hidden prompt:

```sh
hypercoop session join --server https://<your-server> --name demo-team --owner Alice
hypercoop ready --json
hypercoop claim T001 --json
hypercoop release T001
```

`ready`, `claim`, and `release` now use shared state. MCP tools use the same linked session; MCP create and join return a terminal command so secrets stay outside agent conversations. Credentials are stored in private user configuration outside the repo. `hypercoop session leave` removes the local link; it does not release a server reservation. Release first or ask the host to recover it.

The host can run `hypercoop session rotate` to invalidate the previous invitation and display a new one privately. To revoke a member, run `hypercoop session revoke MEMBER_ID`; this invalidates the member credential and releases their reservations. A participant can obtain their member ID via `hypercoop ready --json` and provide it to the host. Revocation and invitation rotation are distinct operations.

## Git integration and recovery

A shared claim coordinates ownership but does not create a worktree or branch. Create a local branch, commit and share it through your normal Git workflow. If the server becomes unreachable, the command fails without silently claiming locally. Keep working on the branch; reconnect and inspect shared state before continuing coordination. The host may release an abandoned reservation with `hypercoop release T001`.

After review and QA pass, the host integrates the commit into the local integration ref, then records it:

```sh
hypercoop session complete T001 --commit <integrated-sha> --integration-ref refs/heads/main --qa-passed
```

`--qa-passed` is the host's declaration that QA passed. The CLI checks that the commit is reachable from the supplied integration ref; only a recorded completion unlocks dependent tasks. If disconnected after merging, record the integrated commit after connectivity returns.

## systemd service example

Install an ARM64 binary at `/usr/local/bin/hypercoop`, provision the admin token as a root-readable file at `/etc/hypercoop/admin-token`, and configure Cloudflare Tunnel separately. A systemd unit can keep the database persistent while limiting service privileges:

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

Install the unit as `hypercoop.service`, then `sudo systemctl daemon-reload` and `sudo systemctl enable --now hypercoop`. Check `systemctl status hypercoop` and `curl --fail http://127.0.0.1:8787/health` on the host. Restart with `sudo systemctl restart hypercoop`; retain the state directory and token across restarts. Protect and back up the SQLite database and token according to the operator's environment.

## Field checklist

These are deployment checks to perform, not results of automated tests:

- Confirm the host is ARM64, the binary and service start, and the public HTTPS hostname reaches the intended loopback origin. Check health locally and from outside.
- From two independent networks and clones, create and join a session, compare ready tasks, race to claim one task, verify one winner and the reported owner, then release it.
- Restart the service while a reservation exists and confirm the reservation persists. Stop the service while a participant has committed local work; verify a claim fails closed and the branch and commit remain intact. Restart and inspect state.
- Review, test and integrate the participant's commit, record completion with `--qa-passed`, and verify the dependent task becomes ready on both clients.
- Rotate the invitation, verify the old invitation fails, revoke a participant by member ID, and confirm their credential no longer works and their reservation is freed.
