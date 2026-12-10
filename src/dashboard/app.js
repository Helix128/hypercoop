'use strict';
// Placeholder client: sign in, read state, and refetch on each version event.
const form = document.getElementById('login');
const list = document.getElementById('tasks');
const status = document.getElementById('status');
let source = null;
let lastLoad = 0;
let pending = null;

async function load() {
  lastLoad = Date.now();
  const response = await fetch('/api/v1/dashboard/state');
  if (!response.ok) {
    if (source) source.close();
    source = null;
    form.hidden = false;
    status.textContent = 'Sign in to view the session.';
    return;
  }
  const view = await response.json();
  form.hidden = true;
  status.textContent = `${view.name}, version ${view.version}`;
  list.replaceChildren(...view.tasks.map((task) => {
    const item = document.createElement('li');
    item.textContent = `${task.id}: ${task.status}`;
    return item;
  }));
  if (!source) {
    source = new EventSource('/api/v1/dashboard/events');
    source.addEventListener('version', refresh);
  }
}

// Coalesce refetches to at most one every 2 s.
function refresh() {
  if (pending) return;
  pending = setTimeout(() => { pending = null; load(); }, Math.max(0, lastLoad + 2000 - Date.now()));
}

form.addEventListener('submit', async (event) => {
  event.preventDefault();
  const data = new FormData(form);
  const response = await fetch('/api/v1/dashboard/login', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ session: data.get('session'), token: data.get('token') }),
  });
  if (response.ok) load(); else status.textContent = 'Sign-in failed.';
});

load();
