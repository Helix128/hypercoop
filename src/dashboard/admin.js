'use strict';

// pure helpers begin
function formatBytes(bytes) {
  let n = Number(bytes);
  if (!Number.isFinite(n) || n < 0) return 'unknown';
  if (n < 1024) return n + ' B';
  const units = ['KiB', 'MiB', 'GiB', 'TiB'];
  const text = () => n.toFixed(n < 10 ? 2 : 1);
  let i = 0;
  n /= 1024;
  // Roll over when rounding reaches 1024 so 1048575 shows as 1.00 MiB.
  while (i < units.length - 1 && Number(text()) >= 1024) {
    n /= 1024;
    i++;
  }
  return text() + ' ' + units[i];
}

// ISO text of a time in seconds since the epoch, or null when it is missing or outside the Date range.
function isoTime(at) {
  if (at === null || at === undefined || at === '') return null;
  const ms = Number(at) * 1000;
  if (!Number.isFinite(ms) || ms < 0 || ms > 8.64e15) return null;
  return new Date(ms).toISOString();
}

// `at` is in seconds since the epoch, `nowMs` in milliseconds; null means unknown.
function relativeTime(at, nowMs) {
  if (isoTime(at) === null) return 'unknown';
  const seconds = Math.floor(nowMs / 1000) - Number(at);
  if (seconds < 60) return 'just now';
  const plural = (n, unit) => n + ' ' + unit + (n === 1 ? '' : 's') + ' ago';
  if (seconds < 3600) return plural(Math.floor(seconds / 60), 'minute');
  if (seconds < 86400) return plural(Math.floor(seconds / 3600), 'hour');
  return plural(Math.floor(seconds / 86400), 'day');
}

// key: 'name' | 'size' | 'activity'; dir: 1 ascending, -1 descending. Unknown activity sorts as oldest.
function sortSessions(list, key, dir) {
  const value = (s) =>
    key === 'size' ? Number(s.state_bytes) || 0
    : key === 'activity' ? (s.last_activity_at === null || s.last_activity_at === undefined ? -1 : Number(s.last_activity_at))
    : String(s.name);
  return list.slice().sort((a, b) => {
    const x = value(a);
    const y = value(b);
    const order = x < y ? -1 : x > y ? 1 : 0;
    return (order || (a.name < b.name ? -1 : a.name > b.name ? 1 : 0)) * (order ? dir : 1);
  });
}

function confirmMatches(typed, name) {
  return typeof name === 'string' && name.length > 0 && typed === name;
}

function errorMessage(status) {
  if (status === 401) return 'Your admin session ended. Sign in again with hypercoop admin dashboard.';
  if (status === 403) return 'The server refused the request (security check failed). Sign in again with hypercoop admin dashboard.';
  if (status === 404) return 'Not found. The session may already be gone, or the server is older and needs an upgrade.';
  if (status === 429) return 'Too many requests. Wait a minute and try again.';
  return 'The request failed (status ' + (Number(status) || 'unknown') + ').';
}
// pure helpers end

const $ = (id) => document.getElementById(id);
const REFRESH_MS = 30000;
const BADGE = { active: '● ', idle: '◐ ', dormant: '○ ' };

// The CSRF token lives only in this variable: never in storage, the DOM, a cookie, or the URL.
let csrf = null;
let sessions = [];
let sort = { key: 'activity', dir: -1 };
let pending = null;
let opener = null;
let timer = null;
// Bumped on logout, 401 and delete so an older in-flight refresh is ignored entirely.
let generation = 0;
let busy = false;

function show(message, isError) {
  const box = $('message');
  box.textContent = message || '';
  box.hidden = !message;
  box.className = isError ? 'error' : '';
}

function view(name) {
  $('signin').hidden = name !== 'signin';
  $('main').hidden = name !== 'main';
  $('actions').hidden = name !== 'main';
}

function signedOut(message, isError) {
  generation++;
  csrf = null;
  sessions = [];
  closeConfirm(false);
  if (timer !== null) clearInterval(timer);
  timer = null;
  $('rows').replaceChildren();
  view('signin');
  show(message, isError);
}

async function api(method, path, body) {
  const headers = {};
  if (body !== undefined) {
    headers['Content-Type'] = 'application/json';
    if (csrf !== null) headers['X-HC-CSRF'] = csrf;
  }
  const response = await fetch(path, {
    method,
    headers,
    credentials: 'same-origin',
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!response.ok) {
    const error = new Error('http');
    error.status = response.status;
    throw error;
  }
  return response;
}

function fail(error) {
  if (error && error.status === 401) {
    signedOut(errorMessage(401), true);
    return;
  }
  show(errorMessage(error && error.status), true);
}

function cell(row, text, className) {
  const td = document.createElement('td');
  td.textContent = text;
  if (className) td.className = className;
  row.append(td);
  return td;
}

function render() {
  const now = Date.now();
  const rows = sortSessions(sessions, sort.key, sort.dir).map((s) => {
    const row = document.createElement('tr');
    cell(row, String(s.name));
    cell(row, String(s.repository));
    cell(row, String(s.members), 'num');
    cell(row, s.tasks_integrated + ' / ' + s.tasks_total, 'num');
    cell(row, String(s.plan_revision), 'num');
    cell(row, formatBytes(s.state_bytes), 'num').setAttribute('title', s.state_bytes + ' bytes');
    const iso = isoTime(s.last_activity_at);
    const activity = cell(row, iso === null ? 'unknown' : relativeTime(s.last_activity_at, now) + ' (' + iso + ')');
    if (iso !== null) activity.setAttribute('title', iso);
    const status = ['active', 'idle', 'dormant'].includes(s.status) ? s.status : 'dormant';
    const badge = document.createElement('span');
    badge.className = 'badge ' + status;
    badge.textContent = BADGE[status] + status;
    cell(row, '').append(badge);
    const del = document.createElement('button');
    del.type = 'button';
    del.textContent = 'Delete';
    del.setAttribute('aria-label', 'Delete session ' + s.name);
    del.disabled = csrf === null;
    del.addEventListener('click', () => openConfirm(String(s.name), del));
    cell(row, '').append(del);
    return row;
  });
  $('rows').replaceChildren(...rows);
  $('count').textContent = String(sessions.length);
  $('empty').hidden = sessions.length > 0;
  $('table').hidden = sessions.length === 0;
  for (const key of ['name', 'size', 'activity']) {
    $('th-' + key).setAttribute('aria-sort', sort.key === key ? (sort.dir === 1 ? 'ascending' : 'descending') : 'none');
  }
  $('note').hidden = csrf !== null;
}

async function refresh(quiet) {
  const mine = generation;
  try {
    const overview = await (await api('GET', '/api/v1/admin/sessions')).json();
    if (mine !== generation) return false;
    sessions = Array.isArray(overview.sessions) ? overview.sessions : [];
    $('dbsize').textContent = formatBytes(overview.database_bytes);
    $('dbsize').setAttribute('title', overview.database_bytes + ' bytes');
    show('');
    render();
    $('count').textContent = String(Number(overview.session_count) || sessions.length);
    $('updated').textContent = 'Updated ' + new Date().toISOString();
    view('main');
    return true;
  } catch (error) {
    if (mine !== generation) return false;
    if (quiet && error && error.status === 401) signedOut(null, false);
    else if (error && error.status === undefined) show('Could not reach the server.', true);
    else fail(error);
    return false;
  }
}

function sortBy(key) {
  sort = sort.key === key ? { key, dir: -sort.dir } : { key, dir: key === 'name' ? 1 : -1 };
  render();
}

// ---------- delete confirmation ----------

function openConfirm(name, from) {
  pending = name;
  opener = from;
  $('confirm-name').textContent = name;
  $('confirm-input').value = '';
  $('confirm-go').disabled = true;
  $('confirm-error').hidden = true;
  $('overlay').hidden = false;
  $('confirm-input').focus();
}

function closeConfirm(restore) {
  pending = null;
  $('confirm-input').disabled = false;
  $('confirm-cancel').disabled = false;
  $('overlay').hidden = true;
  $('confirm-input').value = '';
  $('confirm-go').disabled = true;
  if (restore && opener && opener.isConnected !== false) opener.focus();
  opener = null;
}

async function submitDelete(event) {
  event.preventDefault();
  const name = pending;
  if (busy || !confirmMatches($('confirm-input').value, name) || csrf === null) return;
  busy = true;
  lock(true);
  const mine = ++generation;
  try {
    await api('POST', '/api/v1/admin/sessions/' + encodeURIComponent(name) + '/delete', { confirm: name });
  } catch (error) {
    busy = false;
    if (mine !== generation) return;
    lock(false);
    if (error && error.status === 401) return fail(error);
    $('confirm-error').textContent = error && error.status !== undefined ? errorMessage(error.status) : 'Could not reach the server.';
    $('confirm-error').hidden = false;
    return;
  }
  busy = false;
  if (mine !== generation) return;
  generation++;
  closeConfirm(false);
  if (await refresh()) {
    show('Deleted session ' + name + '.', false);
    $('refresh').focus();
  }
}

// While a delete is in flight the panel ignores input, Enter, and clicks.
function lock(on) {
  $('confirm-input').disabled = on;
  $('confirm-cancel').disabled = on;
  $('confirm-go').disabled = on || !confirmMatches($('confirm-input').value, pending);
}

function keydown(event) {
  if ($('overlay').hidden) return;
  if (busy) {
    event.preventDefault();
  } else if (event.key === 'Escape') {
    event.preventDefault();
    closeConfirm(true);
  } else if (event.key === 'Tab') {
    const order = [$('confirm-input'), $('confirm-cancel'), $('confirm-go')].filter((el) => !el.disabled);
    const at = order.indexOf(document.activeElement);
    if (order.length === 0) return event.preventDefault();
    const next = order[(at + (event.shiftKey ? order.length - 1 : 1)) % order.length];
    event.preventDefault();
    next.focus();
  }
}

// ---------- start ----------

async function start() {
  // A #ticket=<64 hex> fragment signs in once. It leaves the address bar before any request.
  const match = /^#ticket=(.*)$/.exec(location.hash);
  if (match) history.replaceState(null, '', location.pathname + location.search);
  let failure = null;
  if (match && /^[0-9a-f]{64}$/.test(match[1])) {
    try {
      const login = await (await api('POST', '/api/v1/admin/login', { ticket: match[1] })).json();
      csrf = typeof login.csrf === 'string' ? login.csrf : null;
    } catch (error) {
      failure = error;
    }
  } else if (match) {
    failure = { status: 401 };
  }
  if (failure) {
    signedOut(failure.status === undefined ? 'Could not reach the server.' : errorMessage(failure.status), true);
    return;
  }
  // Without a ticket the cookie may still allow reading, but deleting needs a new ticket.
  if (await refresh(true)) timer = setInterval(() => { if (!document.hidden) refresh(); }, REFRESH_MS);
}

$('refresh').addEventListener('click', () => refresh());
$('sort-name').addEventListener('click', () => sortBy('name'));
$('sort-size').addEventListener('click', () => sortBy('size'));
$('sort-activity').addEventListener('click', () => sortBy('activity'));
$('confirm').addEventListener('submit', submitDelete);
$('confirm-cancel').addEventListener('click', () => { if (!busy) closeConfirm(true); });
$('confirm-input').addEventListener('input', () => {
  if (!busy) $('confirm-go').disabled = !confirmMatches($('confirm-input').value, pending);
});
$('logout').addEventListener('click', async () => {
  try {
    await api('POST', '/api/v1/admin/logout', undefined);
  } catch {
    // The cookie expires on its own; local state is cleared either way.
  }
  signedOut('Signed out.', false);
});
document.addEventListener('keydown', keydown);
document.addEventListener('visibilitychange', () => { if (!document.hidden && timer !== null) refresh(); });
start();
