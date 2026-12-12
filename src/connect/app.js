'use strict';

// Clear the one-time browser capability before reading page state or making a request.
const initialFragment = location.hash;
history.replaceState(null, '', location.pathname + location.search);
const capability = /^#([0-9a-f]{64})$/.exec(initialFragment)?.[1] || '';

const $ = (id) => document.getElementById(id);
const FLOW_TIMEOUT_MS = 180 * 1000;
const LOOPBACK = new Set(['127.0.0.1', 'localhost', '[::1]', '::1']);

let flow = null;
let flowState = 'loading';
let flowDeadline = 0;
let deadlineTimer = null;
let submitController = null;
let deferredSubmitOutcome = null;
let cancelReturnState = null;
let dashboardHref = null;

function setFeedback(message) {
  const feedback = $('connect-feedback');
  feedback.textContent = message;
  feedback.hidden = !message;
}

function setStatus(message) {
  $('connect-status').textContent = message;
}

function formControlsDisabled(disabled) {
  for (const control of $('connect-form').querySelectorAll('input, button')) control.disabled = disabled;
}

function clearSecret() {
  $('connect-secret').value = '';
  $('connect-secret').removeAttribute('aria-invalid');
}

function clearDeadline() {
  if (deadlineTimer) clearInterval(deadlineTimer);
  deadlineTimer = null;
}

function terminal(state, title, message) {
  if (['complete', 'cancelled', 'expired', 'failed'].includes(flowState)) return;
  flowState = state;
  clearDeadline();
  clearSecret();
  formControlsDisabled(true);
  $('connect-form').hidden = true;
  $('connect-cancel').hidden = true;
  $('completion-title').textContent = title;
  $('completion-message').textContent = message;
  $('completion').hidden = false;
  $('dashboard-link').hidden = true;
  if (state !== 'complete') dashboardHref = null;
  setFeedback('');
  setStatus('This connection request has ended.');
}

function failed(message = 'The connection could not be completed. Start a new connection from your agent.') {
  terminal('failed', 'Connection failed', message);
}

function expired() {
  if (flowState === 'complete' || flowState === 'cancelled' || flowState === 'failed') return;
  submitController?.abort();
  terminal('expired', 'Connection expired', 'This temporary page has expired. Start a new connection from your agent.');
}

function startDeadline() {
  flowDeadline = Date.now() + FLOW_TIMEOUT_MS;
  const update = () => {
    const seconds = Math.max(0, Math.ceil((flowDeadline - Date.now()) / 1000));
    if (!seconds) { expired(); return; }
    const minutes = Math.ceil(seconds / 60);
    setStatus(`This temporary page expires in ${minutes} ${minutes === 1 ? 'minute' : 'minutes'}.`);
  };
  update();
  deadlineTimer = setInterval(update, 1000);
}

function validDestination(server) {
  let url;
  try { url = new URL(server); } catch { return null; }
  if (url.username || url.password || url.search || url.hash || (url.pathname !== '/' && url.pathname !== '')) return null;
  const isLoopback = LOOPBACK.has(url.hostname.toLowerCase());
  if (url.protocol !== 'https:' && !(url.protocol === 'http:' && isLoopback)) return null;
  return url;
}

function requestHeaders() {
  return { 'Content-Type': 'application/json', 'X-Hypercoop-Flow': capability };
}

async function loadContext() {
  if (!capability) {
    failed('This connection link is missing its one-time code. Start a new connection from your agent.');
    return;
  }
  try {
    const response = await fetch('/context', {
      method: 'POST', headers: requestHeaders(), body: '{}', cache: 'no-store',
    });
    if (!response.ok) {
      terminal('expired', 'Connection unavailable', 'This connection request is invalid or expired. Start a new connection from your agent.');
      return;
    }
    const context = await response.json();
    const destination = validDestination(context.server);
    if (!destination || !['create', 'join'].includes(context.action)
      || typeof context.project !== 'string' || !context.project) {
      failed();
      return;
    }
    flow = { action: context.action, server: destination, project: context.project };
    const actionLabel = context.action === 'create' ? 'Create a session' : 'Join a session';
    $('connect-action').textContent = actionLabel;
    $('connect-server').textContent = destination.origin;
    $('connect-project').textContent = context.project;
    $('request-summary').hidden = false;
    $('connect-form').hidden = false;
    $('connect-cancel').hidden = false;
    $('connect-secret').autocomplete = 'new-password';
    if (context.action === 'create') {
      $('secret-label').textContent = 'Server administrator secret';
      $('secret-hint').textContent = 'Enter the administrator secret for this server.';
      $('connect-submit').textContent = 'Create session';
      $('confirm-text').textContent = `I confirm creating a session on ${destination.origin} for this project.`;
    } else {
      $('secret-label').textContent = 'Invitation key';
      $('secret-hint').textContent = 'Enter the invitation key provided by the session host.';
      $('connect-submit').textContent = 'Join session';
      $('confirm-text').textContent = `I confirm joining a session on ${destination.origin} for this project.`;
    }
    document.title = `${context.action === 'create' ? 'Create' : 'Join'} session · Hypercoop`;
    flowState = 'ready';
    startDeadline();
    $('connect-name').focus();
  } catch {
    failed('The local connection service could not be reached. Start a new connection from your agent.');
  }
}

function invalid(control, message) {
  control.setAttribute('aria-invalid', 'true');
  setFeedback(message);
  control.focus();
}

function safeDashboardUrl(value) {
  if (typeof value !== 'string' || !value) return null;
  try {
    const url = new URL(value);
    if (url.origin !== flow.server.origin || url.username || url.password) return null;
    return url.href;
  } catch { return null; }
}

function finishSubmit(result) {
  if (flowState === 'complete' || flowState === 'cancelled' || flowState === 'expired' || flowState === 'failed') return;
  if (flowState === 'cancelling') {
    deferredSubmitOutcome = { ok: true, result };
    return;
  }
  if (!result || result.ok !== true) {
    failed();
    return;
  }
  flowState = 'complete';
  clearDeadline();
  clearSecret();
  formControlsDisabled(true);
  $('connect-form').hidden = true;
  $('connect-cancel').hidden = true;
  $('completion-title').textContent = 'Session connected';
  $('completion-message').textContent = result.dashboard_url
    ? 'Your session is ready. Open its signed-in dashboard when you are ready.'
    : 'Your session is ready. Ask your agent to open its dashboard.';

  const warning = typeof result.warning === 'string' ? result.warning.trim() : '';
  dashboardHref = safeDashboardUrl(result.dashboard_url);
  const warningBox = $('completion-warning');
  const warningAck = $('warning-ack-wrap');
  const warningCheck = $('connect-warning-ack');
  if (warning) {
    warningBox.textContent = warning;
    warningBox.hidden = false;
    warningAck.hidden = !dashboardHref;
    warningCheck.checked = false;
  } else {
    warningBox.textContent = '';
    warningBox.hidden = true;
    warningAck.hidden = true;
  }

  const link = $('dashboard-link');
  if (dashboardHref && (!warning || warningCheck.checked)) {
    link.href = dashboardHref;
    link.hidden = false;
  }
  if (result.dashboard_url && !dashboardHref) {
    $('completion-message').textContent = 'The session is ready, but its dashboard link did not match the confirmed server. Ask your agent to open the dashboard.';
  }
  $('completion').hidden = false;
  setStatus('Connection completed.');
}

function submitFailed() {
  if (flowState === 'cancelling') {
    deferredSubmitOutcome = { ok: false };
    return;
  }
  failed();
}

async function submit(event) {
  event.preventDefault();
  if (flowState !== 'ready' || !flow) return;
  setFeedback('');
  const nameInput = $('connect-name');
  const ownerInput = $('connect-owner');
  const secretInput = $('connect-secret');
  const name = nameInput.value.trim();
  const owner = ownerInput.value.trim();
  const secret = secretInput.value.trim();

  if (!/^[a-z0-9-]{1,48}$/.test(name)) {
    invalid(nameInput, 'Session names use lowercase letters, numbers, and dashes, up to 48 characters.');
    return;
  }
  if (!owner || owner.length > 64 || /[\u0000-\u001f\u007f]/.test(owner)) {
    invalid(ownerInput, 'Enter your name using up to 64 characters.');
    return;
  }
  if (!secret || secret.length > 4096) {
    invalid(secretInput, 'Enter the secret provided for this server or invitation.');
    return;
  }
  if (!$('connect-confirm').checked) {
    invalid($('connect-confirm'), 'Confirm the action, destination, and project before continuing.');
    return;
  }

  nameInput.value = name;
  ownerInput.value = owner;
  const payload = JSON.stringify({ name, owner, secret });
  clearSecret();
  flowState = 'submitting';
  formControlsDisabled(true);
  $('connect-cancel').disabled = false;
  $('connect-submit').textContent = 'Connecting…';
  setStatus('Sending the request to the confirmed destination…');
  submitController = new AbortController();
  try {
    const response = await fetch('/submit', {
      method: 'POST', headers: requestHeaders(), body: payload, cache: 'no-store', signal: submitController.signal,
    });
    if (flowState === 'expired' || flowState === 'cancelled') return;
    if (!response.ok) { submitFailed(); return; }
    const result = await response.json();
    finishSubmit(result);
  } catch {
    if (flowState !== 'cancelled' && flowState !== 'expired') submitFailed();
  } finally {
    submitController = null;
  }
}

async function cancel() {
  if (!capability || !['ready', 'submitting'].includes(flowState)) return;
  cancelReturnState = flowState;
  flowState = 'cancelling';
  clearSecret();
  $('connect-cancel').disabled = true;
  setStatus('Cancelling this connection…');
  setFeedback('');
  try {
    const response = await fetch('/cancel', {
      method: 'POST', headers: requestHeaders(), body: '{}', cache: 'no-store',
    });
    if (!response.ok) throw new Error('cancel failed');
    submitController?.abort();
    terminal('cancelled', 'Connection cancelled', 'This request has ended. Start a new connection from your agent if you still want to proceed.');
  } catch {
    if (flowState !== 'cancelling') return;
    flowState = cancelReturnState || 'ready';
    const deferred = deferredSubmitOutcome;
    deferredSubmitOutcome = null;
    if (deferred) {
      if (deferred.ok) finishSubmit(deferred.result);
      else submitFailed();
      return;
    }
    terminal('failed', 'Could not cancel connection', 'Could not confirm cancellation. Close this page; the request will expire automatically. Start a new connection from your agent if needed.');
  }
}

$('connect-form').addEventListener('submit', submit);
$('connect-cancel').addEventListener('click', cancel);
$('connect-warning-ack').addEventListener('change', (event) => {
  const link = $('dashboard-link');
  if (!event.currentTarget.checked || !dashboardHref) { link.hidden = true; return; }
  link.href = dashboardHref;
  link.hidden = false;
});

for (const input of document.querySelectorAll('#connect-form input')) {
  input.addEventListener('input', () => {
    input.removeAttribute('aria-invalid');
    setFeedback('');
  });
  input.addEventListener('change', () => {
    input.removeAttribute('aria-invalid');
    setFeedback('');
  });
}

loadContext();
