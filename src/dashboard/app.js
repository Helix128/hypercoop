'use strict';
// Renders the local project or shared session snapshot. Local boards poll;
// shared dashboards refresh when the event stream reports a new version.

const SVG = 'http://www.w3.org/2000/svg';
const STALL_FLOOR = 45 * 60;
const REFETCH_GAP = 2000;
const COL = 212;
const LABEL = 158;
const ROW = 100;
const PAD = 48;
const BAR = 124;
const FIT_PAD = 32;
const PAN_STEP = 80;
const reduceMotion = matchMedia('(prefers-reduced-motion: reduce)');

const STATUS = {
  blocked: { label: 'Blocked', since: 'Blocked' },
  ready: { label: 'Ready', since: 'Ready' },
  claimed: { label: 'In progress', since: 'In progress' },
  integrated: { label: 'Integrated', since: 'Integrated' },
};
// pure helpers begin (no DOM; unit-run by tests/sessions_dashboard.rs when Node is present)
const ZOOM_MIN = 0.25;
const ZOOM_MAX = 4;
const DRAG_PX = 4;
const LAYOUT_LIMIT = 100000;
const layoutKey = (session) => `hc.layout.${session}`;
const clampZoom = (k) => Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, Number.isFinite(k) ? k : 1));

// Percent shown for a task, or null: a number is never invented when the server sent none.
function progressPercent(task) {
  const value = task.progress_percent;
  if (!task.progress_kind || typeof value !== 'number' || !Number.isFinite(value)) return null;
  return Math.min(100, Math.max(0, Math.round(value)));
}

function progressLabel(task) {
  if (progressPercent(task) === null) return null;
  if (task.progress_kind === 'integrated') return 'integrated';
  if (task.progress_kind === 'subtasks') {
    const total = (task.subtasks || []).length;
    const done = new Set(task.subtasks_done || []).size;
    return `subtasks ${Math.min(done, total)}/${total}`;
  }
  return 'self-reported';
}

// Saved node positions: only known task ids with finite, in-range numbers survive.
function parseLayout(text, ids) {
  const out = new Map();
  let data;
  try { data = JSON.parse(text); } catch { return out; }
  if (!data || typeof data !== 'object' || Array.isArray(data)) return out;
  for (const id of ids) {
    if (!Object.hasOwn(data, id)) continue;
    const at = data[id];
    if (at && typeof at === 'object' && Number.isFinite(at.x) && Number.isFinite(at.y)
      && Math.abs(at.x) <= LAYOUT_LIMIT && Math.abs(at.y) <= LAYOUT_LIMIT) out.set(id, { x: at.x, y: at.y });
  }
  return out;
}

// A milestone path such as "app/auth" names a branch of the area tree (AC-073).
const areaPath = (milestone) => String(milestone ?? '').split('/').map((part) => part.trim()).filter(Boolean);

// Counts include sub-areas. Siblings go by first wave then name; tasks without an area sit
// under "No area" (path ''), which is always last. The project root has path '/'.
function areaTree(tasks, wave) {
  const make = (name, path) => ({ name, path, areas: [], tasks: [], done: 0, total: 0, claimed: 0, ready: 0, first: Infinity });
  const root = make('', '/');
  const index = new Map();
  const count = (node, task) => {
    node.total += 1;
    if (task.status === 'integrated') node.done += 1;
    else if (task.status === 'claimed') node.claimed += 1;
    else if (task.status === 'ready') node.ready += 1;
    node.first = Math.min(node.first, wave.get(task.id) ?? 0);
  };
  for (const task of tasks) {
    const parts = areaPath(task.milestone);
    let node = root;
    count(root, task);
    (parts.length ? parts : ['No area']).forEach((name, i) => {
      const path = parts.slice(0, i + 1).join('/');
      let next = index.get(path);
      if (!next) {
        next = make(name, path);
        index.set(path, next);
        node.areas.push(next);
      }
      node = next;
      count(node, task);
    });
    node.tasks.push(task);
  }
  const compare = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
  const sort = (node) => {
    node.areas.sort((a, b) => (a.path === '') - (b.path === '') || a.first - b.first || compare(a.name, b.name));
    node.tasks.sort((a, b) => (wave.get(a.id) ?? 0) - (wave.get(b.id) ?? 0) || compare(a.id, b.id));
    node.areas.forEach(sort);
  };
  sort(root);
  return root;
}

const areaCounts = (node) => [
  `${node.done}/${node.total} done`,
  node.claimed ? `${node.claimed} in progress` : '',
  node.ready ? `${node.ready} ready` : '',
].filter(Boolean).join(' · ');

// Saved view and folded areas of one session; anything unexpected is dropped.
const prefsKey = (session) => `hc.tree.${session}`;
function parsePrefs(text) {
  let data;
  try { data = JSON.parse(text); } catch { data = null; }
  return {
    view: ['tree', 'board', 'map'].includes(data?.view) ? data.view : null,
    folded: Array.isArray(data?.folded) ? data.folded.filter((path) => typeof path === 'string') : [],
  };
}
// pure helpers end

const ORDER = ['ready', 'claimed', 'review', 'blocked', 'integrated'];
const PHASE = {
  review: 'Ready to integrate',
  needs_fix: 'Changes requested',
  merge_conflict: 'Merge conflict',
  escalated: 'Needs a decision',
};
const columnFor = (task) => task.status === 'claimed' && task.phase === 'review' ? 'review' : task.status;
const statusLabel = (task) => PHASE[task.phase] || STATUS[task.status].label;

function matchesTask(task, words, kind, milestone) {
  const terms = [task.id, task.description, task.owner, task.milestone, ...task.files].join(' ').toLowerCase();
  return (!kind || task.class === kind) && (!milestone || milestone === task.milestone)
    && words.every((word) => terms.includes(word));
}

const $ = (id) => document.getElementById(id);
const el = (tag, className, text) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
};
const svg = (tag, attrs = {}) => {
  const node = document.createElementNS(SVG, tag);
  for (const [key, value] of Object.entries(attrs)) node.setAttribute(key, value);
  return node;
};

const ui = {
  view: null,
  model: null,
  previous: null,
  unseen: new Set(),
  selected: null,
  member: null,
  mode: 'board',
  activeNode: null,
  returnFocus: null,
  nodes: new Map(),
  cards: new Map(),
  vp: { x: 0, y: 0, k: 1 },
  layout: new Map(),
  layoutFor: null,
  pos: new Map(),
  drag: null,
  suppress: false,
  needFit: false,
  hover: null,
  kinds: new Set(['depends']),
  lanes: [],
  prefsFor: null,
  picked: null,
  settled: false,
  folded: new Set(),
  treeKey: null,
};

const EDGE_KINDS = ['depends', 'files', 'ac'];
const missing = (value) => value === undefined || value === null;
const nd = (value) => (missing(value) ? 'n/d' : String(value));


let source = null;
let lastLoad = 0;
let pending = null;
let localPolling = null;
let localSnapshot = null;
let invitationCountdown = null;
let invitationRequestId = 0;
let rotationPending = false;

// ---------- formatting ----------

const now = () => Math.floor(Date.now() / 1000);

function duration(seconds) {
  if (seconds < 60) return 'under a minute';
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes} min`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return minutes % 60 ? `${hours} h ${minutes % 60} min` : `${hours} h`;
  const days = Math.floor(hours / 24);
  return hours % 24 ? `${days} d ${hours % 24} h` : `${days} d`;
}

function clip(text, max) {
  return text.length > max ? `${text.slice(0, max - 1).trimEnd()}…` : text;
}

// ---------- model ----------

function derive(view) {
  const byId = new Map(view.tasks.map((task) => [task.id, task]));
  const unlocks = new Map(view.tasks.map((task) => [task.id, []]));
  for (const task of view.tasks) {
    for (const dep of task.dependencies) unlocks.get(dep)?.push(task.id);
  }
  const names = new Map(view.members.map((m) => [m.id, m.owner || m.id]));
  const holderName = (task) => names.get(task.holder) || task.owner || task.holder || 'someone';

  // Layers by longest path from the roots.
  const layer = new Map();
  const depth = (id, seen = new Set()) => {
    if (layer.has(id)) return layer.get(id);
    if (seen.has(id)) return 0;
    seen.add(id);
    const task = byId.get(id);
    const value = task.dependencies.reduce((max, dep) => byId.has(dep) ? Math.max(max, depth(dep, seen) + 1) : max, 0);
    layer.set(id, value);
    return value;
  };
  view.tasks.forEach((task) => depth(task.id));

  // Critical path: the longest chain of work that is not integrated yet.
  const open = (id) => byId.get(id)?.status !== 'integrated';
  const down = new Map();
  const up = new Map();
  const chainDown = (id) => {
    if (down.has(id)) return down.get(id);
    down.set(id, 1);
    const value = 1 + byId.get(id).dependencies.filter((d) => byId.has(d) && open(d)).reduce((m, d) => Math.max(m, chainDown(d)), 0);
    down.set(id, value);
    return value;
  };
  const chainUp = (id) => {
    if (up.has(id)) return up.get(id);
    up.set(id, 1);
    const value = 1 + unlocks.get(id).filter(open).reduce((m, d) => Math.max(m, chainUp(d)), 0);
    up.set(id, value);
    return value;
  };
  const remaining = view.tasks.filter((t) => open(t.id));
  remaining.forEach((t) => { chainDown(t.id); chainUp(t.id); });
  const longest = remaining.reduce((m, t) => Math.max(m, down.get(t.id)), 0);
  const critical = new Set(remaining.filter((t) => down.get(t.id) + up.get(t.id) - 1 === longest).map((t) => t.id));
  // Carry the trunk back through finished work: from each critical task with no open
  // dependency, follow the deepest integrated chain to its root.
  const spine = new Set();
  for (const id of critical) {
    if (down.get(id) !== 1) continue;
    for (let at = id; ;) {
      const done = byId.get(at).dependencies.filter((d) => byId.has(d) && !open(d));
      if (!done.length) break;
      const from = done.reduce((a, b) => (layer.get(b) > layer.get(a) ? b : a));
      spine.add(`${from}>${at}`);
      at = from;
    }
  }
  const trunk = (from, to) => spine.has(`${from}>${to}`) || (critical.has(from) && critical.has(to) && down.get(to) === down.get(from) + 1);

  // Stall threshold: the median finished claim, never below 45 minutes.
  const spans = view.tasks
    .filter((t) => t.claimed_at > 0 && t.integrated_at > 0 && t.integrated_at >= t.claimed_at)
    .map((t) => t.integrated_at - t.claimed_at)
    .sort((a, b) => a - b);
  const median = spans.length ? spans[Math.floor(spans.length / 2)] : 0;
  const stallAfter = Math.max(STALL_FLOOR, median);

  const since = (task) => {
    if (task.status === 'claimed') return task.claimed_at > 0 ? task.claimed_at : null;
    if (task.status === 'integrated') return task.integrated_at > 0 ? task.integrated_at : null;
    if (task.status === 'ready') {
      const times = task.dependencies.map((d) => byId.get(d)?.integrated_at || 0);
      return task.dependencies.length && times.every((t) => t > 0) ? Math.max(...times) : null;
    }
    return null;
  };
  const age = (task) => {
    const start = since(task);
    return start === null ? null : Math.max(0, now() - start);
  };
  const stalled = (task) => task.status === 'claimed' && (age(task) ?? 0) > stallAfter;

  const ancestors = (id, out = new Set()) => {
    for (const dep of byId.get(id)?.dependencies || []) {
      if (!out.has(dep) && byId.has(dep)) { out.add(dep); ancestors(dep, out); }
    }
    return out;
  };
  const descendants = (id, out = new Set()) => {
    for (const next of unlocks.get(id) || []) {
      if (!out.has(next)) { out.add(next); descendants(next, out); }
    }
    return out;
  };

  return { byId, unlocks, names, holderName, layer, critical, trunk, stallAfter, since, age, stalled, ancestors, descendants };
}

function attention(view, model) {
  const items = [];
  for (const task of view.tasks) {
    const onPath = model.critical.has(task.id);
    if (task.phase && PHASE[task.phase]) {
      items.push({ task, rank: 0, tone: task.phase === 'review' ? 'calm' : 'alert', reason: PHASE[task.phase], weight: 0 });
    } else if (model.stalled(task)) {
      items.push({ task, rank: 1, tone: 'alert', reason: `Stalled ${duration(model.age(task))}`, weight: model.age(task) });
    } else if (task.status === 'ready' && onPath) {
      items.push({ task, rank: 2, tone: 'alert', reason: 'Ready on the critical path', weight: model.unlocks.get(task.id).length });
    } else if (task.status === 'claimed' && onPath) {
      items.push({ task, rank: 3, tone: 'calm', reason: 'In progress on the critical path', weight: model.age(task) ?? 0 });
    } else if (task.status === 'ready') {
      const count = model.unlocks.get(task.id).length;
      items.push({ task, rank: 4, tone: 'calm', reason: 'Ready to start', weight: count });
    }
  }
  return items.sort((a, b) => a.rank - b.rank || b.weight - a.weight || a.task.id.localeCompare(b.task.id));
}

// ---------- shared pieces ----------

// Octagon paths are drawn inline: CSS status rules cannot reach into <use> clones.
function octagon(target) {
  target.append(
    svg('path', { class: 'oct-shape', d: 'M8 2h8l6 6v8l-6 6H8l-6-6V8z' }),
    svg('path', { class: 'oct-half', d: 'M2 12h20v4l-6 6H8l-6-6z' }),
    svg('path', { class: 'oct-check', d: 'M7.5 12.5l3 3 6-6.5' }),
  );
  return target;
}

function glyph(status, large = false) {
  const node = svg('svg', { class: large ? 'glyph glyph-lg' : 'glyph', viewBox: '0 0 24 24', 'aria-hidden': 'true', 'data-status': status });
  return octagon(node);
}

function taskMeta(task, model) {
  const parts = [];
  if (task.status === 'claimed') {
    if (task.holder || task.owner) parts.push(model.holderName(task));
    if (task.client) parts.push(task.client);
    const age = model.age(task);
    if (age !== null) parts.push(duration(age));
  } else if (task.status === 'integrated') {
    if (task.integrated_by) parts.push(`by ${model.names.get(task.integrated_by) || task.integrated_by}`);
    if (task.commit) parts.push(task.commit.slice(0, 7));
  } else if (task.status === 'blocked') {
    const waiting = task.dependencies.filter((d) => model.byId.get(d)?.status !== 'integrated');
    if (waiting.length) parts.push(`Waits on ${waiting.join(', ')}`);
    else if (task.state_note) parts.push(task.state_note);
  } else {
    const next = model.unlocks.get(task.id);
    if (next.length) parts.push(`Unlocks ${next.join(', ')}`);
  }
  return parts;
}

const isRevised = (task) => ui.view?.plan_revision > 0 && task.changed_in_revision === ui.view.plan_revision;

function progressBar(task) {
  const bar = el('progress', 'bar');
  bar.max = 100;
  bar.value = progressPercent(task);
  bar.dataset.kind = task.progress_kind;
  bar.setAttribute('aria-label', `${task.id} progress, ${progressLabel(task)}`);
  return bar;
}

function bindSeen(node, id) {
  const clear = () => markSeen(id);
  node.addEventListener('pointerenter', clear);
  node.addEventListener('focus', clear);
}

function markSeen(id) {
  if (!ui.unseen.delete(id)) return;
  for (const node of document.querySelectorAll(`[data-id="${CSS.escape(id)}"]`)) node.classList.remove('is-unseen');
  renderChanges();
}

function row(task, model, reason, tone) {
  const button = el('button', 'row');
  button.type = 'button';
  button.dataset.id = task.id;
  const icon = glyph(task.status);
  icon.classList.add('row-glyph');
  button.append(icon);
  const head = el('span', 'row-head');
  head.append(el('span', 'row-id', task.id), el('span', 'row-title', task.description));
  if (isRevised(task)) head.append(el('span', 'row-rev', `Rev ${task.changed_in_revision}`));
  const meta = el('span', 'row-meta');
  if (reason) {
    const chip = el('span', 'row-reason', reason);
    chip.dataset.tone = tone;
    meta.append(chip, el('span', '', taskMeta(task, model).join(' · ')));
  } else {
    for (const part of taskMeta(task, model)) meta.append(el('span', '', part));
  }
  button.append(head, meta);
  const percent = progressPercent(task);
  if (percent !== null && task.status !== 'integrated') {
    const line = el('span', 'row-progress');
    line.append(progressBar(task), el('span', '', `${percent}% ${progressLabel(task)}`));
    button.append(line);
  }
  button.title = task.description;
  if (ui.unseen.has(task.id)) button.classList.add('is-unseen');
  if (ui.selected === task.id) button.setAttribute('aria-current', 'true');
  bindSeen(button, task.id);
  button.addEventListener('click', () => select(task.id, { fly: true, from: button }));
  return button;
}

// ---------- rendering ----------

function render(changed = false) {
  const view = ui.view;
  const focused = document.activeElement?.closest?.('.row');
  const focusKey = focused ? [focused.closest('#queue, #board')?.id, focused.dataset.id] : null;
  const model = ui.model = derive(view);
  $('session-name').textContent = view.name;
  $('session-repo').textContent = view.repository === view.name ? '' : view.repository;
  $('board-scope').textContent = view.local ? 'Local project' : 'Shared session';
  $('logout').hidden = Boolean(view.local);
  $('team-section').hidden = Boolean(view.local && !view.members.length);
  $('team-title').textContent = view.local ? 'Owners' : 'Team';
  $('board-notice').textContent = view.notice || '';
  $('board-notice').hidden = !view.notice;
  if (ui.member && !view.members.some((member) => member.id === ui.member)) ui.member = null;
  document.title = `${view.name} · Hypercoop`;

  const done = view.tasks.filter((t) => t.status === 'integrated').length;
  const label = $('progress-label');
  label.replaceChildren(el('strong', '', `${done} of ${view.tasks.length}`), ' integrated');
  const run = $('progress-run');
  run.max = Math.max(1, view.tasks.length);
  run.value = done;

  renderRevision(view);
  renderQueue(view, model);
  renderTeam(view, model);
  renderCapacity(view);
  renderMap(view, model);
  const milestones = [...new Set(view.tasks.map((task) => task.milestone).filter(Boolean))].sort();
  const milestone = $('task-milestone');
  const current = milestone.value;
  milestone.replaceChildren(new Option('All milestones', ''), ...milestones.map((name) => new Option(name, name)));
  if (milestones.includes(current)) milestone.value = current;
  $('milestone-filter').hidden = !milestones.length;
  renderBoard(view, model, changed);
  if (ui.mode === 'tree') renderTree();
  renderInspector();
  renderChanges();
  if (focusKey?.[0]) $(focusKey[0]).querySelector(`.row[data-id="${CSS.escape(focusKey[1])}"]`)?.focus();
}

function renderChanges() {
  const changes = $('changes');
  changes.hidden = ui.unseen.size === 0;
  changes.textContent = ui.unseen.size === 1 ? '1 change since you looked' : `${ui.unseen.size} changes since you looked`;
}

function renderRevision(view) {
  const button = $('revision');
  const known = !view.local && Number.isFinite(view.plan_revision);
  button.hidden = !known;
  if (!known) { $('history').hidden = true; return; }
  button.textContent = `Plan revision ${view.plan_revision}`;
  const count = (list) => (list.length >= 50 ? '50+' : String(list.length));
  const history = [...(view.plan_history || [])].sort((a, b) => b.revision - a.revision);
  $('history-empty').hidden = history.length > 0;
  $('history-list').replaceChildren(...history.map((entry) => {
    const li = el('li');
    li.append(
      el('strong', '', `Revision ${entry.revision}`),
      el('span', 'history-when', `${new Date(entry.time * 1000).toLocaleString()} by ${entry.host}`),
      el('span', 'history-counts', `${count(entry.added)} added, ${count(entry.changed)} changed, ${count(entry.removed)} removed`),
    );
    return li;
  }));
}

function renderQueue(view, model) {
  const items = attention(view, model);
  const top = items.slice(0, 6);
  $('queue-count').textContent = items.length ? String(items.length) : '';
  $('queue-empty').hidden = items.length > 0 || view.tasks.length === 0;
  $('queue-empty').textContent = 'Nothing needs attention right now.';
  $('queue').replaceChildren(...top.map(({ task, reason, tone }) => {
    const li = el('li');
    li.append(row(task, model, reason, tone));
    return li;
  }));
  if (view.tasks.length && view.tasks.every((t) => t.status === 'integrated')) {
    $('queue-empty').hidden = false;
    $('queue-empty').textContent = 'Every task is integrated.';
  }
}

function renderTeam(view, model) {
  const team = $('team');
  const focusedOwner = document.activeElement?.dataset.owner;
  const host = view.role === 'host';
  $('host-actions').hidden = !host;
  team.replaceChildren(...view.members.map((member) => {
    const held = view.tasks.filter((t) => t.status === 'claimed' && t.holder === member.id);
    const stalled = held.filter(model.stalled).length;
    const clients = [...new Set(held.map((t) => t.client).filter(Boolean))];
    const button = el('button', 'member');
    button.type = 'button';
    button.dataset.owner = member.id;
    button.setAttribute('aria-pressed', String(ui.member === member.id));
    const name = el('span', 'member-name', member.owner || member.id);
    if (!view.local && member.role) name.append(el('span', 'member-role', ` ${member.role}`));
    const load = el('span', 'load');
    load.setAttribute('aria-hidden', 'true');
    const slots = Math.max(3, held.length);
    for (let i = 0; i < slots; i += 1) {
      const tick = el('i');
      if (i >= held.length) tick.className = 'is-empty';
      else if (held.length > 2 || i < stalled) tick.className = 'is-over';
      load.append(tick);
    }
    const parts = [held.length ? `${held.length} in progress` : 'free', `${member.integrated.length} integrated`];
    if (stalled) parts.push(`${stalled} stalled`);
    if (clients.length) parts.push(clients.join(', '));
    const meta = el('span', 'member-meta', parts.join(' · '));
    button.append(name, load, meta);
    button.setAttribute('aria-label', `${member.owner || member.id}${member.role === 'host' ? ', host' : ''}: ${parts.join(', ')}. Show their tasks.`);
    button.addEventListener('click', () => focusMember(member.id));
    const li = el('li');
    li.append(button);
    if (host) {
      const actions = el('div', 'member-actions');
      if (member.id !== view.member_id && member.role !== 'host') {
        const revoke = el('button', 'button button-quiet member-action', 'Remove member');
        revoke.type = 'button';
        revoke.setAttribute('aria-label', `Remove ${member.owner || member.id} from this session`);
        revoke.addEventListener('click', () => revokeMember(member));
        actions.append(revoke);
      }
      if (held.length) {
        for (const task of held) {
          const release = el('button', 'button button-quiet member-action', `Release ${task.id}`);
          release.type = 'button';
          release.addEventListener('click', () => releaseTask(task, view.version, member.owner || member.id));
          actions.append(release);
        }
      }
      if (actions.childElementCount) li.append(actions);
    }
    return li;
  }));
  if (focusedOwner) team.querySelector(`[data-owner="${CSS.escape(focusedOwner)}"]`)?.focus({ preventScroll: true });
  const revoked = view.revoked || [];
  $('revoked').hidden = revoked.length === 0;
  $('revoked-count').textContent = String(revoked.length);
  $('revoked-list').replaceChildren(...revoked.map((m) => el('li', '', m.owner || m.id)));
}

function resetCapacityForm() {
  const input = $('member-limit');
  if (!input) return;
  input.value = '';
  input.dataset.dirty = 'false';
  input.removeAttribute('aria-invalid');
  $('capacity-feedback').textContent = '';
  $('host-feedback').textContent = '';
}

function clearInvitation(closeDialog = true) {
  if (invitationCountdown) clearInterval(invitationCountdown);
  invitationCountdown = null;
  $('invitation-key').textContent = '';
  $('invitation-expiry').textContent = '';
  $('invitation-expiry').removeAttribute('datetime');
  $('invitation-countdown').textContent = '';
  const dialog = $('invitation-dialog');
  if (closeDialog && dialog.open) dialog.close();
}

function invalidateInvitationRequests() {
  invitationRequestId += 1;
  rotationPending = false;
  $('rotate-invitation').disabled = false;
  clearInvitation();
}

function showInvitation(key, expiresAt) {
  clearInvitation();
  const expiry = new Date(expiresAt * 1000);
  if (!Number.isFinite(expiry.getTime())) return;
  $('invitation-key').textContent = key;
  $('invitation-expiry').dateTime = expiry.toISOString();
  $('invitation-expiry').textContent = expiry.toLocaleString();
  const update = () => {
    const seconds = expiresAt - now();
    if (seconds <= 0) {
      clearInvitation();
      $('host-feedback').textContent = 'The invitation key expired and was cleared.';
      return;
    }
    const remaining = `Valid for ${duration(seconds)} more.`;
    if ($('invitation-countdown').textContent !== remaining) $('invitation-countdown').textContent = remaining;
  };
  update();
  if (!$('invitation-dialog').open) $('invitation-dialog').showModal();
  invitationCountdown = setInterval(update, 1000);
}

function requestHeaders() {
  return { 'Content-Type': 'application/json', 'X-Hypercoop-Request': 'dashboard' };
}

function actionFailure(response, action) {
  if (response.status === 401) return 'Your sign-in expired. Sign in again and retry.';
  if (response.status === 403) return 'Only the session host can do this.';
  if (response.status === 409) return action === 'release'
    ? 'This task changed after the page loaded. Refreshing the session; review it and try again.'
    : 'The session changed before this action completed. Refresh and try again.';
  return 'The action could not be completed. Try again.';
}

async function revokeMember(member) {
  if (!window.confirm(`Remove ${member.owner || member.id} from this session? Their claims will be released.`)) return;
  const feedback = $('host-feedback');
  feedback.textContent = `Removing ${member.owner || member.id}…`;
  try {
    const response = await fetch('/api/v1/dashboard/revoke', {
      method: 'POST', headers: requestHeaders(), body: JSON.stringify({ member_id: member.id }),
    });
    if (!response.ok) { feedback.textContent = actionFailure(response, 'revoke'); return; }
    feedback.textContent = `${member.owner || member.id} was removed from the session.`;
    refresh();
  } catch {
    feedback.textContent = 'Cannot reach the server. The member was not removed.';
  }
}

async function releaseTask(task, displayedVersion, holderName) {
  if (!window.confirm(`Release ${task.id} from ${holderName}? Their reported progress will be cleared.`)) return;
  const feedback = $('host-feedback');
  feedback.textContent = `Releasing ${task.id}…`;
  try {
    const response = await fetch('/api/v1/dashboard/release', {
      method: 'POST', headers: requestHeaders(),
      body: JSON.stringify({ task_id: task.id, version: displayedVersion }),
    });
    if (!response.ok) {
      feedback.textContent = actionFailure(response, 'release');
      if (response.status === 409) refresh();
      return;
    }
    feedback.textContent = `${task.id} was released and its progress cleared.`;
    refresh();
  } catch {
    feedback.textContent = `Cannot reach the server. ${task.id} was not released.`;
  }
}

async function rotateInvitation() {
  if (rotationPending) return;
  if (!window.confirm('Rotate the invitation key? The current key will stop working.')) return;
  rotationPending = true;
  const requestId = invitationRequestId;
  $('rotate-invitation').disabled = true;
  const feedback = $('host-feedback');
  feedback.textContent = 'Rotating invitation…';
  try {
    const response = await fetch('/api/v1/dashboard/rotate', {
      method: 'POST', headers: requestHeaders(), body: '{}', cache: 'no-store',
    });
    if (requestId !== invitationRequestId) return;
    if (!response.ok) { feedback.textContent = actionFailure(response, 'rotate'); return; }
    const result = await response.json();
    if (requestId !== invitationRequestId) return;
    const expiresAt = result.expires_at;
    if (typeof result.key !== 'string' || !Number.isSafeInteger(expiresAt) || expiresAt <= now()
      || !Number.isFinite(new Date(expiresAt * 1000).getTime())) {
      feedback.textContent = 'The server returned an invalid invitation response.';
      return;
    }
    feedback.textContent = 'Invitation rotated. Share the new key before it expires.';
    showInvitation(result.key, expiresAt);
  } catch {
    if (requestId === invitationRequestId) feedback.textContent = 'Cannot reach the server. The invitation was not rotated.';
  } finally {
    if (requestId === invitationRequestId) {
      rotationPending = false;
      $('rotate-invitation').disabled = false;
    }
  }
}

function renderCapacity(view) {
  const section = $('capacity');
  const limit = Number(view.member_limit);
  const max = Number(view.member_limit_max);
  if (view.local || !Number.isInteger(limit) || !Number.isInteger(max)) {
    section.hidden = true;
    return;
  }
  section.hidden = false;
  $('capacity-count').textContent = `${view.members.length} of ${limit} seats used`;
  const host = view.role === 'host';
  const form = $('capacity-form');
  form.hidden = !host;
  if (!host) return;

  const input = $('member-limit');
  input.min = String(view.members.length);
  input.max = String(max);
  $('capacity-hint').textContent = `Choose ${view.members.length} to ${max} members.`;
  if (input.dataset.dirty !== 'true') input.value = String(limit);
}

async function saveCapacity(event) {
  event.preventDefault();
  const input = $('member-limit');
  const feedback = $('capacity-feedback');
  const value = Number(input.value);
  if (!input.value || !Number.isInteger(value) || value < Number(input.min) || value > Number(input.max)) {
    input.setAttribute('aria-invalid', 'true');
    feedback.textContent = `Enter a whole number from ${input.min} to ${input.max}.`;
    input.focus();
    return;
  }
  input.removeAttribute('aria-invalid');
  const button = $('capacity-save');
  button.disabled = true;
  feedback.textContent = 'Saving member limit…';
  try {
    const response = await fetch('/api/v1/dashboard/settings', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Hypercoop-Request': 'dashboard' },
      body: JSON.stringify({ member_limit: value }),
    });
    if (!response.ok) {
      feedback.textContent = response.status === 403
        ? 'Only the session host can change the member limit.'
        : response.status === 401
          ? 'Your sign-in expired. Sign in again to change the member limit.'
          : response.status === 400
            ? `The limit must be between ${input.min} and ${input.max}.`
            : 'Could not save the member limit. Try again.';
      return;
    }
    input.dataset.dirty = 'false';
    feedback.textContent = 'Member limit saved.';
    refresh();
  } catch {
    feedback.textContent = 'Cannot reach the server. Your change was not saved.';
  } finally {
    button.disabled = false;
  }
}

function renderMap(view, model) {
  const root = $('map-svg');
  if (ui.layoutFor !== view.name) {
    ui.layoutFor = view.name;
    let saved = null;
    try { saved = localStorage.getItem(layoutKey(view.name)); } catch { /* storage blocked: auto layout only */ }
    ui.layout = parseLayout(saved, view.tasks.map((t) => t.id));
  }
  const columns = new Map();
  for (const task of view.tasks) {
    const key = model.layer.get(task.id);
    if (!columns.has(key)) columns.set(key, []);
    columns.get(key).push(task);
  }
  // Order each column by the average row of its dependencies to keep lines short.
  const rowOf = new Map();
  for (const key of [...columns.keys()].sort((a, b) => a - b)) {
    const list = columns.get(key);
    const score = (t) => {
      const rows = t.dependencies.map((d) => rowOf.get(d)).filter((r) => r !== undefined);
      return rows.length ? rows.reduce((a, b) => a + b, 0) / rows.length : Infinity;
    };
    list.sort((a, b) => score(a) - score(b) || a.id.localeCompare(b.id, undefined, { numeric: true }));
    list.forEach((t, i) => rowOf.set(t.id, i));
  }
  // Lanes stack top to bottom; inside a lane tasks keep their dependency column.
  const laneOf = new Map();
  const laneList = [];
  const rawLanes = Array.isArray(view.lanes) ? [...view.lanes].sort((a, b) => (a.first_wave ?? 0) - (b.first_wave ?? 0)) : [];
  for (const lane of rawLanes) {
    const entry = { kind: lane.kind ?? '', label: lane.label ?? '', tasks: [], key: laneList.length };
    laneList.push(entry);
    for (const id of lane.tasks || []) if (!laneOf.has(id)) laneOf.set(id, entry);
  }
  for (const task of view.tasks) {
    if (laneOf.has(task.id)) continue;
    let entry = laneList.find((l) => l.orphan);
    if (!entry) {
      entry = { kind: '', label: laneList.length ? 'Other' : '', tasks: [], key: laneList.length, orphan: true };
      laneList.push(entry);
    }
    laneOf.set(task.id, entry);
  }
  const auto = new Map();
  let top = 0;
  const bands = [];
  for (const lane of laneList) {
    let rows = 0;
    for (const [key, list] of columns) {
      const mine = list.filter((t) => laneOf.get(t.id) === lane);
      mine.forEach((t, i) => auto.set(t.id, { x: PAD + key * COL, y: PAD + (top + i) * ROW }));
      rows = Math.max(rows, mine.length);
      for (const t of mine) lane.tasks.push(t.id);
    }
    if (rows) {
      bands.push({ lane, y: PAD + top * ROW - ROW / 2, h: rows * ROW });
      top += rows;
    }
  }
  ui.lanes = bands;
  // Positions the user dragged win over the automatic layout; stale ids drop out.
  ui.pos = new Map(view.tasks.map((t) => [t.id, ui.layout.get(t.id) ?? auto.get(t.id)]));
  for (const id of [...ui.layout.keys()]) if (!ui.pos.has(id)) ui.layout.delete(id);

  let world = root.querySelector('.world');
  if (!world) {
    world = svg('g', { class: 'world' });
    world.append(svg('g', { class: 'lanes', 'aria-hidden': 'true' }), svg('g', { class: 'edges', 'aria-hidden': 'true' }));
    root.append(world);
    applyView();
  }
  drawLanes();
  drawEdges();

  const live = new Set();
  for (const task of view.tasks) {
    live.add(task.id);
    let node = ui.nodes.get(task.id);
    if (!node) {
      node = buildNode(task.id);
      ui.nodes.set(task.id, node);
      world.append(node);
    }
    placeNode(task.id);
    node.dataset.status = task.status;
    node.querySelector('.node-title').textContent = clip(task.description, 24);
    const meta = node.querySelector('.node-meta');
    const stalled = model.stalled(task);
    meta.textContent = stalled ? `Stalled · ${model.holderName(task)}` : task.status === 'claimed' ? `${model.holderName(task)} · ${model.age(task) === null ? 'time unknown' : duration(model.age(task))}` : STATUS[task.status].label;
    meta.classList.toggle('is-alert', stalled);
    const percent = progressPercent(task);
    node.querySelector('.node-bar').classList.toggle('is-off', percent === null);
    const fill = node.querySelector('.node-bar-fill');
    fill.classList.toggle('is-off', percent === null);
    fill.classList.toggle('is-reported', task.progress_kind === 'reported');
    fill.setAttribute('width', String((percent ?? 0) * BAR / 100));
    const text = node.querySelector('.node-pct');
    text.classList.toggle('is-off', percent === null);
    text.textContent = percent === null ? '' : `${percent}%`;
    const revised = isRevised(task);
    node.querySelector('.node-rev').classList.toggle('is-off', !revised);
    node.classList.toggle('is-attention', stalled || (task.status === 'ready' && model.critical.has(task.id)));
    node.classList.toggle('is-unseen', ui.unseen.has(task.id));
    node.setAttribute('aria-selected', String(ui.selected === task.id));
    const progress = percent === null ? '' : `, ${percent} percent, ${progressLabel(task)}`;
    node.setAttribute('aria-label', `${task.id}, ${STATUS[task.status].label}${task.status === 'claimed' ? `, held by ${model.holderName(task)}` : ''}${model.critical.has(task.id) ? ', on the critical path' : ''}${stalled ? ', stalled' : ''}${progress}${revised ? ', changed in the latest plan revision' : ''}. ${task.description}`);
    node.querySelector('title').textContent = task.description;
    const owner = task.owner || (task.status === 'claimed' ? model.holderName(task) : null);
    node.querySelector('.node-owner').textContent = `Owner: ${owner ?? 'unclaimed'}`;
    const escalated = missing(task.escalated) ? 'esc n/d' : task.escalated ? 'ESCALATED' : 'not escalated';
    node.querySelector('.node-qa').textContent = `QA ${nd(task.qa_attempts)} · ${escalated}`;
    node.querySelector('.node-qa').classList.toggle('is-alert', task.escalated === true);
  }
  for (const [id, node] of ui.nodes) {
    if (!live.has(id)) { node.remove(); ui.nodes.delete(id); }
  }
  if (!ui.activeNode || !ui.nodes.has(ui.activeNode)) ui.activeNode = view.tasks[0]?.id ?? null;
  for (const [id, node] of ui.nodes) node.setAttribute('tabindex', id === ui.activeNode ? '0' : '-1');
  applyFocus();
}

function placeNode(id) {
  const at = ui.pos.get(id);
  const node = ui.nodes.get(id);
  if (at && node) node.style.transform = `translate(${at.x}px, ${at.y}px)`;
}

function drawLanes() {
  const group = $('map-svg').querySelector('.lanes');
  if (!group) return;
  const width = Math.max(1, ...[...ui.pos.values()].map((p) => p.x)) + COL;
  const items = [];
  for (const { lane, y, h } of ui.lanes) {
    const band = svg('g', { class: 'lane' });
    band.dataset.lane = lane.label;
    band.dataset.kind = lane.kind;
    band.append(svg('rect', { class: 'lane-band', x: 0, y, width, height: h - 6, rx: 12 }));
    if (lane.label) {
      const text = svg('text', { class: 'lane-label', x: 12, y: y + 16 });
      text.textContent = lane.label;
      band.append(text);
    }
    items.push(band);
  }
  group.replaceChildren(...items);
}

function edgeList() {
  const view = ui.view;
  if (Array.isArray(view.edges)) return view.edges;
  // Old state without a graph model: dependencies are the only edges.
  return view.tasks.flatMap((t) => t.dependencies.map((d) => ({ from: d, to: t.id, kind: 'depends', label: '' })));
}

function drawEdges() {
  const edges = $('map-svg').querySelector('.edges');
  if (!edges || !ui.model) return;
  const model = ui.model;
  const paths = [];
  for (const edge of edgeList()) {
    const kind = edge.kind || 'depends';
    if (!ui.kinds.has(kind)) continue;
    const from = ui.pos.get(edge.from);
    const to = ui.pos.get(edge.to);
    if (!from || !to) continue;
    // Run along the source's rail to the last gutter, then bend into the target.
    const rail = Math.max(from.x, to.x - COL) + LABEL + 12;
    const ex = to.x - 16;
    const bend = Math.max(12, (ex - rail) / 2);
    const path = svg('path', { d: `M${from.x + 16} ${from.y}H${rail}C${rail + bend} ${from.y} ${ex - bend} ${to.y} ${ex} ${to.y}` });
    path.classList.add('edge', `edge-${kind}`);
    path.dataset.from = edge.from;
    path.dataset.to = edge.to;
    path.dataset.kind = kind;
    if (edge.label) path.append(svg('title'));
    if (edge.label) path.firstChild.textContent = `${edge.from} to ${edge.to}: ${edge.label}`;
    if (kind === 'depends') {
      if (model.byId.get(edge.from)?.status === 'integrated') path.classList.add('is-done');
      if (model.trunk(edge.from, edge.to)) path.classList.add('is-trunk');
    }
    paths.push(path);
  }
  edges.replaceChildren(...paths);
  applyFocus();
}

function bindEdgeToggles() {
  for (const kind of EDGE_KINDS) {
    const box = $(`edge-toggle-${kind}`);
    if (!box) continue;
    box.checked = ui.kinds.has(kind);
    box.addEventListener('change', () => {
      if (box.checked) ui.kinds.add(kind); else ui.kinds.delete(kind);
      if (ui.model) drawEdges();
    });
  }
}

// ---------- area tree ----------

function savePrefs() {
  try {
    localStorage.setItem(prefsKey(ui.prefsFor), JSON.stringify({ view: ui.picked, folded: [...ui.folded] }));
  } catch { /* storage blocked or full: the choice lasts for this page only */ }
}

// The saved view wins; otherwise the first load that has tasks decides, once.
function settleView(view) {
  if (ui.prefsFor !== view.name) {
    ui.prefsFor = view.name;
    let saved = null;
    try { saved = localStorage.getItem(prefsKey(view.name)); } catch { /* storage blocked: defaults */ }
    const prefs = parsePrefs(saved);
    ui.picked = prefs.view;
    ui.folded = new Set(prefs.folded);
    ui.treeKey = null;
    ui.settled = false;
  }
  if (ui.settled) return;
  const mode = ui.picked || (view.tasks.length && (view.tasks.some((task) => areaPath(task.milestone).length) ? 'tree' : 'board'));
  if (!mode) return;
  ui.settled = true;
  setMode(mode);
}

function pickView(mode) {
  ui.picked = mode;
  ui.settled = true;
  if (ui.prefsFor !== null) savePrefs();
  setMode(mode);
}

function treeItem(key, level, label, line) {
  const item = el('li');
  item.setAttribute('role', 'treeitem');
  item.setAttribute('aria-level', String(level));
  item.setAttribute('aria-label', label);
  item.dataset.key = key;
  item.tabIndex = -1;
  item.append(line);
  return item;
}

function areaItem(node, level) {
  const name = node.path === '/' ? ui.view.name : node.name;
  const open = !ui.folded.has(node.path);
  const counts = areaCounts(node);
  const line = el('div', 'tree-row tree-area');
  const fold = el('span', 'tree-fold');
  fold.setAttribute('aria-hidden', 'true');
  line.append(fold, el('span', 'tree-name', name), el('span', 'tree-meta', counts));
  const item = treeItem(`a:${node.path}`, level, `${name}, ${counts.replaceAll(' · ', ', ')}`, line);
  item.dataset.path = node.path;
  item.setAttribute('aria-expanded', String(open));
  if (open) {
    const group = el('ul');
    group.setAttribute('role', 'group');
    group.append(...node.tasks.map((task) => taskItem(task, level + 1)), ...node.areas.map((area) => areaItem(area, level + 1)));
    item.append(group);
  }
  return item;
}

function taskItem(task, level) {
  const model = ui.model;
  const stalled = model.stalled(task);
  const status = [stalled ? 'Stalled' : statusLabel(task)];
  if (task.status === 'claimed') {
    status.push(model.holderName(task));
    if (model.age(task) !== null) status.push(duration(model.age(task)));
  }
  if (isRevised(task)) status.push(`changed in revision ${task.changed_in_revision}`);
  const line = el('div', 'tree-row tree-task');
  line.dataset.id = task.id;
  const meta = el('span', stalled || (PHASE[task.phase] && task.phase !== 'review') ? 'tree-meta is-alert' : 'tree-meta', status.join(' · '));
  line.append(glyph(task.status), el('span', 'row-id', task.id), el('span', 'tree-title', task.description), meta);
  line.title = task.description;
  if (ui.unseen.has(task.id)) line.classList.add('is-unseen');
  if (ui.member && (task.holder === ui.member || task.integrated_by === ui.member)) line.classList.add('is-member');
  const item = treeItem(`t:${task.id}`, level, `${task.id}, ${status.join(', ')}. ${task.description}`, line);
  item.dataset.id = task.id;
  item.setAttribute('aria-selected', String(ui.selected === task.id));
  bindSeen(line, task.id);
  item.addEventListener('focus', () => markSeen(task.id));
  return item;
}

const treeItems = () => [...$('tree').querySelectorAll('[role="treeitem"]')];

function setTreeStop(items, current) {
  const stop = current || items.find((item) => item.dataset.key === ui.treeKey) || items[0];
  for (const item of items) item.tabIndex = item === stop ? 0 : -1;
  return stop;
}

// Rebuilt from the snapshot, but only swapped in when something visible changed, so a live
// update leaves focus and scroll alone.
function renderTree() {
  const box = $('tree');
  if (!ui.view) return;
  const list = el('ul');
  list.setAttribute('role', 'tree');
  list.setAttribute('aria-label', 'Project areas and tasks');
  if (ui.view.tasks.length) list.append(areaItem(areaTree(ui.view.tasks, ui.model.layer), 1));
  const items = [...list.querySelectorAll('[role="treeitem"]')];
  setTreeStop(items);
  const old = box.firstElementChild;
  if (old?.isEqualNode(list)) return;
  const focused = box.contains(document.activeElement);
  const top = box.scrollTop;
  box.replaceChildren(list);
  box.scrollTop = top;
  if (focused) setTreeStop(items)?.focus({ preventScroll: true });
}

function toggleArea(item, open = item.getAttribute('aria-expanded') !== 'true') {
  if (open) ui.folded.delete(item.dataset.path); else ui.folded.add(item.dataset.path);
  ui.treeKey = item.dataset.key;
  savePrefs();
  renderTree();
  setTreeStop(treeItems())?.focus();
}

function revealInTree(id) {
  const parts = areaPath(ui.model.byId.get(id)?.milestone);
  const paths = ['/', ...(parts.length ? parts.map((_, i) => parts.slice(0, i + 1).join('/')) : [''])];
  if (paths.filter((path) => ui.folded.delete(path)).length) savePrefs();
  ui.treeKey = `t:${id}`;
  renderTree();
  const items = treeItems();
  setTreeStop(items)?.firstElementChild.scrollIntoView({ block: 'nearest' });
}

function markTreeSelection() {
  for (const item of $('tree').querySelectorAll('[aria-selected]')) item.setAttribute('aria-selected', String(item.dataset.id === ui.selected));
}

function activateTreeItem(item) {
  if (item.dataset.id) select(item.dataset.id, { from: item });
  else toggleArea(item);
}

function treeKeys(event) {
  if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  const item = event.target.closest('[role="treeitem"]');
  if (!item) return;
  const items = treeItems();
  const at = items.indexOf(item);
  const open = item.getAttribute('aria-expanded');
  let next = null;
  if (event.key === 'ArrowDown') next = items[at + 1];
  else if (event.key === 'ArrowUp') next = items[at - 1];
  else if (event.key === 'Home') next = items[0];
  else if (event.key === 'End') next = items.at(-1);
  else if (event.key === 'ArrowRight') {
    if (open === 'false') toggleArea(item, true);
    else if (open === 'true') next = item.querySelector('[role="treeitem"]');
  } else if (event.key === 'ArrowLeft') {
    if (open === 'true') toggleArea(item, false);
    else next = item.parentElement.closest('[role="treeitem"]');
  } else if (event.key === 'Enter' || event.key === ' ') activateTreeItem(item);
  else return;
  event.preventDefault();
  next?.focus();
}

// ---------- pan, zoom, drag ----------

function applyView() {
  const { x, y, k } = ui.vp;
  $('map-svg').querySelector('.world')?.setAttribute('transform', `translate(${x} ${y}) scale(${k})`);
  $('zoom-level').textContent = `${Math.round(k * 100)}%`;
}

function zoomAt(next, px, py) {
  const vp = ui.vp;
  const k = clampZoom(next);
  vp.x = px - (px - vp.x) * k / vp.k;
  vp.y = py - (py - vp.y) * k / vp.k;
  vp.k = k;
  applyView();
}

function fit() {
  const map = $('map');
  const width = map.clientWidth;
  const height = map.clientHeight;
  if (!ui.pos.size) return;
  if (!width || !height) { ui.needFit = true; return; }
  ui.needFit = false;
  const spots = [...ui.pos.values()];
  const left = Math.min(...spots.map((p) => p.x)) - 22;
  const right = Math.max(...spots.map((p) => p.x)) + LABEL + 8;
  const top = Math.min(...spots.map((p) => p.y)) - 28;
  const bottom = Math.max(...spots.map((p) => p.y)) + 40;
  const k = clampZoom(Math.min(1, (width - 2 * FIT_PAD) / (right - left), (height - 2 * FIT_PAD) / (bottom - top)));
  ui.vp = { k, x: (width - (right - left) * k) / 2 - left * k, y: (height - (bottom - top) * k) / 2 - top * k };
  applyView();
}

function saveLayout() {
  try {
    if (ui.layout.size) localStorage.setItem(layoutKey(ui.layoutFor), JSON.stringify(Object.fromEntries(ui.layout)));
    else localStorage.removeItem(layoutKey(ui.layoutFor));
  } catch { /* storage blocked or full: the layout lasts for this page only */ }
}

function resetLayout() {
  ui.layout.clear();
  saveLayout();
  if (ui.view) { renderMap(ui.view, ui.model); fit(); }
}

// Pan just enough to bring a node fully into view.
function panIntoView(id) {
  const at = ui.pos.get(id);
  const map = $('map');
  if (!at || !map.clientWidth) return;
  const { x, y, k } = ui.vp;
  const edge = (lo, hi, size, offset) => {
    const a = offset + lo * k;
    const b = offset + hi * k;
    return a < 24 ? 24 - a : b > size - 24 ? size - 24 - b : 0;
  };
  ui.vp.x += edge(at.x - 22, at.x + LABEL + 8, map.clientWidth, x);
  ui.vp.y += edge(at.y - 28, at.y + 40, map.clientHeight, y);
  applyView();
}

function dragStart(event) {
  if (event.button !== 0 || !event.isPrimary) return;
  const id = event.target.closest?.('.node')?.dataset.id;
  ui.drag = { pointer: event.pointerId, id: ui.pos.has(id) ? id : null, x: event.clientX, y: event.clientY, moved: false, from: { ...ui.vp }, at: ui.pos.get(id) };
}

function dragMove(event) {
  const drag = ui.drag;
  if (!drag || event.pointerId !== drag.pointer) return;
  const dx = event.clientX - drag.x;
  const dy = event.clientY - drag.y;
  // Under DRAG_PX it is still a click; capture only once it is a real drag.
  if (!drag.moved) {
    if (Math.hypot(dx, dy) < DRAG_PX) return;
    drag.moved = true;
    try { $('map').setPointerCapture(event.pointerId); } catch { /* pointer already gone */ }
    $('map').classList.add('is-dragging');
  }
  if (drag.id) {
    const clamp = (v) => Math.min(LAYOUT_LIMIT, Math.max(-LAYOUT_LIMIT, v));
    const at = { x: clamp(drag.at.x + dx / ui.vp.k), y: clamp(drag.at.y + dy / ui.vp.k) };
    ui.layout.set(drag.id, at);
    ui.pos.set(drag.id, at);
    placeNode(drag.id);
    drawEdges();
  } else {
    ui.vp.x = drag.from.x + dx;
    ui.vp.y = drag.from.y + dy;
    applyView();
  }
}

function dragEnd(event) {
  const drag = ui.drag;
  if (!drag || event.pointerId !== drag.pointer) return;
  ui.drag = null;
  $('map').classList.remove('is-dragging');
  if (!drag.moved) return;
  if (drag.id) saveLayout();
  // The click that follows a drag must not open the inspector.
  ui.suppress = true;
  setTimeout(() => { ui.suppress = false; }, 0);
}

function mapKeys(event) {
  if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
  const map = $('map');
  const pan = { ArrowLeft: [1, 0], ArrowRight: [-1, 0], ArrowUp: [0, 1], ArrowDown: [0, -1] }[event.key];
  if (pan && !event.shiftKey) {
    ui.vp.x += pan[0] * PAN_STEP;
    ui.vp.y += pan[1] * PAN_STEP;
    applyView();
  } else if (event.key === '+' || event.key === '=') {
    zoomAt(ui.vp.k * 1.25, map.clientWidth / 2, map.clientHeight / 2);
  } else if (event.key === '-' || event.key === '_') {
    zoomAt(ui.vp.k / 1.25, map.clientWidth / 2, map.clientHeight / 2);
  } else if (event.key === '0') {
    fit();
  } else {
    return;
  }
  event.preventDefault();
}

function wheelZoom(event) {
  event.preventDefault();
  const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? 400 : 1;
  const frame = $('map').getBoundingClientRect();
  zoomAt(ui.vp.k * Math.exp(-event.deltaY * unit * 0.0015), event.clientX - frame.left, event.clientY - frame.top);
}

function buildNode(id) {
  const node = svg('g', { class: 'node', role: 'option' });
  node.dataset.id = id;
  node.append(
    svg('title'),
    svg('rect', { class: 'node-hit', x: -22, y: -28, width: LABEL + 30, height: 104, rx: 10 }),
    svg('rect', { class: 'node-ring', x: -22, y: -28, width: LABEL + 30, height: 104, rx: 10 }),
    svg('circle', { class: 'node-rev', cx: -17, cy: -23, r: 5 }),
    svg('path', { class: 'node-attention', d: 'M-9 -19h18l10 10v18l-10 10h-18l-10 -10v-18z' }),
  );
  const shape = octagon(svg('svg', { x: -14, y: -14, width: 28, height: 28, viewBox: '0 0 24 24', overflow: 'visible' }));
  const label = svg('text', { class: 'node-id', x: 22, y: -7 });
  label.textContent = id;
  node.append(
    shape,
    label,
    svg('text', { class: 'node-title', x: 22, y: 17 }),
    svg('text', { class: 'node-meta', x: 22, y: 33 }),
    svg('text', { class: 'node-owner', x: 22, y: 55 }),
    svg('text', { class: 'node-qa', x: 22, y: 69 }),
    svg('text', { class: 'node-pct', x: LABEL, y: -7, 'text-anchor': 'end' }),
    svg('rect', { class: 'node-bar', x: 22, y: 37, width: BAR, height: 3, rx: 1.5 }),
    svg('rect', { class: 'node-bar-fill', x: 22, y: 37, width: 0, height: 3, rx: 1.5 }),
    svg('path', { class: 'node-notch', d: `M${LABEL - 6} -28h14v14z` }),
  );
  bindSeen(node, id);
  const hover = (on) => { ui.hover = on ? id : (ui.hover === id ? null : ui.hover); if (ui.model) applyFocus(); };
  node.addEventListener('pointerenter', () => hover(true));
  node.addEventListener('pointerleave', () => hover(false));
  node.addEventListener('focus', () => hover(true));
  node.addEventListener('blur', () => hover(false));
  node.addEventListener('click', () => { if (!ui.suppress) select(id, { from: node }); });
  node.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      select(id, { from: node });
    }
  });
  node.addEventListener('focus', () => {
    ui.activeNode = id;
    for (const [key, other] of ui.nodes) other.setAttribute('tabindex', key === id ? '0' : '-1');
    if (node.matches(':focus-visible')) panIntoView(id);
  });
  return node;
}

function applyFocus() {
  const map = $('map');
  let related = null;
  const focus = ui.selected && ui.model.byId.has(ui.selected) ? ui.selected : ui.hover && ui.model.byId.has(ui.hover) ? ui.hover : null;
  const linked = (id) => edgeList().filter((e) => ui.kinds.has(e.kind || 'depends') && (e.from === id || e.to === id));
  if (focus) {
    related = new Set([focus]);
    for (const e of linked(focus)) { related.add(e.from); related.add(e.to); }
    if (focus === ui.selected) {
      for (const id of [...ui.model.ancestors(focus), ...ui.model.descendants(focus)]) related.add(id);
    }
  } else if (ui.member) {
    related = new Set(ui.view.tasks.filter((t) => t.holder === ui.member || t.integrated_by === ui.member).map((t) => t.id));
    if (!related.size) related = null;
  }
  map.classList.toggle('is-focused', related !== null);
  for (const [id, node] of ui.nodes) node.classList.toggle('is-related', related?.has(id) ?? false);
  for (const edge of map.querySelectorAll('.edge')) {
    const touches = focus !== null && (edge.dataset.from === focus || edge.dataset.to === focus);
    const inside = related !== null && related.has(edge.dataset.from) && related.has(edge.dataset.to) && (focus === null || focus === ui.selected);
    edge.classList.toggle('is-lit', touches || inside);
  }
}

function renderBoard(view, model, changed = false) {
  const board = $('board');
  const query = $('task-search').value.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const kind = $('task-class').value;
  const milestone = $('task-milestone').value;
  const filtered = query.length || kind || milestone || ui.member;
  const tasks = view.tasks.filter((task) => matchesTask(task, query, kind, milestone)
    && (!ui.member || task.holder === ui.member || task.integrated_by === ui.member));
  const feedback = $('board-feedback');
  feedback.textContent = filtered
    ? (tasks.length ? `${tasks.length} of ${view.tasks.length} tasks match` : 'No matching tasks. Try a different search or filter.')
    : '';
  feedback.hidden = !filtered;
  const columns = ORDER.filter((status) => status !== 'review' || view.local);
  const signature = columns.join(',');
  const update = () => {
    if (board.dataset.columns !== signature) {
      board.dataset.columns = signature;
      board.classList.toggle('has-review', Boolean(view.local));
      board.replaceChildren();
      ui.cards.clear();
      for (const status of columns) {
        const column = el('section', 'column');
        column.dataset.status = status;
        const heading = el('h3');
        heading.append(glyph(status === 'review' ? 'claimed' : status),
          status === 'review' ? 'Ready to integrate' : STATUS[status].label, el('span', 'count'));
        column.append(heading, el('ol'), el('p', 'column-empty', 'No tasks'));
        board.append(column);
      }
    }
    const keep = new Set();
    for (const status of columns) {
      const column = board.querySelector(`[data-status="${status}"]`);
      const entries = tasks.filter((task) => (view.local ? columnFor(task) : task.status) === status);
      if (status === 'integrated') entries.sort((a, b) => (b.integrated_at || 0) - (a.integrated_at || 0));
      column.querySelector('.count').textContent = String(entries.length);
      column.querySelector('.column-empty').hidden = entries.length > 0;
      const list = column.querySelector('ol');
      for (const task of entries) {
        keep.add(task.id);
        let item = ui.cards.get(task.id);
        const phase = task.phase !== 'review' ? PHASE[task.phase] : '';
        const reason = phase || (model.stalled(task) && task.phase !== 'review' ? `Stalled ${duration(model.age(task))}` : '');
        const fresh = row(task, model, reason, 'alert');
        fresh.querySelector('.row-head').prepend(el('span', 'card-type', task.class === 'research' ? 'Research' : 'Build'));
        if (task.milestone) fresh.querySelector('.row-meta').prepend(el('span', '', task.milestone));
        if (!item) { item = el('li'); ui.cards.set(task.id, item); }
        item.replaceChildren(fresh);
        list.append(item);
      }
    }
    for (const [id, item] of ui.cards) if (!keep.has(id)) { item.remove(); ui.cards.delete(id); }
  };
  const animate = changed && !board.contains(document.activeElement) && !board.hidden
    && board.childElementCount && board.startViewTransition && !reduceMotion.matches;
  if (animate) board.startViewTransition(update).ready.catch(() => {});
  else update();
}

function renderNextStep(task, model) {
  const section = $('inspect-next');
  section.hidden = !ui.view.local || task.status === 'integrated';
  if (section.hidden) return;
  let action = 'Continue in the claimed task workspace and run its acceptance checks.';
  let command = '';
  if (task.phase === 'review') {
    action = 'QA passed. Integrate after running the project checks.';
    command = `hypercoop complete ${task.id}`;
  } else if (task.phase === 'needs_fix') {
    action = task.state_note || 'Resume the claim and address the requested changes in its existing workspace.';
    command = `hypercoop claim ${task.id}`;
  } else if (task.phase === 'merge_conflict' || task.phase === 'escalated') {
    action = task.state_note || 'Inspect the task state before continuing.';
  } else if (task.status === 'ready') {
    action = task.class === 'research' ? 'Claim this question. Record the evidence and the decision it changes.'
      : 'Claim the task, then make the smallest change you can verify.';
    command = `hypercoop claim ${task.id}`;
  } else if (task.status === 'blocked') {
    const deps = task.dependencies.filter((id) => model.byId.get(id)?.status !== 'integrated');
    action = task.state_note || (deps.length ? `Finish ${deps.join(', ')} first.` : 'Check the project plan for blockers.');
  }
  $('inspect-action').textContent = action;
  $('inspect-command-row').hidden = !command;
  if ($('inspect-command').textContent !== command) {
    $('inspect-command').textContent = command;
    $('copy-feedback').textContent = '';
  }
}

function renderEvidence(entries) {
  const available = entries || [];
  const container = $('inspect-evidence');
  $('inspect-evidence-section').hidden = available.length === 0;
  const snapshot = JSON.stringify(available);
  if (container.dataset.snapshot === snapshot) return;
  container.dataset.snapshot = snapshot;
  container.replaceChildren(...available.map((entry) => {
    const details = el('details');
    details.append(el('summary', '', entry.id), el('code', '', entry.path), el('pre', '', entry.text));
    return details;
  }));
}

// Criterion text is not tracked when the session lacks the PRD wording: report n/d.
function criterionText(c) { return missing(c.text) ? nd(c.text) : String(c.text); }

function renderInspector() {
  const desk = $('desk');
  const panel = $('inspector');
  const task = ui.selected && ui.model?.byId.get(ui.selected);
  if (!task) {
    panel.hidden = true;
    desk.classList.remove('is-inspecting');
    return;
  }
  const model = ui.model;
  panel.hidden = false;
  desk.classList.add('is-inspecting');
  $('inspect-glyph').dataset.status = task.status;
  $('inspect-id').textContent = task.id;
  const age = model.age(task);
  $('inspect-status').textContent = [statusLabel(task), age === null ? '' : duration(age)].filter(Boolean).join(' · ');
  $('inspect-title').textContent = task.description;

  const flag = $('inspect-flag');
  const onPath = model.critical.has(task.id);
  if (model.stalled(task) && !PHASE[task.phase]) {
    flag.hidden = false;
    flag.dataset.tone = 'alert';
    flag.textContent = `Claimed ${duration(age)} ago, past the ${duration(model.stallAfter)} mark for this session.`;
  } else if (onPath && task.status === 'ready') {
    flag.hidden = false;
    flag.dataset.tone = 'alert';
    flag.textContent = 'Ready and unclaimed, and the finish waits on it.';
  } else if (onPath && task.status !== 'integrated') {
    flag.hidden = false;
    flag.dataset.tone = 'calm';
    flag.textContent = 'On the critical path: the finish waits on this task.';
  } else {
    flag.hidden = true;
  }

  renderNextStep(task, model);
  renderEvidence(task.evidence);
  const facts = [];
  if (task.worktree) facts.push(['Worktree', task.worktree, false, true]);
  if (task.branch) facts.push(['Branch', task.branch, false, true]);
  facts.push(['Kind', task.class === 'research' ? 'Research' : 'Build']);

  if (task.status === 'claimed') {
    if (task.client && task.client !== 'unknown') facts.push(['Client', task.client]);
  }
  if (task.status === 'integrated') {
    facts.push(['Integrated by', task.integrated_by ? model.names.get(task.integrated_by) || task.integrated_by : 'Not recorded']);
    facts.push(['Commit', task.commit || 'Not recorded', false, Boolean(task.commit)]);
  }
  facts.push(['Critical path', onPath ? 'Yes' : 'No']);

  facts.push(['Milestone', missing(task.milestone) ? 'None' : task.milestone]);
  facts.push(['Boost rounds', nd(task.boost)]);
  facts.push(['Owner', task.owner || (task.status === 'claimed' ? model.holderName(task) : 'Unclaimed')]);
  facts.push(['QA attempts', nd(task.qa_attempts)]);
  facts.push(['Escalated', missing(task.escalated) ? 'n/d' : task.escalated ? 'Yes' : 'No', task.escalated === true]);
  facts.push(['Progress', progressPercent(task) === null ? 'Not reported' : `${progressPercent(task)}%`]);
  facts.push(['Usage cost', nd(task.usage_cost)]);
  if (task.changed_in_revision > 0) {
    facts.push(['Plan', isRevised(task) ? `Changed in revision ${task.changed_in_revision}, the latest` : `Last changed in revision ${task.changed_in_revision}`]);
  }
  $('inspect-facts').replaceChildren(...facts.flatMap(([term, value, alert, code]) => {
    const dd = el('dd', alert ? 'is-alert' : '');
    if (code) dd.append(el('code', '', value)); else dd.textContent = value;
    return [el('dt', '', term), dd];
  }));

  renderProgress(task);
  chips($('inspect-deps'), task.dependencies, 'Nothing. It can start any time.');
  chips($('inspect-unlocks'), model.unlocks.get(task.id), 'Nothing waits on it.');
  const criteria = Array.isArray(task.criteria) && task.criteria.length
    ? task.criteria
    : task.acceptance.map((id) => ({ id, text: null }));
  $('inspect-acceptance').replaceChildren(...criteria.map((c) => {
    const li = el('li', 'criterion');
    li.append(el('strong', '', c.id));
    const text = el('span', missing(c.text) ? 'criterion-text nd' : 'criterion-text', criterionText(c));
    li.append(' ', text);
    return li;
  }));
  $('inspect-files').replaceChildren(...(task.files.length ? task.files.map((f) => el('li', '', f)) : [el('li', '', 'None listed')]));
}

function renderProgress(task) {
  const percent = progressPercent(task);
  const subtasks = task.subtasks || [];
  $('inspect-progress-section').hidden = percent === null && !subtasks.length;
  const bar = $('inspect-progress');
  bar.hidden = percent === null;
  const text = $('inspect-progress-text');
  const note = $('inspect-progress-note');
  const time = $('inspect-progress-time');
  note.hidden = time.hidden = true;
  note.textContent = '';
  text.textContent = '';
  if (percent !== null) {
    bar.value = percent;
    bar.dataset.kind = task.progress_kind;
    bar.setAttribute('aria-label', `${task.id} progress, ${progressLabel(task)}`);
    text.textContent = `${percent}% · ${progressLabel(task)}`;
    if (task.progress_kind === 'reported') {
      note.hidden = false;
      note.textContent = 'Self-reported by whoever holds the task. Not verified.';
    }
    if (task.progress_note) {
      const line = el('span', 'progress-note', task.progress_note);
      note.hidden = false;
      note.append(note.textContent ? ' ' : '', line);
    }
    if (task.progress_updated_at > 0) {
      time.hidden = false;
      const ago = Math.max(0, now() - task.progress_updated_at);
      time.textContent = `Updated ${duration(ago)} ago`;
    }
  }
  const done = new Set(task.subtasks_done || []);
  $('inspect-subtasks').replaceChildren(...subtasks.map((name, i) => {
    const li = el('li', done.has(i) ? 'is-done' : '');
    li.append(el('span', 'sr', done.has(i) ? 'Done: ' : 'Open: '), name);
    return li;
  }));
}

function chips(list, ids, empty) {
  if (!ids.length) {
    list.replaceChildren(el('li', 'chip-empty', empty));
    return;
  }
  list.replaceChildren(...ids.map((id) => {
    const task = ui.model.byId.get(id);
    const button = el('button', 'chip');
    button.type = 'button';
    button.append(glyph(task?.status || 'blocked'), id);
    button.setAttribute('aria-label', `${id}, ${task ? STATUS[task.status].label : 'unknown'}. Inspect.`);
    button.addEventListener('click', () => select(id, { fly: true, from: button }));
    const li = el('li');
    li.append(button);
    return li;
  }));
}

// ---------- interaction ----------

function select(id, { fly = false, from = null } = {}) {
  if (!ui.model?.byId.has(id)) return;
  if (!ui.selected) ui.returnFocus = from;
  ui.selected = id;
  if (ui.mode === 'map') ui.member = null;
  markSeen(id);
  for (const node of document.querySelectorAll('.row[aria-current]')) node.removeAttribute('aria-current');
  if (!ui.member) {
    for (const button of $('team').querySelectorAll('.member[aria-pressed="true"]')) button.setAttribute('aria-pressed', 'false');
  }
  for (const node of document.querySelectorAll(`.row[data-id="${CSS.escape(id)}"]`)) node.setAttribute('aria-current', 'true');
  for (const [key, node] of ui.nodes) node.setAttribute('aria-selected', String(key === id));
  markTreeSelection();
  renderInspector();
  applyFocus();
  if (fly) flyTo(id);
  else if (ui.mode === 'map') panIntoView(id);
  if (from) $('inspect-close').focus({ preventScroll: true });
}

// Brings the task into view: unfolds its branch, or centers the node at the current zoom.
function flyTo(id) {
  if (ui.mode === 'tree') { revealInTree(id); return; }
  const at = ui.pos.get(id);
  const map = $('map');
  if (ui.mode !== 'map' || !at || !map.clientWidth) return;
  ui.vp.x = map.clientWidth / 2 - (at.x + LABEL / 2) * ui.vp.k;
  ui.vp.y = map.clientHeight / 2 - (at.y + 6) * ui.vp.k;
  applyView();
}

function closeInspector() {
  if (!ui.selected) return;
  ui.selected = null;
  for (const node of document.querySelectorAll('.row[aria-current]')) node.removeAttribute('aria-current');
  for (const node of ui.nodes.values()) node.setAttribute('aria-selected', 'false');
  markTreeSelection();
  renderInspector();
  applyFocus();
  const back = ui.returnFocus;
  ui.returnFocus = null;
  if (back?.isConnected) back.focus();
  else if (back?.dataset.id) {
    const id = CSS.escape(back.dataset.id);
    const inTree = document.querySelector(`#tree:not([hidden]) [role="treeitem"][data-id="${id}"]`);
    const listed = document.querySelector(`#board:not([hidden]) .row[data-id="${id}"], #queue .row[data-id="${id}"]`);
    const visible = back.getAttribute('role') === 'treeitem' ? inTree || listed : listed || inTree;
    (visible || $(`view-${ui.mode}`)).focus();
  }
}

function focusMember(id) {
  ui.member = ui.member === id ? null : id;
  if (ui.member) {
    ui.selected = null;
    markTreeSelection();
    renderInspector();
  }
  for (const button of $('team').querySelectorAll('.member')) button.setAttribute('aria-pressed', 'false');
  renderTeam(ui.view, ui.model);
  if (ui.mode === 'board') renderBoard(ui.view, ui.model);
  if (ui.mode === 'tree') renderTree();
  applyFocus();
  const first = ui.view.tasks.find((t) => t.status === 'claimed' && t.holder === ui.member)
    || ui.view.tasks.find((t) => t.integrated_by === ui.member);
  if (ui.member && first) flyTo(first.id);
}

function setMode(mode) {
  ui.mode = mode;
  for (const name of ['tree', 'board', 'map']) $(`view-${name}`).setAttribute('aria-pressed', String(mode === name));
  $('tree').hidden = mode !== 'tree';
  $('map').hidden = mode !== 'map';
  $('board').hidden = mode !== 'board';
  for (const id of ['map-tools', 'map-legend', 'edge-toggles']) $(id).hidden = mode !== 'map';
  $('board-filters').hidden = mode !== 'board';
  $('board-feedback').hidden = mode !== 'board' || !$('board-feedback').textContent;
  if (mode === 'board' && ui.view) renderBoard(ui.view, ui.model);
  if (mode === 'map' && ui.needFit) fit();
  if (mode === 'tree') renderTree();
  if (mode !== 'board' && ui.selected) flyTo(ui.selected);
}

// Arrow keys move between map nodes by their on-screen position.
function spatialMove(event) {
  const arrows = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
  const dir = arrows[event.key];
  if (!dir || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || event.defaultPrevented) return;
  const current = event.composedPath()[0];
  if (!current.classList?.contains('node')) return;
  const here = current.getBoundingClientRect();
  const tolerance = 1;
  let best = null;
  let bestScore = Infinity;
  let bestAligned = false;
  for (const node of ui.nodes.values()) {
    if (node === current) continue;
    const box = node.getBoundingClientRect();
    const [dx, dy] = dir;
    const ahead = dx > 0 ? box.left >= here.right - tolerance
      : dx < 0 ? box.right <= here.left + tolerance
      : dy > 0 ? box.top >= here.bottom - tolerance
      : box.bottom <= here.top + tolerance;
    if (!ahead) continue;
    const gap = dx > 0 ? box.left - here.right : dx < 0 ? here.left - box.right : dy > 0 ? box.top - here.bottom : here.top - box.bottom;
    const aligned = dx ? box.top < here.bottom && box.bottom > here.top : box.left < here.right && box.right > here.left;
    const offset = dx ? Math.abs((box.top + box.bottom) / 2 - (here.top + here.bottom) / 2) : Math.abs((box.left + box.right) / 2 - (here.left + here.right) / 2);
    const score = aligned ? gap + offset / 1000 : gap + 2 * offset;
    if ((aligned && !bestAligned) || (aligned === bestAligned && score < bestScore)) {
      best = node;
      bestScore = score;
      bestAligned = aligned;
    }
  }
  if (!best) return;
  event.preventDefault();
  best.focus({ preventScroll: true });
  panIntoView(best.dataset.id);
}

// ---------- data ----------

// A #ticket=<64 hex> fragment signs in once and is removed from the address bar first. It is
// never a deep link, even when malformed.
async function redeemTicket() {
  const match = /^#ticket=(.*)$/.exec(location.hash);
  if (!match) return;
  history.replaceState(null, '', location.pathname + location.search);
  if (!/^[0-9a-f]{64}$/.test(match[1])) return;
  try {
    await fetch('/api/v1/dashboard/login', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ ticket: match[1] }),
    });
  } catch {
    // The state fetch below falls back to the sign-in form.
  }
}

async function load() {
  lastLoad = Date.now();
  let response;
  try {
    response = await fetch('/api/v1/dashboard/state', { cache: 'no-store' });
  } catch {
    setLive('reconnecting', 'Server unreachable');
    if (!ui.shown) setTimeout(load, 3000);
    return;
  }
  if (response.status === 401) {
    showSignIn();
    return;
  }
  if (!response.ok) {
    setLive('reconnecting', response.status === 429 ? 'Slowing down' : 'Server error');
    if (response.status === 429) refresh();
    return;
  }
  const view = await response.json();
  if (view.local) {
    setLive('live', 'Live');
    if (!localPolling) localPolling = setInterval(() => { if (!document.hidden) load(); }, 3500);
    const snapshot = JSON.stringify(view);
    if (snapshot === localSnapshot) return;
    localSnapshot = snapshot;
  }
  if (ui.view && (ui.view.name !== view.name || ui.view.member_id !== view.member_id)) {
    invalidateInvitationRequests();
    resetCapacityForm();
  }
  trackChanges(view);
  ui.view = view;
  $('signin').hidden = true;
  $('startup').hidden = true;
  $('desk').hidden = false;
  const first = !ui.shown;
  render(true);
  ui.shown = true;
  if (first) fit();
  // A #T012 style link opens straight onto that task.
  const linked = location.hash.slice(1);
  if (first && linked === 'map') {
    settleView({ name: view.name, tasks: [] });
    ui.settled = true;
    setMode('map');
  } else {
    settleView(view);
  }
  if (first && ui.model.byId.has(linked)) select(linked, { fly: true });
  if (!view.local) connect();
}

function trackChanges(view) {
  const next = new Map(view.tasks.map((t) => [t.id, `${t.status}|${t.phase || ''}|${t.holder || ''}`]));
  if (ui.previous && ui.view?.name === view.name) {
    for (const [id, key] of next) if (ui.previous.get(id) !== key) ui.unseen.add(id);
  }
  for (const id of ui.unseen) if (!next.has(id)) ui.unseen.delete(id);
  ui.previous = next;
}

function connect() {
  if (source) return;
  source = new EventSource('/api/v1/dashboard/events');
  source.addEventListener('open', () => setLive('live', 'Live'));
  source.addEventListener('version', (event) => {
    setLive('live', 'Live');
    if (Number(event.data) !== ui.view?.version) refresh();
  });
  source.addEventListener('error', () => {
    if (source.readyState === EventSource.CLOSED) {
      source = null;
      setLive('reconnecting', 'Reconnecting');
      setTimeout(load, 3000);
    } else {
      setLive('reconnecting', 'Reconnecting');
    }
  });
}

// Coalesce state reads to at most one every 2 s; they share the CLI's quota.
function refresh() {
  if (pending) return;
  pending = setTimeout(() => { pending = null; load(); }, Math.max(0, lastLoad + REFETCH_GAP - Date.now()));
}

function setLive(state, text) {
  $('live').dataset.state = state;
  if ($('live-text').textContent !== text) $('live-text').textContent = text;
  if (!$('startup').hidden && state === 'reconnecting') $('startup').textContent = text;
}

function showSignIn(message = '') {
  $('startup').hidden = true;
  if (source) { source.close(); source = null; }
  invalidateInvitationRequests();
  resetCapacityForm();
  ui.view = null;
  ui.shown = false;
  ui.previous = null;
  ui.unseen.clear();
  ui.selected = null;
  ui.member = null;
  for (const node of ui.nodes.values()) node.remove();
  ui.nodes.clear();
  ui.cards.clear();
  ui.prefsFor = null;
  ui.picked = null;
  ui.settled = false;
  ui.folded.clear();
  ui.treeKey = null;
  $('tree').replaceChildren();
  ui.layoutFor = null;
  ui.layout = new Map();
  ui.pos = new Map();
  ui.vp = { x: 0, y: 0, k: 1 };
  $('map-svg').querySelector('.world')?.remove();
  $('board').replaceChildren();
  $('desk').hidden = true;
  $('signin').hidden = false;
  $('signin-error').textContent = message;
  document.title = 'Hypercoop session';
  $('login').elements.session.focus();
}

async function signIn(event) {
  event.preventDefault();
  const form = event.currentTarget;
  const session = form.elements.session.value.trim();
  const token = form.elements.token.value.trim();
  const error = $('signin-error');
  form.elements.session.setAttribute('aria-invalid', String(!/^[a-z0-9-]{1,48}$/.test(session)));
  form.elements.token.setAttribute('aria-invalid', String(!/^[0-9a-f]{64}$/.test(token)));
  if (!/^[a-z0-9-]{1,48}$/.test(session)) {
    error.textContent = 'Session names use lowercase letters, digits, and dashes.';
    form.elements.session.focus();
    return;
  }
  if (!/^[0-9a-f]{64}$/.test(token)) {
    error.textContent = 'The credential is the 64-character code printed by hypercoop session dashboard.';
    form.elements.token.focus();
    return;
  }
  const submit = form.querySelector('[type="submit"]');
  submit.disabled = true;
  submit.textContent = 'Opening…';
  try {
    const response = await fetch('/api/v1/dashboard/login', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ session, token }),
    });
    if (response.ok) {
      form.elements.token.value = '';
      error.textContent = '';
      await load();
    } else if (response.status === 401) {
      error.textContent = 'That session and credential do not match. Copy both again from hypercoop session dashboard.';
    } else if (response.status === 429) {
      error.textContent = 'Too many attempts. Wait a minute, then try again.';
    } else {
      error.textContent = `The server could not sign you in (status ${response.status}).`;
    }
  } catch {
    error.textContent = 'Cannot reach the server. Check that hypercoop serve is running.';
  } finally {
    submit.disabled = false;
    submit.textContent = 'Open dashboard';
  }
}

async function signOut() {
  invalidateInvitationRequests();
  try {
    await fetch('/api/v1/dashboard/logout', { method: 'POST' });
  } finally {
    showSignIn();
  }
}

// ---------- wiring ----------

for (const node of document.querySelectorAll('svg.glyph')) {
  node.replaceChildren();
  node.setAttribute('viewBox', '0 0 24 24');
  octagon(node);
}

$('login').addEventListener('submit', signIn);
$('logout').addEventListener('click', signOut);
$('capacity-form').addEventListener('submit', saveCapacity);
$('rotate-invitation').addEventListener('click', rotateInvitation);
$('invitation-dismiss').addEventListener('click', () => clearInvitation());
$('invitation-dialog').addEventListener('close', () => clearInvitation(false));
$('member-limit').addEventListener('input', (event) => {
  event.currentTarget.dataset.dirty = 'true';
  event.currentTarget.removeAttribute('aria-invalid');
  $('capacity-feedback').textContent = '';
});
for (const name of ['tree', 'board', 'map']) $(`view-${name}`).addEventListener('click', () => pickView(name));
$('tree').addEventListener('keydown', treeKeys);
$('tree').addEventListener('focusin', (event) => {
  const item = event.target.closest('[role="treeitem"]');
  if (!item) return;
  ui.treeKey = item.dataset.key;
  setTreeStop(treeItems(), item);
});
$('tree').addEventListener('click', (event) => {
  const item = event.target.closest('.tree-row')?.parentElement;
  if (!item) return;
  item.focus({ preventScroll: true });
  activateTreeItem(item);
});
bindEdgeToggles();
const mapEl = $('map');
mapEl.addEventListener('pointerdown', dragStart);
mapEl.addEventListener('pointermove', dragMove);
mapEl.addEventListener('pointerup', dragEnd);
mapEl.addEventListener('pointercancel', dragEnd);
mapEl.addEventListener('lostpointercapture', dragEnd);
mapEl.addEventListener('wheel', wheelZoom, { passive: false });
mapEl.addEventListener('keydown', mapKeys);
// The browser may scroll a focused node into view; the map pans with its own transform instead.
mapEl.addEventListener('scroll', () => { mapEl.scrollLeft = 0; mapEl.scrollTop = 0; }, { passive: true });
$('map-fit').addEventListener('click', fit);
$('map-reset').addEventListener('click', resetLayout);
$('revision').addEventListener('click', () => {
  const open = $('history').hidden;
  $('history').hidden = !open;
  $('revision').setAttribute('aria-expanded', String(open));
});
for (const id of ['task-search', 'task-class', 'task-milestone']) {
  $(id).addEventListener('input', () => { if (ui.view) renderBoard(ui.view, ui.model); });
}
$('copy-command').addEventListener('click', async () => {
  const command = $('inspect-command').textContent;
  if (!command) return;
  try {
    await navigator.clipboard.writeText(command);
    $('copy-feedback').textContent = 'Command copied';
  } catch {
    $('copy-feedback').textContent = 'Select the command to copy it.';
  }
});
$('inspect-close').addEventListener('click', closeInspector);
$('map-svg').addEventListener('keydown', spatialMove);
document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && ui.selected && !event.defaultPrevented) closeInspector();
});
// Keep elapsed times current between server events without fetching.
setInterval(() => { if (ui.view && !document.hidden) render(); }, 30000);

redeemTicket().then(load);
