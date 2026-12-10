use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use hypercoop::session_server::serve;
use hypercoop::session_store::SessionStore;

const CSP: &str = "content-security-policy: default-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

fn start() -> (tempfile::TempDir, SocketAddr) {
    let directory = tempfile::tempdir().unwrap();
    let store = SessionStore::open(&directory.path().join("sessions.sqlite")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let admin = "a".repeat(64);
    thread::spawn(move || serve(listener, store, &admin).unwrap());
    (directory, address)
}

/// Returns the status, the lowercased head, and the body.
fn get(address: SocketAddr, method: &str, path: &str) -> (u16, String, String) {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    )
    .unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let split = response.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8(response[..split].to_vec())
        .unwrap()
        .to_lowercase();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    (
        status,
        head,
        String::from_utf8(response[split + 4..].to_vec()).unwrap(),
    )
}

fn asset(address: SocketAddr, path: &str) -> String {
    let (status, head, body) = get(address, "GET", path);
    assert_eq!(status, 200, "{path}");
    assert!(head.contains(&CSP.to_lowercase()), "{path}");
    body
}

#[test]
fn admin_assets_are_served_under_the_session_dashboard_headers() {
    let (_directory, address) = start();
    for (path, content_type) in [
        ("/admin", "text/html; charset=utf-8"),
        ("/admin.css", "text/css; charset=utf-8"),
        ("/admin.js", "text/javascript; charset=utf-8"),
    ] {
        let (status, head, body) = get(address, "GET", path);
        assert_eq!(status, 200, "{path}");
        assert!(
            head.contains(&format!("content-type: {content_type}")),
            "{path}"
        );
        assert!(head.contains(&CSP.to_lowercase()), "{path}");
        assert!(head.contains("x-content-type-options: nosniff"), "{path}");
        assert!(head.contains("referrer-policy: no-referrer"), "{path}");
        assert!(head.contains("cache-control: no-cache"), "{path}");
        assert!(!body.is_empty());
    }
    assert_eq!(get(address, "POST", "/admin.js").0, 404);
    assert_eq!(get(address, "GET", "/admin.js?v=1").0, 404);
}

#[test]
fn admin_page_has_no_inline_code_and_loads_only_its_own_assets() {
    let (_directory, address) = start();
    let html = asset(address, "/admin");
    assert!(!html.contains("<style") && !html.contains("<script>"));
    assert!(!html.contains(" style=") && !html.contains(" onclick="));
    assert!(html.contains("src=\"/admin.js\"") && html.contains("href=\"/admin.css\""));
    assert!(!html.contains("http://") && !html.contains("https://"));
    assert_eq!(html.matches("<script").count(), 1);
    assert_eq!(html.matches("<link").count(), 1);
    assert!(!html.contains("type=\"password\""));
    let css = asset(address, "/admin.css");
    assert!(!css.contains("http") && !css.contains("@import"));
    assert!(css.contains("prefers-reduced-motion") && css.contains("prefers-color-scheme"));
}

#[test]
fn admin_script_source_is_free_of_unsafe_sinks_storage_and_secrets() {
    let (_directory, address) = start();
    let js = asset(address, "/admin.js");
    for banned in [
        "innerHTML",
        "outerHTML",
        "insertAdjacentHTML",
        "eval(",
        "new Function",
        "document.write",
        "localStorage",
        "sessionStorage",
        "document.cookie",
        "http://",
        "https://",
        "XMLHttpRequest",
    ] {
        assert!(!js.contains(banned), "{banned}");
    }
    assert!(!js.to_lowercase().contains("secret"));
    assert!(!js.contains("type = 'password'") && !js.contains("<input"));
    let html = asset(address, "/admin");
    // The only field is the typed session name.
    assert_eq!(html.matches("<input").count(), 1);
    // The fragment leaves the address bar before the first request.
    let start = &js[js.find("async function start").unwrap()..];
    let replace = start.find("history.replaceState").unwrap();
    assert!(start.find("location.hash").unwrap() < replace);
    assert!(replace < start.find("await api(").unwrap());
    assert!(replace < start.find("await refresh(").unwrap());
    assert_eq!(js.matches("fetch(").count(), 1);
    // Delete needs the typed name, the CSRF header, and a {confirm} body.
    assert!(js.contains("confirmMatches($('confirm-input').value, name)"));
    assert!(js.contains("{ confirm: name }"));
    assert!(js.contains("'X-HC-CSRF'"));
    assert!(js.contains("event.key === 'Escape'"));
}

const HARNESS: &str = r##"
const fs = require('node:fs');
const vm = require('node:vm');
const assert = require('node:assert');
const [jsPath, htmlPath] = process.argv.slice(2);
const js = fs.readFileSync(jsPath, 'utf8');
const html = fs.readFileSync(htmlPath, 'utf8');

// ---- pure helpers ----
const begin = js.indexOf('// pure helpers begin');
const end = js.indexOf('// pure helpers end');
const helpers = vm.runInNewContext(js.slice(begin, end) +
  ';({ formatBytes, relativeTime, sortSessions, confirmMatches, errorMessage })');
const { formatBytes, relativeTime, sortSessions, confirmMatches, errorMessage } = helpers;
assert.equal(formatBytes(0), '0 B');
assert.equal(formatBytes(1023), '1023 B');
assert.equal(formatBytes(1024), '1.00 KiB');
assert.equal(formatBytes(1536), '1.50 KiB');
assert.equal(formatBytes(5 * 1024 * 1024), '5.00 MiB');
assert.equal(formatBytes(150 * 1024 * 1024 * 1024), '150.0 GiB');
assert.equal(formatBytes(-1), 'unknown');
assert.equal(formatBytes('x'), 'unknown');
assert.equal(relativeTime(null, 1e9), 'unknown');
assert.equal(relativeTime(1000, 1000 * 1000 + 59000), 'just now');
assert.equal(relativeTime(1000, 1000 * 1000 + 60000), '1 minute ago');
assert.equal(relativeTime(1000, 1000 * 1000 + 7200000), '2 hours ago');
assert.equal(relativeTime(1000, 1000 * 1000 + 86400000 * 3), '3 days ago');
assert.equal(relativeTime(5000, 1000), 'just now');
const list = [
  { name: 'b', state_bytes: 10, last_activity_at: 5 },
  { name: 'a', state_bytes: 30, last_activity_at: null },
  { name: 'c', state_bytes: 20, last_activity_at: 9 },
];
const names = (key, dir) => sortSessions(list, key, dir).map((s) => s.name).join('');
assert.equal(names('name', 1), 'abc');
assert.equal(names('name', -1), 'cba');
assert.equal(names('size', -1), 'acb');
assert.equal(names('activity', -1), 'cba');
assert.equal(names('activity', 1), 'abc');
assert.equal(list[0].name, 'b');
assert.ok(confirmMatches('abc', 'abc'));
assert.ok(!confirmMatches('abc ', 'abc'));
assert.ok(!confirmMatches('ABC', 'abc'));
assert.ok(!confirmMatches('', ''));
assert.ok(!confirmMatches('abc', null));
assert.match(errorMessage(401), /hypercoop admin dashboard/);
assert.ok(errorMessage(403) && errorMessage(404) && errorMessage(429));

// ---- fake DOM ----
class El {
  constructor(tag) { this.tag = tag; this.children = []; this._text = ''; this.attrs = {}; this.listeners = {}; this.hidden = false; this.disabled = false; this.value = ''; this.className = ''; }
  get textContent() { return this._text + this.children.map((c) => c.textContent).join(''); }
  set textContent(v) { this._text = String(v); this.children = []; }
  append(...n) { this.children.push(...n); }
  replaceChildren(...n) { this.children = n; this._text = ''; }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  addEventListener(t, f) { (this.listeners[t] ||= []).push(f); }
  focus() { doc.activeElement = this; }
  async fire(t, ev = {}) { for (const f of this.listeners[t] || []) await f({ preventDefault() {}, ...ev }); }
}
const doc = new El('document');
const byId = {};
for (const m of html.matchAll(/id="([^"]+)"/g)) byId[m[1]] = new El('x');
for (const m of html.matchAll(/<[^>]*\bhidden\b[^>]*id="([^"]+)"/g)) byId[m[1]].hidden = true;
for (const m of html.matchAll(/<[^>]*id="([^"]+)"[^>]*\bhidden\b/g)) byId[m[1]].hidden = true;
doc.getElementById = (id) => byId[id];
doc.createElement = (t) => new El(t);
doc.hidden = false;
byId['confirm-go'].disabled = true;

const events = [];
const calls = [];
const now = Math.floor(Date.now() / 1000);
let sessions = [
  { name: 'old', repository: 'r1', members: 2, tasks_total: 4, tasks_integrated: 1, plan_revision: 3, version: 1, last_activity_at: now - 100000, status: 'idle', state_bytes: 2048 },
  { name: '<b>x</b>', repository: '<i>r2</i>', members: 1, tasks_total: 1, tasks_integrated: 0, plan_revision: 1, version: 1, last_activity_at: null, status: 'dormant', state_bytes: 12 },
  { name: 'fresh', repository: 'r3', members: 3, tasks_total: 2, tasks_integrated: 2, plan_revision: 7, version: 1, last_activity_at: now - 5, status: 'active', state_bytes: 4096 },
];
const ticket = 'ab'.repeat(32);
const location = { hash: '#ticket=' + ticket, pathname: '/admin', search: '' };
const history = { replaceState(...a) { events.push('replaceState'); location.hash = ''; } };
const json = (status, body) => ({ ok: status >= 200 && status < 300, status, json: async () => body });
async function fetchStub(path, init = {}) {
  events.push('fetch');
  calls.push({ path, init });
  if (path === '/api/v1/admin/login') return json(200, { csrf: 'tok-123' });
  if (path === '/api/v1/admin/sessions') return json(200, { sessions, session_count: sessions.length, database_bytes: 3 * 1024 * 1024 });
  if (path.endsWith('/delete')) {
    const name = decodeURIComponent(path.split('/')[5]);
    sessions = sessions.filter((s) => s.name !== name);
    return json(204, null);
  }
  if (path === '/api/v1/admin/logout') return json(204, null);
  return json(404, null);
}
const intervals = [];
const context = vm.createContext({
  document: doc, location, history, fetch: fetchStub,
  setInterval: (f, ms) => { intervals.push(ms); return 1; }, clearInterval() {},
});
const settle = async (cond) => { for (let i = 0; i < 200 && !cond(); i++) await new Promise((r) => setImmediate(r)); assert.ok(cond(), 'timed out'); };
const rowsText = () => byId.rows.children.map((tr) => tr.children.map((td) => td.textContent));

(async () => {
  vm.runInContext(js, context);
  await settle(() => byId.rows.children.length === 3);
  // The fragment is cleared before any network call, and login sends the ticket as JSON.
  assert.deepEqual(events.slice(0, 2), ['replaceState', 'fetch']);
  assert.equal(location.hash, '');
  assert.equal(calls[0].path, '/api/v1/admin/login');
  assert.equal(calls[0].init.method, 'POST');
  assert.equal(calls[0].init.headers['Content-Type'], 'application/json');
  assert.deepEqual(JSON.parse(calls[0].init.body), { ticket });
  assert.equal(calls[1].path, '/api/v1/admin/sessions');
  assert.deepEqual(intervals, [30000]);
  // Totals and default sort: last activity descending, unknown last.
  assert.equal(byId.count.textContent, '3');
  assert.equal(byId.dbsize.textContent, '3.00 MiB');
  assert.equal(byId.main.hidden, false);
  assert.equal(byId.signin.hidden, true);
  const rows = rowsText();
  assert.deepEqual(rows.map((r) => r[0]), ['fresh', 'old', '<b>x</b>']);
  assert.equal(rows[0][1], 'r3');
  assert.equal(rows[0][3], '2 / 2');
  assert.equal(rows[0][5], '4.00 KiB');
  assert.equal(byId.rows.children[0].children[5].attrs.title, '4096 bytes');
  assert.match(rows[0][6], /^just now \(/);
  assert.match(rows[1][6], /^1 day ago \(/);
  assert.equal(rows[2][6], 'unknown');
  assert.match(rows[0][7], /active/);
  assert.match(rows[2][7], /dormant/);
  assert.equal(byId.th_activity, undefined);
  assert.equal(byId['th-activity'].attrs['aria-sort'], 'descending');
  // Sorting by name, then toggling.
  await byId['sort-name'].fire('click');
  assert.deepEqual(rowsText().map((r) => r[0]), ['<b>x</b>', 'fresh', 'old']);
  assert.equal(byId['th-name'].attrs['aria-sort'], 'ascending');
  await byId['sort-name'].fire('click');
  assert.deepEqual(rowsText().map((r) => r[0]), ['old', 'fresh', '<b>x</b>']);
  await byId['sort-size'].fire('click');
  assert.deepEqual(rowsText().map((r) => r[0]), ['fresh', 'old', '<b>x</b>']);
  // Delete: the confirm button stays off until the exact name is typed.
  const deleteButton = byId.rows.children[0].children[8].children[0];
  assert.equal(deleteButton.disabled, false);
  await deleteButton.listeners.click[0]();
  assert.equal(byId.overlay.hidden, false);
  assert.equal(byId['confirm-name'].textContent, 'fresh');
  assert.equal(doc.activeElement, byId['confirm-input']);
  assert.equal(byId['confirm-go'].disabled, true);
  byId['confirm-input'].value = 'fres';
  await byId['confirm-input'].fire('input');
  assert.equal(byId['confirm-go'].disabled, true);
  const before = calls.length;
  await byId.confirm.fire('submit');
  assert.equal(calls.length, before, 'no request without the exact name');
  // Escape cancels and returns focus.
  await doc.fire('keydown', { key: 'Escape' });
  assert.equal(byId.overlay.hidden, true);
  assert.equal(doc.activeElement, deleteButton);
  await deleteButton.listeners.click[0]();
  byId['confirm-input'].value = 'fresh';
  await byId['confirm-input'].fire('input');
  assert.equal(byId['confirm-go'].disabled, false);
  await byId.confirm.fire('submit');
  const del = calls.find((c) => c.path.endsWith('/delete'));
  assert.equal(del.path, '/api/v1/admin/sessions/fresh/delete');
  assert.equal(del.init.method, 'POST');
  assert.equal(del.init.headers['X-HC-CSRF'], 'tok-123');
  assert.equal(del.init.headers['Content-Type'], 'application/json');
  assert.deepEqual(JSON.parse(del.init.body), { confirm: 'fresh' });
  assert.equal(byId.overlay.hidden, true);
  assert.equal(calls[calls.length - 1].path, '/api/v1/admin/sessions');
  assert.equal(byId.count.textContent, '2');
  assert.match(byId.message.textContent, /Deleted session fresh/);
  // The token is not in the DOM or URL.
  const everything = JSON.stringify([byId, location]);
  assert.ok(!everything.includes('tok-123'));
  // Logout clears state.
  await byId.logout.fire('click');
  assert.equal(calls[calls.length - 1].path, '/api/v1/admin/logout');
  assert.equal(byId.signin.hidden, false);
  assert.equal(byId.main.hidden, true);
  assert.equal(byId.rows.children.length, 0);
  console.log('ok');
})().catch((e) => { console.error(e); process.exit(1); });
"##;

/// Runs the helpers and a full login, list, delete, logout flow against a fake DOM under Node.
#[test]
fn admin_page_flow_runs_against_a_fake_dom_under_node() {
    let node = Command::new("node").arg("--version").output();
    if node.map(|o| !o.status.success()).unwrap_or(true) {
        eprintln!("node not found: skipping the admin page harness");
        return;
    }
    let (directory, address) = start();
    let js = asset(address, "/admin.js");
    let html = asset(address, "/admin");
    let (js_path, html_path) = (
        directory.path().join("admin.js"),
        directory.path().join("admin.html"),
    );
    std::fs::write(&js_path, js).unwrap();
    std::fs::write(&html_path, html).unwrap();
    let mut child = Command::new("node")
        .arg("-")
        .arg(&js_path)
        .arg(&html_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(HARNESS.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
