# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Stack

Framework-free HTML, CSS, and JavaScript with no build step, embedded in the Rust `hypercoop` binary and served by its hyper server at `/`. Data comes from the JSON API under `/api/v1` and live updates from Server-Sent Events. No new crates, no Node toolchain.

## Users

The primary user is the developer or integrator deciding what to build, test or integrate next. They coordinate several teammates who each run an AI coding agent (Claude Code, Codex, Antigravity, OpenCode) or the Hypercoop CLI in their own clone. The dashboard serves them first; teammates use the same read-only view.

## Product Purpose

Hypercoop turns a project's contracts (`docs/PRD.md`, `docs/ARCHITECTURE.md`, `docs/TASKS.md`) into a task graph that agents claim, implement, QA, and integrate. That works locally with no server. Optional team sessions let a whole team coordinate the graph through one. The local dashboard opens on demand for any project. It shows ready work, what needs a decision, what waits for integration and how to verify a task. The shared view adds members and progress. Success is reaching the next runnable check with the evidence and dependencies in view.

## Positioning

The coordination unit is a contract-backed dependency graph with acceptance criteria, not a free-form ticket board. Claims are atomic across machines, integration is gated by Git and isolated QA, and the server never runs code. The dashboard shows that graph as it actually is.

## Operating Context

- Viewed on a normal laptop screen, in a tab the host alt-tabs to between prompts and terminal work.
- Also shown in demos to explain how the team worked.
- Session data is live and small: tens of tasks, a handful of members.
- Served from a deployed host behind an HTTPS tunnel such as Cloudflare Tunnel or from `127.0.0.1` on the host's machine.

## Capabilities and Constraints

- The local board reads the project contracts and task state, with task transitions in the CLI and MCP.
- The local listener binds to loopback without sign-in. Shared sessions use the member's credential and an HttpOnly cookie.
- Views: task board by status (blocked, ready, claimed, integrated) with holder, client, and commit; dependency graph; members with role, active claims, integrated tasks, and revoked members.
- Not in scope yet: token and cost analytics, activity timeline, agent-declared models.
- Strict CSP: no inline scripts or styles, no third-party assets or fonts from CDNs.
- UI language: English.

## Brand Commitments

- Name: Hypercoop.
- Existing identity in `docs/assets/`: the violet branching mark (`hypercoop-mark.svg`), the banner (`hypercoop-branches.png`) with octagonal nodes, branch lines, and a dark grid, and the README section headings (`docs/assets/headings/*.svg`).
- Known palette from those assets: `#191526`, `#594774`, `#7763ad`, `#ab85ed`, `#af89f0`, `#d0b7fb`, `#d2bcfa`, `#e4d9ff`, `#eee4ff`.

## Evidence on Hand

- Real session data from the server API; no fabricated teams, metrics, or testimonials.
- Brand assets in `docs/assets/`.

## Product Principles

1. Show the graph as truth: status derives from the snapshot and server state, never from guesses.
2. Inspection over decoration: every visual element answers a coordination question.
3. Glanceable when alt-tabbed into, explorable when the host stays.
4. Never leak secrets: credentials, invitations, and digests never reach the page.
5. Lightweight: one binary, no build step, works the same on a small ARM64 board and a laptop.

## Accessibility & Inclusion

WCAG 2.2 AA: contrast, full keyboard operation, visible focus, and reduced motion. Status is never conveyed by color alone.
