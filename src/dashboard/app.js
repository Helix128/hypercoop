'use strict';
// Read-only session dashboard. Renders /api/v1/dashboard/state and re-reads it
// whenever the event stream reports a new version. All server text goes
// through textContent; the map is built from DOM-created SVG nodes.

const SVG = 'http://www.w3.org/2000/svg';
const STALL_FLOOR = 45 * 60;
const REFETCH_GAP = 2000;
const COL = 212;
const LABEL = 158;
const ROW = 88;
const PAD = 48;
const reduceMotion = matchMedia('(prefers-reduced-motion: reduce)');

const STATUS = {
  blocked: { label: 'Blocked', since: 'Blocked' },
  ready: { label: 'Ready', since: 'Ready' },
  claimed: { label: 'In progress', since: 'In progress' },
  integrated: { label: 'Integrated', since: 'Integrated' },
};
const ORDER = ['blocked', 'ready', 'claimed', 'integrated'];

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
  mode: 'map',
  activeNode: null,
  returnFocus: null,
  nodes: new Map(),
  cards: new Map(),
};

let source = null;
let lastLoad = 0;
let pending = null;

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
    if (model.stalled(task)) {
      items.push({ task, rank: 0, tone: 'alert', reason: `Stalled ${duration(model.age(task))}`, weight: model.age(task) });
    } else if (task.status === 'ready' && onPath) {
      items.push({ task, rank: 1, tone: 'alert', reason: 'Ready, unclaimed, and the finish waits on it', weight: model.unlocks.get(task.id).length });
    } else if (task.status === 'claimed' && onPath) {
      items.push({ task, rank: 2, tone: 'calm', reason: 'In progress on the critical path', weight: model.age(task) ?? 0 });
    } else if (task.status === 'ready') {
      const count = model.unlocks.get(task.id).length;
      items.push({ task, rank: 3, tone: 'calm', reason: 'Ready, nobody has claimed it', weight: count });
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
    parts.push(model.holderName(task));
    if (task.client) parts.push(task.client);
    const age = model.age(task);
    parts.push(age === null ? 'time unknown' : duration(age));
  } else if (task.status === 'integrated') {
    if (task.integrated_by) parts.push(`by ${model.names.get(task.integrated_by) || task.integrated_by}`);
    if (task.commit) parts.push(task.commit.slice(0, 7));
  } else if (task.status === 'blocked') {
    const waiting = task.dependencies.filter((d) => model.byId.get(d)?.status !== 'integrated');
    parts.push(`waits on ${waiting.join(', ')}`);
  } else {
    const next = model.unlocks.get(task.id);
    parts.push(next.length ? `unblocks ${next.join(', ')}` : 'nothing waits on it');
  }
  return parts;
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
  const meta = el('span', 'row-meta');
  if (reason) {
    const chip = el('span', 'row-reason', reason);
    chip.dataset.tone = tone;
    meta.append(chip, el('span', '', taskMeta(task, model).join(' · ')));
  } else {
    for (const part of taskMeta(task, model)) meta.append(el('span', '', part));
  }
  button.append(head, meta);
  button.title = task.description;
  if (ui.unseen.has(task.id)) button.classList.add('is-unseen');
  if (ui.selected === task.id) button.setAttribute('aria-current', 'true');
  bindSeen(button, task.id);
  button.addEventListener('click', () => select(task.id, { fly: true, from: button }));
  return button;
}

// ---------- rendering ----------

// Fades the map's edge on any side with columns scrolled out of view.
function edgeCue() {
  const map = $('map');
  // Trailing padding past the last label does not count as hidden work.
  const before = map.scrollLeft > PAD;
  const after = map.scrollWidth - map.scrollLeft - map.clientWidth > PAD;
  map.classList.toggle('has-before', before);
  map.classList.toggle('has-after', after);
  $('map-before').hidden = map.hidden || !before;
  $('map-after').hidden = map.hidden || !after;
}

function render(changed = false) {
  const view = ui.view;
  const focused = document.activeElement?.closest?.('.row');
  const focusKey = focused ? [focused.closest('#queue, #board')?.id, focused.dataset.id] : null;
  const model = ui.model = derive(view);
  $('session-name').textContent = view.name;
  $('session-repo').textContent = view.repository;
  document.title = `${view.name} · Hypercoop`;

  const done = view.tasks.filter((t) => t.status === 'integrated').length;
  const label = $('progress-label');
  label.replaceChildren(el('strong', '', `${done} of ${view.tasks.length}`), ' integrated');
  const run = $('progress-run');
  run.replaceChildren(...[...view.tasks]
    .sort((a, b) => ORDER.indexOf(b.status) - ORDER.indexOf(a.status))
    .slice(0, 40)
    .map((task) => { const li = el('li'); li.append(glyph(task.status)); return li; }));

  renderQueue(view, model);
  renderTeam(view, model);
  renderMap(view, model);
  renderBoard(view, model, changed);
  renderInspector();
  renderChanges();
  if (focusKey?.[0]) $(focusKey[0]).querySelector(`.row[data-id="${CSS.escape(focusKey[1])}"]`)?.focus();
}

function renderChanges() {
  const changes = $('changes');
  changes.hidden = ui.unseen.size === 0;
  changes.textContent = ui.unseen.size === 1 ? '1 change since you looked' : `${ui.unseen.size} changes since you looked`;
}

function renderQueue(view, model) {
  const items = attention(view, model);
  $('queue-count').textContent = items.length ? String(items.length) : '';
  $('queue-empty').hidden = items.length > 0 || view.tasks.length === 0;
  $('queue').replaceChildren(...items.map(({ task, reason, tone }) => {
    const li = el('li');
    li.append(row(task, model, reason, tone));
    return li;
  }));
  if (view.tasks.length && view.tasks.every((t) => t.status === 'integrated')) {
    $('queue-empty').hidden = false;
    $('queue-empty').textContent = 'Every task is integrated. The session is finished.';
  }
}

function renderTeam(view, model) {
  const team = $('team');
  team.replaceChildren(...view.members.map((member) => {
    const held = view.tasks.filter((t) => t.status === 'claimed' && t.holder === member.id);
    const stalled = held.filter(model.stalled).length;
    const clients = [...new Set(held.map((t) => t.client).filter(Boolean))];
    const button = el('button', 'member');
    button.type = 'button';
    button.setAttribute('aria-pressed', String(ui.member === member.id));
    const name = el('span', 'member-name', member.owner || member.id);
    const role = el('span', 'member-role', member.role ? ` ${member.role}` : '');
    name.append(role);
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
    return li;
  }));
  const revoked = view.revoked || [];
  $('revoked').hidden = revoked.length === 0;
  $('revoked-count').textContent = String(revoked.length);
  $('revoked-list').replaceChildren(...revoked.map((m) => el('li', '', m.owner || m.id)));
}

function renderMap(view, model) {
  const root = $('map-svg');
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
  const tallest = Math.max(1, ...[...columns.values()].map((c) => c.length));
  const position = new Map();
  for (const [key, list] of columns) {
    const offset = (tallest - list.length) * ROW / 2;
    list.forEach((t, i) => position.set(t.id, { x: PAD + key * COL, y: PAD + offset + i * ROW }));
  }
  const width = PAD * 2 + Math.max(0, ...columns.keys()) * COL + LABEL + 20;
  ui.frontier = Math.min(...view.tasks.filter((t) => t.status !== 'integrated').map((t) => position.get(t.id).x), Infinity);
  const height = PAD * 2 + (tallest - 1) * ROW + 40;
  root.setAttribute('width', width);
  root.setAttribute('height', height);
  root.setAttribute('viewBox', `0 0 ${width} ${height}`);

  let edges = root.querySelector('.edges');
  if (!edges) { edges = svg('g', { class: 'edges', 'aria-hidden': 'true' }); root.prepend(edges); }
  edges.replaceChildren();
  for (const task of view.tasks) {
    const to = position.get(task.id);
    for (const dep of task.dependencies) {
      const from = position.get(dep);
      if (!from) continue;
      // Run along the source's rail to the last gutter, then bend into the target.
      const rail = Math.max(from.x, to.x - COL) + LABEL + 12;
      const ex = to.x - 16;
      const bend = Math.max(12, (ex - rail) / 2);
      const path = svg('path', { d: `M${from.x + 16} ${from.y}H${rail}C${rail + bend} ${from.y} ${ex - bend} ${to.y} ${ex} ${to.y}` });
      path.classList.add('edge');
      path.dataset.from = dep;
      path.dataset.to = task.id;
      if (model.byId.get(dep).status === 'integrated') path.classList.add('is-done');
      if (model.trunk(dep, task.id)) path.classList.add('is-trunk');
      edges.append(path);
    }
  }

  const live = new Set();
  for (const task of view.tasks) {
    live.add(task.id);
    let node = ui.nodes.get(task.id);
    if (!node) {
      node = buildNode(task.id);
      ui.nodes.set(task.id, node);
      root.append(node);
    }
    const { x, y } = position.get(task.id);
    node.style.transform = `translate(${x}px, ${y}px)`;
    node.dataset.status = task.status;
    node.querySelector('.node-title').textContent = clip(task.description, 24);
    const meta = node.querySelector('.node-meta');
    const stalled = model.stalled(task);
    meta.textContent = stalled ? `Stalled · ${model.holderName(task)}` : task.status === 'claimed' ? `${model.holderName(task)} · ${model.age(task) === null ? 'time unknown' : duration(model.age(task))}` : STATUS[task.status].label;
    meta.classList.toggle('is-alert', stalled);
    node.classList.toggle('is-attention', stalled || (task.status === 'ready' && model.critical.has(task.id)));
    node.classList.toggle('is-unseen', ui.unseen.has(task.id));
    node.setAttribute('aria-selected', String(ui.selected === task.id));
    node.setAttribute('aria-label', `${task.id}, ${STATUS[task.status].label}${task.status === 'claimed' ? `, held by ${model.holderName(task)}` : ''}${model.critical.has(task.id) ? ', on the critical path' : ''}${stalled ? ', stalled' : ''}. ${task.description}`);
    node.querySelector('title').textContent = task.description;
  }
  for (const [id, node] of ui.nodes) {
    if (!live.has(id)) { node.remove(); ui.nodes.delete(id); }
  }
  if (!ui.activeNode || !ui.nodes.has(ui.activeNode)) ui.activeNode = view.tasks[0]?.id ?? null;
  for (const [id, node] of ui.nodes) node.setAttribute('tabindex', id === ui.activeNode ? '0' : '-1');
  applyFocus();
}

function buildNode(id) {
  const node = svg('g', { class: 'node', role: 'option' });
  node.dataset.id = id;
  node.append(
    svg('title'),
    svg('rect', { class: 'node-hit', x: -22, y: -28, width: LABEL + 30, height: 68, rx: 10 }),
    svg('rect', { class: 'node-ring', x: -22, y: -28, width: LABEL + 30, height: 68, rx: 10 }),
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
    svg('path', { class: 'node-notch', d: `M${LABEL - 6} -28h14v14z` }),
  );
  bindSeen(node, id);
  node.addEventListener('click', () => select(id, { from: node }));
  node.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      select(id, { from: node });
    }
  });
  node.addEventListener('focus', () => {
    ui.activeNode = id;
    for (const [key, other] of ui.nodes) other.setAttribute('tabindex', key === id ? '0' : '-1');
  });
  return node;
}

function applyFocus() {
  const map = $('map');
  let related = null;
  if (ui.selected && ui.model.byId.has(ui.selected)) {
    related = new Set([ui.selected, ...ui.model.ancestors(ui.selected), ...ui.model.descendants(ui.selected)]);
  } else if (ui.member) {
    related = new Set(ui.view.tasks.filter((t) => t.holder === ui.member || t.integrated_by === ui.member).map((t) => t.id));
    if (!related.size) related = null;
  }
  map.classList.toggle('is-focused', related !== null);
  for (const [id, node] of ui.nodes) node.classList.toggle('is-related', related?.has(id) ?? false);
  for (const edge of map.querySelectorAll('.edge')) {
    edge.classList.toggle('is-lit', related !== null && related.has(edge.dataset.from) && related.has(edge.dataset.to));
  }
}

function renderBoard(view, model, changed) {
  const board = $('board');
  const update = () => {
    if (!board.childElementCount) {
      for (const status of ORDER) {
        const column = el('section', 'column');
        column.dataset.status = status;
        const heading = el('h3');
        heading.append(glyph(status), STATUS[status].label, el('span', 'count'));
        column.append(heading, el('ol'), el('p', 'column-empty', 'None'));
        board.append(column);
      }
    }
    const keep = new Set();
    for (const status of ORDER) {
      const column = board.querySelector(`[data-status="${status}"]`);
      const tasks = view.tasks.filter((t) => t.status === status);
      column.querySelector('.count').textContent = String(tasks.length);
      column.querySelector('.column-empty').hidden = tasks.length > 0;
      const list = column.querySelector('ol');
      for (const task of tasks) {
        keep.add(task.id);
        let item = ui.cards.get(task.id);
        const fresh = row(task, model, model.stalled(task) ? `Stalled ${duration(model.age(task))}` : '', 'alert');
        if (!item) { item = el('li'); ui.cards.set(task.id, item); }
        item.replaceChildren(fresh);
        list.append(item);
      }
    }
    for (const [id, item] of ui.cards) if (!keep.has(id)) { item.remove(); ui.cards.delete(id); }
  };
  const animate = changed && !board.hidden && board.childElementCount && board.startViewTransition && !reduceMotion.matches;
  if (animate) board.startViewTransition(update).ready.catch(() => {});
  else update();
}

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
  $('inspect-status').textContent = age === null ? STATUS[task.status].label : `${STATUS[task.status].since} for ${duration(age)}`;
  $('inspect-title').textContent = task.description;

  const flag = $('inspect-flag');
  const onPath = model.critical.has(task.id);
  if (model.stalled(task)) {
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

  const facts = [];
  facts.push(['Kind', task.class === 'research' ? 'Research' : 'Build']);
  facts.push(['Status', STATUS[task.status].label]);
  facts.push(['Time in state', age === null ? 'Not recorded' : duration(age), model.stalled(task)]);
  if (task.status === 'claimed') {
    facts.push(['Held by', model.holderName(task)]);
    facts.push(['Using', task.client && task.client !== 'unknown' ? task.client : 'Not reported']);
  }
  if (task.status === 'integrated') {
    facts.push(['Integrated by', task.integrated_by ? model.names.get(task.integrated_by) || task.integrated_by : 'Not recorded']);
    facts.push(['Commit', task.commit || 'Not recorded', false, Boolean(task.commit)]);
  }
  facts.push(['Critical path', onPath ? 'Yes' : 'No']);
  $('inspect-facts').replaceChildren(...facts.flatMap(([term, value, alert, code]) => {
    const dd = el('dd', alert ? 'is-alert' : '');
    if (code) dd.append(el('code', '', value)); else dd.textContent = value;
    return [el('dt', '', term), dd];
  }));

  chips($('inspect-deps'), task.dependencies, 'Nothing. It can start any time.');
  chips($('inspect-unlocks'), model.unlocks.get(task.id), 'Nothing waits on it.');
  // The session plan carries criterion IDs only; their text lives in the project's PRD.
  const checks = task.acceptance.length;
  $('inspect-acceptance-note').textContent = checks
    ? `Accepted when it meets ${checks === 1 ? 'this criterion' : `these ${checks} criteria`} from the product spec:`
    : 'No acceptance criteria listed.';
  $('inspect-acceptance').replaceChildren(...task.acceptance.map((a) => el('li', '', a)));
  $('inspect-files').replaceChildren(...(task.files.length ? task.files.map((f) => el('li', '', f)) : [el('li', '', 'None listed')]));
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
  ui.member = null;
  markSeen(id);
  for (const node of document.querySelectorAll('.row[aria-current], .member[aria-pressed="true"]')) {
    if (node.classList.contains('row')) node.removeAttribute('aria-current');
    else node.setAttribute('aria-pressed', 'false');
  }
  for (const node of document.querySelectorAll(`.row[data-id="${CSS.escape(id)}"]`)) node.setAttribute('aria-current', 'true');
  for (const [key, node] of ui.nodes) node.setAttribute('aria-selected', String(key === id));
  renderInspector();
  applyFocus();
  if (fly || ui.mode === 'map') flyTo(id);
  if (matchMedia('(max-width: 900px)').matches) $('inspect-close').focus();
}

function flyTo(id) {
  if (ui.mode !== 'map') return;
  const node = ui.nodes.get(id);
  const map = $('map');
  if (!node) return;
  const box = node.getBoundingClientRect();
  const frame = map.getBoundingClientRect();
  map.scrollTo({
    left: map.scrollLeft + box.left - frame.left - frame.width / 2 + box.width / 2,
    top: map.scrollTop + box.top - frame.top - frame.height / 2 + box.height / 2,
    behavior: reduceMotion.matches ? 'auto' : 'smooth',
  });
}

function closeInspector() {
  if (!ui.selected) return;
  ui.selected = null;
  for (const node of document.querySelectorAll('.row[aria-current]')) node.removeAttribute('aria-current');
  for (const node of ui.nodes.values()) node.setAttribute('aria-selected', 'false');
  renderInspector();
  applyFocus();
  const back = ui.returnFocus;
  ui.returnFocus = null;
  if (back?.isConnected) back.focus();
}

function focusMember(id) {
  ui.member = ui.member === id ? null : id;
  if (ui.member) {
    ui.selected = null;
    renderInspector();
  }
  for (const button of $('team').querySelectorAll('.member')) button.setAttribute('aria-pressed', 'false');
  renderTeam(ui.view, ui.model);
  applyFocus();
  const first = ui.view.tasks.find((t) => t.status === 'claimed' && t.holder === ui.member)
    || ui.view.tasks.find((t) => t.integrated_by === ui.member);
  if (ui.member && first) flyTo(first.id);
}

function setMode(mode) {
  ui.mode = mode;
  $('view-map').setAttribute('aria-pressed', String(mode === 'map'));
  $('view-board').setAttribute('aria-pressed', String(mode === 'board'));
  $('map').hidden = mode !== 'map';
  $('board').hidden = mode !== 'board';
  edgeCue();
  if (mode === 'map' && ui.selected) flyTo(ui.selected);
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
  best.focus();
  best.scrollIntoView({ block: 'nearest', inline: 'nearest' });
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
  trackChanges(view);
  ui.view = view;
  $('signin').hidden = true;
  $('desk').hidden = false;
  const first = !ui.shown;
  render(true);
  ui.shown = true;
  // Open with the finish in view, scrolling no further than the frontier: the leftmost
  // column that still has open work.
  if (first && Number.isFinite(ui.frontier)) {
    const map = $('map');
    map.scrollLeft = Math.max(0, Math.min(map.scrollWidth - map.clientWidth, ui.frontier - PAD));
  }
  edgeCue();
  // A #T012 style link opens straight onto that task.
  const linked = decodeURIComponent(location.hash.slice(1));
  if (first && linked === 'board') setMode('board');
  if (first && ui.model.byId.has(linked)) select(linked, { fly: true });
  connect();
}

function trackChanges(view) {
  const next = new Map(view.tasks.map((t) => [t.id, `${t.status}|${t.holder || ''}`]));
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
  $('live-text').textContent = text;
}

function showSignIn(message = '') {
  if (source) { source.close(); source = null; }
  ui.view = null;
  ui.shown = false;
  ui.previous = null;
  ui.unseen.clear();
  ui.selected = null;
  ui.member = null;
  for (const node of ui.nodes.values()) node.remove();
  ui.nodes.clear();
  ui.cards.clear();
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
$('view-map').addEventListener('click', () => setMode('map'));
$('map').addEventListener('scroll', edgeCue, { passive: true });
const page = (direction) => {
  const map = $('map');
  const behavior = matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth';
  map.scrollBy({ left: direction * (map.clientWidth - COL), behavior });
};
$('map-before').addEventListener('click', () => page(-1));
$('map-after').addEventListener('click', () => page(1));
addEventListener('resize', edgeCue);
$('view-board').addEventListener('click', () => setMode('board'));
$('inspect-close').addEventListener('click', closeInspector);
$('map-svg').addEventListener('keydown', spatialMove);
document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && ui.selected && !event.defaultPrevented) closeInspector();
});
// Keep elapsed times current between server events without fetching.
setInterval(() => { if (ui.view && !document.hidden) render(); }, 30000);

redeemTicket().then(load);
