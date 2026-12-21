---
version: 1
slug: "src-dashboard-index-html"
primary_target: "src/dashboard/index.html"
related_targets: []
---

# Project dashboard

Scope: the local project dashboard and the shared session view. Mode: Operate.
Audience: solo developer or integrator checking progress between build and test runs.
Job: find a task to pick up, a change to verify, or the reason work is blocked.

The switch is Tree, Board, Map. The tree (project, areas, sub-areas, tasks, joined by rounded branch lines) is the starting view when any task has an area; otherwise the board is. The picked view and folded areas are remembered per session. On the board, Ready is first, with In progress, Ready to integrate (local QA passed), Blocked and Integrated after it. Search covers the title, ID, owner, milestone and file scope. Research and Build are explicit on every card. Filters use the same task data as the map and inspector.

The attention queue prioritizes work close to integration, claims that need intervention, and ready tasks that unblock the critical path. The inspector puts the next step, acceptance checks, and available research evidence first. Branch and worktree paths stay in task details. The map remains available for dependencies and overlapping scopes.

Use the existing aubergine palette, local Barlow Condensed font and octagonal status glyphs. Reserve amber for an intervention or connection problem. The grid lives only on the dependency map. Wrap titles and keep controls labeled. Stack columns at narrow widths and put the inspector above them. Keep status language distinct from color and retain visible keyboard focus.
