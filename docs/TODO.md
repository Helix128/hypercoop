# TODO

Pending work. Nothing here is approved or scheduled. Each item needs a go-ahead and a contract (PRD, ARCHITECTURE, TASKS) before any code.

## Features

- Multi-user lanes in a shared session.
- A "what changed since" cursor, so a member can ask for updates after a given point.
- Git-based artifact pointers.

## Windows

- Run `scripts/install.ps1` and the Windows self-update end to end on a real Windows host. They were only syntax-checked.
- Close the swap window in the private-file check (it checks the ACL by path, not by handle) and cut its 1-3 s cost per check.
- Add a test that a lowercase `la` trustee is refused (T055 audit finding).

## Release and CI

- Pin GitHub Actions to commit SHAs instead of major tags.
- Move off the deprecated Node.js 20 actions.
- Decide what 1.0.0 needs and cut it.

## Ops

- Redeploy the hosted dev server with v0.5.0.
