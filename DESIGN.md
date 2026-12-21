---
name: Hypercoop
description: A local delivery board and shared-session dependency map for Hypercoop.
colors:
  aubergine-ground: "#14111f"
  night-panel: "#191526"
  raised-panel: "#211b33"
  dusk-edge: "#594774"
  branch-violet: "#7763ad"
  claim-violet: "#ab85ed"
  integrated-lilac: "#d0b7fb"
  moon-ink: "#eee4ff"
  soft-ink: "#cbbde8"
  quiet-ink: "#a594cc"
  attention-amber: "#f2b35b"
  amber-ink: "#1d1406"
typography:
  display:
    fontFamily: "Barlow Condensed, Arial Narrow, sans-serif"
    fontSize: "34px"
    fontWeight: 700
    lineHeight: 1.05
    letterSpacing: "0.01em"
  headline:
    fontFamily: "Barlow Condensed, Arial Narrow, sans-serif"
    fontSize: "28px"
    fontWeight: 700
    lineHeight: 1
    letterSpacing: "0.01em"
  title:
    fontFamily: "Barlow Condensed, Arial Narrow, sans-serif"
    fontSize: "22px"
    fontWeight: 700
    lineHeight: 1.1
    letterSpacing: "0.01em"
  task-id:
    fontFamily: "Barlow Condensed, Arial Narrow, sans-serif"
    fontSize: "17px"
    fontWeight: 700
    lineHeight: 1.1
  body:
    fontFamily: "system-ui, -apple-system, Segoe UI, Roboto, Helvetica Neue, sans-serif"
    fontSize: "15px"
    fontWeight: 400
    lineHeight: 1.5
    fontFeature: "tnum"
  label:
    fontFamily: "system-ui, -apple-system, Segoe UI, Roboto, Helvetica Neue, sans-serif"
    fontSize: "13px"
    fontWeight: 600
    lineHeight: 1.5
    fontFeature: "tnum"
  mono:
    fontFamily: "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.5
rounded:
  tick: "2px"
  tag: "6px"
  control: "8px"
  card: "10px"
  panel: "14px"
  pill: "999px"
spacing:
  xs: "4px"
  sm: "8px"
  md: "12px"
  lg: "16px"
  xl: "20px"
  2xl: "24px"
  3xl: "32px"
  grid: "24px"
components:
  button:
    backgroundColor: "{colors.night-panel}"
    textColor: "{colors.moon-ink}"
    rounded: "{rounded.control}"
    padding: "0 14px"
    height: "36px"
  button-hover:
    backgroundColor: "{colors.raised-panel}"
  button-primary:
    backgroundColor: "{colors.integrated-lilac}"
    textColor: "{colors.aubergine-ground}"
    rounded: "{rounded.control}"
    padding: "0 14px"
    height: "36px"
  button-primary-hover:
    backgroundColor: "{colors.moon-ink}"
  button-quiet:
    backgroundColor: "{colors.night-panel}"
    textColor: "{colors.soft-ink}"
    rounded: "{rounded.control}"
    height: "32px"
  input:
    backgroundColor: "{colors.aubergine-ground}"
    textColor: "{colors.moon-ink}"
    typography: "{typography.mono}"
    rounded: "{rounded.control}"
    padding: "9px 12px"
  queue-row:
    backgroundColor: "{colors.aubergine-ground}"
    textColor: "{colors.moon-ink}"
    rounded: "{rounded.card}"
    padding: "10px 12px"
  queue-row-hover:
    backgroundColor: "{colors.raised-panel}"
  reason-chip:
    backgroundColor: "{colors.raised-panel}"
    textColor: "{colors.soft-ink}"
    rounded: "{rounded.tag}"
    padding: "1px 7px"
  reason-chip-alert:
    textColor: "{colors.attention-amber}"
  task-chip:
    backgroundColor: "{colors.aubergine-ground}"
    textColor: "{colors.moon-ink}"
    typography: "{typography.task-id}"
    rounded: "{rounded.control}"
    padding: "4px 10px 4px 8px"
  view-switch-active:
    backgroundColor: "{colors.integrated-lilac}"
    textColor: "{colors.aubergine-ground}"
    rounded: "7px"
    padding: "4px 14px"
  map-paging:
    backgroundColor: "{colors.raised-panel}"
    textColor: "{colors.moon-ink}"
    typography: "{typography.label}"
    rounded: "{rounded.control}"
    padding: "6px 14px"
  changes-pill:
    backgroundColor: "{colors.attention-amber}"
    textColor: "{colors.amber-ink}"
    rounded: "{rounded.pill}"
    padding: "2px 10px"
  attention-flag:
    backgroundColor: "{colors.attention-amber}"
    textColor: "{colors.amber-ink}"
    rounded: "{rounded.control}"
    padding: "8px 12px"
---

# Design System: Hypercoop

## Overview

**Creative North Star: "The Integrator's Triage Desk"**

The dashboard is a desk the host returns to between prompts, not a report they read once. A ranked "Needs you" queue on the left says what needs them and why. A live dependency map in the center shows the graph as it really is. An inspector on the right tells one task's whole story. Every visible element answers a coordination question: what changed, who holds what, what is blocked, what unlocks next, and how long things have sat.

The world comes straight from the Hypercoop identity in `docs/assets/`. It has an aubergine night ground under a faint 24px construction grid, violet branch lines, and tasks drawn as the octagons from the Hypercoop mark. The page is dense but calm. Violet carries structure and progress, and amber is held back for the few things that need a human. The look is code-led and vector-only. The one embedded asset is the display face (Barlow Condensed 700, OFL); everything else is system UI, inline SVG, and CSS.

The world rejects the generic SaaS admin look (stat-card grids, donuts, sidebar nav), terminal cosplay, and neon glow. Dark is the only mode.

**Key Characteristics:**
- Dark only: aubergine ground, violet structure, one amber attention voice.
- Task status is shown by octagon form (filled with a check, half-filled, hollow, dashed) and always paired with a text label. Color never carries it alone.
- A condensed display face for names, headings, and task IDs; system UI with tabular figures for everything else.
- Flat tonal layering with hairline violet edges; shadows only where a panel floats over the map.
- Changes stay marked with a small amber notch until the host has seen them.

## Colors

A narrow violet family on an aubergine night, with a single warm amber kept for attention.

### Primary
- **Integrated Lilac** (`integrated-lilac`): the "done" and "selected" color. It fills integrated octagons, rings the selected node, borders the current queue row and pressed member, fills the active view switch, lights the selected task's dependency chain, draws focus outlines, and fills the primary button.
- **Claim Violet** (`claim-violet`): work in motion. It colors the half fill and stroke of claimed octagons, the critical-path trunk, filled load ticks, and border hover on buttons and inputs.

### Secondary
- **Branch Violet** (`branch-violet`): structural lines with weight. It covers control borders, the dashed outline of blocked octagons, finished edges and finished trunk spans, hover rings, and text selection. It is the dimmest violet that still clears 3:1 against the ground, which is why blocked tasks use it.

### Tertiary
- **Attention Amber** (`attention-amber`): reserved for things that need a human. It marks stalled claims, ready tasks the finish waits on, the "N changes since you looked" pill, the unseen-change notch, the Reconnecting state, sign-in errors, and over-capacity load ticks. **Amber Ink** (`amber-ink`) is the only text color allowed on a solid amber fill.

### Neutral
- **Aubergine Ground** (`aubergine-ground`): page ground, map ground under the grid, queue rows, inputs, chips, and the text color on lilac fills.
- **Night Panel** (`night-panel`): the top bar, rail, inspector, sign-in panel, and default button fill.
- **Raised Panel** (`raised-panel`): hover and current states of rows, tags, reason chips, and `kbd`.
- **Dusk Edge** (`dusk-edge`): hairline panel borders, dividers, ordinary dependency edges, and the 24px construction grid (at 14% alpha). At about 2.2:1 it is only for decoration. Nothing a user must perceive may depend on it alone.
- **Moon Ink** (`moon-ink`): primary text, ready (hollow) octagon strokes, and task IDs on the map.
- **Soft Ink** (`soft-ink`): secondary text such as labels, legend entries, quiet buttons, node titles, and inspector subheads.
- **Quiet Ink** (`quiet-ink`): tertiary text such as metadata, counts, empty states, the repo path, and fact labels. It holds at least 6:1 on every surface.

### Named Rules
**The Amber Means You Rule.** Amber appears only when something needs the host: stalled, gating the finish, changed while away, or disconnected. Never use it for decoration, branding, or ordinary emphasis.

**The Violet Ladder Rule.** Status brightens toward done. Blocked is branch violet (dashed), claimed is claim violet (half), ready is moon ink (hollow), and integrated is integrated lilac (solid with a check). A new state takes its own rung and form, not a new hue.

## Typography

**Display Font:** Barlow Condensed 700 (with Arial Narrow, sans-serif), self-hosted as a single woff2 with `font-display: swap`.
**Body Font:** system-ui (with -apple-system, Segoe UI, Roboto, Helvetica Neue).
**Label/Mono Font:** ui-monospace (with SFMono-Regular, Menlo, Consolas) for credentials, file paths, commits, and `kbd`.

**Character:** The condensed display face gives names and task IDs the bold, stencilled feel of the Hypercoop headings. The system body keeps the long, live text fast and native. Tabular figures are on for the whole page so counts and durations don't jitter as they update.

### Hierarchy
- **Display** (700, 34px, 1.05): the sign-in heading only.
- **Headline** (700, 28–30px, 1): the session name in the 56px top bar (28px) and the task ID heading in the inspector (30px).
- **Title** (700, 22px, 1.1): rail section headings ("Needs you", "Team"). Board column headings use 19px and inspector subheads use 16px with 0.03em tracking in soft ink.
- **Task ID** (700, 15–17px): task IDs in queue rows and on map nodes (17px), dependency chips (16px), and acceptance-criteria tags (15px). Task IDs always use the display face.
- **Body** (400, 15px, 1.5): default text. Inspector task titles use 17px/1.45 capped at 60ch, and row titles use 14px truncated to one line.
- **Label** (600, 12–14px): reason chips (12px), metadata, counts, and status text (13px), and buttons and the switch (14px, 600).

### Named Rules
**The One Display Face Rule.** Barlow Condensed 700 is the only embedded font and is used for names, headings, and task IDs. Don't add weights, a second display face, or a CDN font. Body text stays on the system stack.

**The Steady Numbers Rule.** Tabular figures are always on. Elapsed times, counts, and progress must never reflow as they tick.

## Layout

The desk is a full-height CSS grid with a 56px top bar over three regions: a 320px rail, a fluid stage, and a 380px inspector that docks as a third column while a task is open. The stage has a slim bar (the Tree/Board/Map switch, with filters or the map legend) above the chosen view.

- **Map:** tasks are laid out in dependency layers from left to right. Each layer is a 212px column and each row is 88px tall, with 48px of padding. The ground carries a 24px construction grid that scrolls with the content. When more than 48px of columns are scrolled out of view on a side, that edge fades out over 64px (a mask down to 20% opacity) and a paging button appears in the bottom corner on that side, 16px in from the edges. "← Earlier tasks" sits bottom-left and "Later tasks →" sits bottom-right. Each press pages the map by one viewport width minus one column, so the last visible column stays in view as context. Selecting a task smoothly scrolls the map to center it, or jumps straight there under reduced motion.
- **Tree:** one scrolling column, at most 960px wide: project, areas, sub-areas, tasks. Rounded 2px branch-violet lines join parent and child. Areas are bordered night-panel nodes with a fold triangle, the name in the display face, and text counts ("3/8 done · 2 in progress · 1 ready"). Task leaves are a status octagon, ID, title and status text; selection gets the lilac border. Indentation halves below 900px.
- **Board:** four status columns (blocked, ready, in progress, integrated), each at least 200px wide with 16px gaps.
- **Rhythm:** a 4px base, used mostly at 8, 12, 16, 20, 24, and 32px. Rail sections are 32px apart, queue rows 8px apart, inspector sections 24px apart.
- **Responsive:** below 1280px the inspector stops docking and overlays the map from the right edge, and the progress octagon run is hidden. Below 900px everything stacks into a single column (top bar, rail, then the stage at least 70dvh tall), the board becomes one column, and the inspector covers the full screen. Esc closes the inspector at every width.

## Elevation & Depth

The desk is flat. Depth comes from tonal layering: aubergine ground, night panels, raised hover surfaces, and hairline violet edges. Shadows appear only where a surface truly floats above another.

### Shadow Vocabulary
- **Floating panel** (`box-shadow: 0 24px 64px -24px rgb(0 0 0 / 0.6)`): the centered sign-in panel.
- **Overlay inspector** (`box-shadow: -18px 0 48px -12px rgb(0 0 0 / 0.65)`): the inspector when it overlays the map below 1280px.
- **Live halo** (`box-shadow: 0 0 0 3px rgb(208 183 251 / 0.18)`): a faint ring around the live dot while connected. This is the only glow in the system.

### Named Rules
**The Flat Desk Rule.** Docked panels and rows never cast shadows. A shadow means the surface sits over the map or the page, and nothing else.

## Shapes

The signature form is the octagon from the Hypercoop mark. It is used for every task: map nodes (28px), list glyphs (16px, or 28px in the inspector header), and the 10px progress run in the top bar. Dependency edges are rounded branch lines with round caps and joins. Ordinary edges are 2px, and the critical-path trunk is 5px, like the thick stroke in the mark.

Corners step up with the size of the object: 2px load ticks, 6px tags and reason chips, 8px controls and chips, 10px queue rows and the switch, 14px for the sign-in panel, and full pills for the changes count and live dot. Borders are 1px hairlines everywhere. The unseen-change notch is a 12px amber triangle clipped into the top-right corner of its row.

## Components

### Buttons
Quiet and firm, never shouting.
- **Shape:** gently rounded (8px), 36px tall, 1px branch-violet border, 600 weight.
- **Default:** night-panel fill. Hover raises the fill to raised panel and brightens the border to claim violet; active sinks to the ground.
- **Primary:** lilac fill with ground-colored text; hover goes to moon ink. Used once, for "Open dashboard" on sign-in.
- **Quiet:** 32px, dusk-edge border, soft-ink text, 14px. Used for "Sign out".
- **Icon button:** 32px square with a transparent border that turns branch violet on hover, holding a 16px inline SVG (the close glyph).

### Inputs / Fields
- **Style:** monospaced 15px text on the ground, 1px branch-violet border, 8px radius, lilac caret. The label sits above in 14px/600 soft ink.
- **Focus:** a 2px lilac outline with no offset, and the border turns lilac. Hover turns the border claim violet.
- **Error:** the border turns amber and an amber message appears below as an alert.

### Chips
- **Reason chip:** a 12px/600 label on raised panel with a branch-violet border and 6px radius. The alert tone switches to amber text and border over 10% amber.
- **Task chip:** a task ID in the display face (16px) on the ground with a 16px status octagon. Hovering brightens the border to lilac. Clicking navigates to that task.
- **Criteria tag:** a display-face ID (15px) on raised panel, 6px radius, no border.

### Navigation
- **Tree/Board/Map switch:** a 10px-radius segmented control on night panel. The pressed option fills lilac with ground-colored text. The pressed state is exposed through `aria-pressed` and does not rely on color alone.
- **Top bar:** the mark, the session name in the display face, the repo in quiet ink, the "N of M integrated" label with its octagon run, the amber changes pill, the live status, and "Sign out".

### Queue Row (signature)
The core unit of the "Needs you" queue and the board. It is a 10px-radius card on the ground with a dusk-edge border. A status octagon spans the left column. The right column holds a reason chip, then the task ID in the display face with a one-line title, then holder, client, and elapsed time in quiet ink. Hover raises the row. The current row gets a lilac border. Rows are ranked: stalled claims, then ready tasks the finish waits on, then critical-path work in progress, then other ready tasks.

### Map Node (signature)
A 28px octagon with its task ID, title, and meta line beside it. Hover shows a branch-violet ring and selection or focus shows a lilac ring. A node that needs attention gets an amber octagon outline, and an unseen change shows an amber notch. Selecting a node dims every unrelated node to 28% and every unrelated edge to 18%, and lights its upstream and downstream chain in lilac. Status changes cross-fade the fill and stroke over 400ms.

### Map Paging
A pair of buttons that float over the bottom corners of the map: "← Earlier tasks" on the left and "Later tasks →" on the right. They use 13px/600 moon ink on raised panel with a branch-violet border and 8px radius, and the border turns lilac on hover. Each one shows only while more than 48px of map is hidden on its side, together with that side's 64px edge fade. A press scrolls by one viewport minus a column, smoothly unless reduced motion is set. The arrows are typographic and come from CSS, not icons. Under forced colors the border becomes CanvasText.

### Team Member
A borderless row: the name in 600 weight, the role in 12px quiet ink, and a meta line. Load ticks sit at the right, 6×14px with a 2px radius: filled claim violet, empty (a 1px branch-violet outline), or amber when over capacity. When pressed, the row gets a lilac border on raised panel.

### Inspector
A night panel with a header holding a 28px glyph, the task ID headline, a status line, and a close button. The body is ordered: the title, an amber flag (or a calm lilac-on-raised flag) that says why the task matters, a facts list (quiet-ink labels, ink values, amber for alerts), "Waits on" and "Unlocks" chips, acceptance criteria tags, and monospaced file paths.

## Do's and Don'ts

### Do:
- **Do** draw every task as the Hypercoop octagon and pair its status form with a text label (legend, status line, or column heading).
- **Do** keep amber for attention only: stalled, gating the finish, changed since last seen, or disconnected.
- **Do** keep the unseen-change notch until the row or node is hovered, focused, or selected.
- **Do** use the display face for session names, headings, and task IDs, and the system stack with tabular figures for everything else.
- **Do** express depth with the ground, panel, and raised-panel steps and 1px violet hairlines; save shadows for surfaces that float over the map.
- **Do** honor reduced motion (transitions collapse, view transitions stop, map scrolling jumps) and forced colors (borders become CanvasText, notches become Highlight).
- **Do** write UI copy as plain sentences that say why something is listed ("Ready, unclaimed, and the finish waits on it").

### Don't:
- **Don't** build stat-card grids, donut charts, or sidebar navigation; this is a triage desk, not an admin console.
- **Don't** dress the page as a terminal (green-on-black, scanlines, prompt glyphs).
- **Don't** add neon glows; the live halo is the only glow.
- **Don't** convey status by color alone.
- **Don't** use dusk edge (`#594774`) as the only carrier of meaningful information; it is about 2.2:1 on the ground.
- **Don't** load fonts, scripts, or images from a CDN, or use inline styles or scripts; the page runs under a strict CSP.
- **Don't** add a light theme.
