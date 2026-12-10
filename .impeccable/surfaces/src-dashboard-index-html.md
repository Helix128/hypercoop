---
version: 1
slug: "src-dashboard-index-html"
primary_target: "src/dashboard/index.html"
related_targets: []
---

# Session dashboard

Scope: `/` of `hypercoop serve`, read-only. Mode: Operate.
Audience: host/integrator first, teammates second; laptop tab alt-tabbed between prompts; also shown in demos.
Job: deep inspection of a live session: what needs the host, who holds what with which client, what is blocked, what unlocks next, how long things have sat.
Loud states: ready but unclaimed, critical-path blockers, member load, stalled claims.
Constraints: dark only; strict CSP (no inline script/style); no CDN assets; plain language over jargon; WCAG 2.2 AA; status never by color alone; changes stay marked until seen; inspector overlays the map on narrow widths.
Refuse: generic SaaS admin (stat cards, donuts, sidebar nav), terminal cosplay, neon glow overload.

## Direction contract

THESIS: An integrator's triage desk. A ranked "Needs you" queue on the left points into the live dependency map; every row says why it is there. It refuses the stat-card grid with sidebar nav that admin dashboards default to.

OWN-WORLD: Aubergine ground #14111f under a faint 24px construction grid; panels #191526 edged #594774. Tasks are octagons from the Hypercoop mark: integrated solid #d0b7fb with a check, claimed #ab85ed half-filled, ready hollow #eee4ff outline, blocked dim #594774 dashed. Edges are rounded branch lines; the critical path is the thick trunk. Amber #f2b35b is reserved for attention only. Barlow Condensed 700 for session name, headings, and task IDs; system UI for body; tabular figures.

STORY: The host alt-tabs in and sees what changed since they last looked (marked), what needs them (ranked with reasons), and who carries what load. Selecting anything opens the task's full story: what it waits on, what it unlocks, whether it gates the finish, its criteria, files, holder, client, and time in state.

FIRST VIEWPORT: 56px top bar: session name large in Barlow Condensed, repo, "7 of 14 integrated" as a run of small octagons, Live/Reconnecting status. Left 320px column: "Needs you" queue rows (reason chip, task ID and title, holder and elapsed time), then "Team" with load ticks per member. Center: the map, layered left to right, critical path drawn as the trunk. Right: 380px inspector, docked when wide, overlaying the map when narrow; Esc closes. A Map/Board switch flips the center to status columns.

SIGNATURE: Selecting a queue row or member flies the map to the node with a scoped view transition and dims everything except its upstream chain and downstream unlocks. Live changes animate in place and keep a small amber notch until hovered, focused, or selected.

FORM: Attention Desk, position 2 of 7 on the ranked structure list, whose follow-up answers configure it by name (dark only, one embedded display face, stay marked until seen, inspector overlays the graph). seed: none (pinned). The world is pinned to the README and Hypercoop graphics aesthetic; the first surface is the task board, DAG graph, and members, for a host/integrator, with deep inspection and an inspector that overlays the graph.

FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
