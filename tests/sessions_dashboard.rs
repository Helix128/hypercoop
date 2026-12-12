use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

use hypercoop::session_server::serve;
use hypercoop::session_store::SessionStore;
use serde_json::{Value, json};

const NAME: &str = "dash-session";
const CSP: &str = "content-security-policy: default-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

struct Setup {
    _directory: tempfile::TempDir,
    address: SocketAddr,
    host: Value,
    member: Value,
}

fn start() -> Setup {
    let directory = tempfile::tempdir().unwrap();
    let store = SessionStore::open(&directory.path().join("sessions.sqlite")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let admin = "a".repeat(64);
    let server_admin = admin.clone();
    thread::spawn(move || serve(listener, store, &server_admin).unwrap());
    let hashes =
        json!({"prd": "a".repeat(64), "architecture": "b".repeat(64), "tasks": "c".repeat(64)});
    let create = json!({
        "name": NAME, "owner": "Host",
        "plan": {"repository": "github.com/team/project", "hashes": hashes, "tasks": [{
            "id": "T001", "description": "Feature", "completed": false, "dependencies": [],
            "acceptance": ["AC-001"], "files": ["src/main.rs"], "class": "impl",
        }]}
    });
    let host = call(
        address,
        "POST",
        "/api/v1/sessions",
        &[&bearer(&admin)],
        &create,
    );
    assert_eq!(host.0, 201);
    let join = json!({
        "invitation": host.2["invitation"]["key"], "owner": "Member",
        "repository": "github.com/team/project", "hashes": hashes,
    });
    let member = call(
        address,
        "POST",
        &format!("/api/v1/sessions/{NAME}/join"),
        &[],
        &join,
    );
    assert_eq!(member.0, 201);
    Setup {
        _directory: directory,
        address,
        host: host.2,
        member: member.2,
    }
}

fn bearer(token: &str) -> String {
    format!("Authorization: Bearer {token}")
}

fn cookie(token: &str) -> String {
    format!("Cookie: hc_dash={NAME}:{token}")
}

fn token(credentials: &Value) -> &str {
    credentials["token"].as_str().unwrap()
}

fn open(address: SocketAddr, method: &str, path: &str, headers: &[&str], body: &str) -> TcpStream {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    )
    .unwrap();
    for header in headers {
        write!(stream, "{header}\r\n").unwrap();
    }
    write!(stream, "\r\n{body}").unwrap();
    stream
}

/// Returns the status, the lowercased head, and the raw body.
fn raw(
    address: SocketAddr,
    method: &str,
    path: &str,
    headers: &[&str],
    body: &str,
) -> (u16, String, Vec<u8>) {
    let mut response = Vec::new();
    open(address, method, path, headers, body)
        .read_to_end(&mut response)
        .unwrap();
    let split = response.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8(response[..split].to_vec())
        .unwrap()
        .to_lowercase();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, head, response[split + 4..].to_vec())
}

fn call(
    address: SocketAddr,
    method: &str,
    path: &str,
    headers: &[&str],
    body: &Value,
) -> (u16, String, Value) {
    let mut headers = headers.to_vec();
    headers.push("Content-Type: application/json");
    let (status, head, body) = raw(address, method, path, &headers, &body.to_string());
    let body = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    };
    (status, head, body)
}

/// Reads from an event stream until `needle` has appeared `count` times.
fn read_until(stream: &mut TcpStream, seen: &mut String, needle: &str, count: usize) {
    let mut buffer = [0; 1024];
    while seen.matches(needle).count() < count {
        let read = stream.read(&mut buffer).unwrap();
        assert!(read > 0, "stream closed early: {seen}");
        seen.push_str(std::str::from_utf8(&buffer[..read]).unwrap());
    }
}

#[test]
fn dashboard_login_sets_scoped_cookie_and_reads_state() {
    let setup = start();
    let address = setup.address;
    let member = token(&setup.member);
    let login = "/api/v1/dashboard/login";

    let (status, head, _) = call(
        address,
        "POST",
        login,
        &[],
        &json!({"session": NAME, "token": member}),
    );
    assert_eq!(status, 204);
    let set_cookie = head
        .lines()
        .find(|line| line.starts_with("set-cookie:"))
        .unwrap();
    assert_eq!(
        set_cookie,
        format!(
            "set-cookie: hc_dash={NAME}:{member}; httponly; secure; samesite=strict; path=/api/v1/dashboard; max-age=43200"
        )
    );

    let wrong = call(
        address,
        "POST",
        login,
        &[],
        &json!({"session": NAME, "token": "f".repeat(64)}),
    );
    let missing = call(
        address,
        "POST",
        login,
        &[],
        &json!({"session": "no-such-session", "token": member}),
    );
    assert_eq!(wrong.0, 401);
    assert_eq!((wrong.0, &wrong.2), (missing.0, &missing.2));
    assert!(!wrong.1.contains("set-cookie"));

    let form = raw(
        address,
        "POST",
        login,
        &["Content-Type: application/x-www-form-urlencoded"],
        &format!("session={NAME}&token={member}"),
    );
    assert_eq!(form.0, 415);
    assert!(!form.1.contains("set-cookie"));

    let state = "/api/v1/dashboard/state";
    let (status, _, view) = call(address, "GET", state, &[&cookie(member)], &Value::Null);
    assert_eq!(status, 200);
    assert_eq!(view["name"], NAME);
    assert_eq!(view["member_id"], setup.member["member_id"]);
    assert_eq!(view["tasks"][0]["status"], "ready");
    let text = view.to_string();
    for secret in [
        member,
        token(&setup.host),
        setup.host["invitation"]["key"].as_str().unwrap(),
    ] {
        assert!(!text.contains(secret));
    }

    let member_cookie = cookie(member);
    let member_bearer = bearer(member);
    let duplicate_value = format!("Cookie: hc_dash={NAME}:{member}; hc_dash={NAME}:{member}");
    let malformed = format!("Cookie: hc_dash={NAME}:{}", "F".repeat(64));
    let bad_name = format!("Cookie: hc_dash=Bad_Name:{member}");
    for headers in [
        vec![duplicate_value.as_str()],
        vec![member_cookie.as_str(), member_cookie.as_str()],
        vec![malformed.as_str()],
        vec![bad_name.as_str()],
        vec![member_bearer.as_str()],
        vec![],
    ] {
        assert_eq!(call(address, "GET", state, &headers, &Value::Null).0, 401);
    }
    // The cookie wins over Bearer on dashboard routes.
    let bad_cookie = format!("Cookie: hc_dash={NAME}:{}", "f".repeat(64));
    assert_eq!(
        call(
            address,
            "GET",
            state,
            &[&bad_cookie, &bearer(member)],
            &Value::Null
        )
        .0,
        401
    );

    // Write and legacy read routes ignore the cookie.
    let claim = format!("/api/v1/sessions/{NAME}/claim");
    let body = json!({"task_id": "T001"});
    assert_eq!(
        call(address, "POST", &claim, &[&cookie(member)], &body).0,
        401
    );
    assert_eq!(
        call(
            address,
            "GET",
            &format!("/api/v1/sessions/{NAME}"),
            &[&cookie(member)],
            &Value::Null
        )
        .0,
        401
    );
    assert_eq!(
        call(address, "POST", &claim, &[&bearer(member)], &body).0,
        200
    );

    let (status, head, _) = call(
        address,
        "POST",
        "/api/v1/dashboard/logout",
        &[],
        &Value::Null,
    );
    assert_eq!(status, 204);
    assert!(head.contains(
        "set-cookie: hc_dash=; httponly; secure; samesite=strict; path=/api/v1/dashboard; max-age=0"
    ));
}

#[test]
fn static_assets_are_served_under_strict_headers() {
    let setup = start();
    for (path, content_type) in [
        ("/", "text/html"),
        ("/app.css", "text/css"),
        ("/app.js", "text/javascript"),
        ("/fonts/barlow-condensed-700.woff2", "font/woff2"),
    ] {
        let (status, head, body) = raw(setup.address, "GET", path, &[], "");
        assert_eq!(status, 200, "{path}");
        assert!(
            head.contains(&format!("content-type: {content_type}")),
            "{path}"
        );
        assert!(head.contains(&CSP.to_lowercase()), "{path}");
        assert!(head.contains("x-content-type-options: nosniff"), "{path}");
        assert!(head.contains("referrer-policy: no-referrer"), "{path}");
        assert!(head.contains("cache-control:"), "{path}");
        if path.ends_with("woff2") {
            assert!(body.starts_with(b"wOF2"));
        }
    }
    let (_, _, html) = raw(setup.address, "GET", "/", &[], "");
    let html = String::from_utf8(html).unwrap();
    assert!(html.contains("/app.js") && html.contains("/app.css"));
    assert!(!html.contains("<style") && !html.contains("<script>"));
    for path in ["/missing", "/app.js?v=1", "/fonts/other.woff2"] {
        assert_eq!(raw(setup.address, "GET", path, &[], "").0, 404, "{path}");
    }
    assert_eq!(raw(setup.address, "POST", "/app.js", &[], "").0, 404);
}

#[test]
fn event_stream_reports_versions_respects_caps_and_closes_on_revocation() {
    let setup = start();
    let address = setup.address;
    let member = token(&setup.member);
    let host = token(&setup.host);
    let events = "/api/v1/dashboard/events";

    assert_eq!(raw(address, "GET", events, &[&bearer(member)], "").0, 401);

    let mut stream = open(address, "GET", events, &[&cookie(member)], "");
    let mut seen = String::new();
    read_until(&mut stream, &mut seen, "event: version\ndata: ", 1);
    let head = seen.to_lowercase();
    assert!(head.starts_with("http/1.1 200"));
    assert!(head.contains("content-type: text/event-stream"));
    assert!(head.contains("cache-control: no-cache"));
    assert!(head.contains("x-accel-buffering: no"));
    assert!(seen.contains("retry: 3000\n"));

    let claim = call(
        address,
        "POST",
        &format!("/api/v1/sessions/{NAME}/claim"),
        &[&bearer(member)],
        &json!({"task_id": "T001"}),
    );
    assert_eq!(claim.0, 200);
    read_until(&mut stream, &mut seen, "event: version\ndata: ", 2);
    assert!(!seen.contains(member) && !seen.contains("T001"));

    // Four streams per credential; a fifth closes the oldest instead of being refused,
    // so reloading a tab never waits for its dead stream to time out.
    let mut others: Vec<_> = (0..4)
        .map(|_| open(address, "GET", events, &[&cookie(member)], ""))
        .collect();
    for other in &mut others {
        read_until(other, &mut String::new(), "event: version", 1);
    }
    let mut rest = Vec::new();
    stream.read_to_end(&mut rest).unwrap();
    let mut stream = others.remove(0);

    // Open streams hand back their connection permits: with 6 streams and 30 idle sockets,
    // a CLI request is still accepted before the idle sockets time out.
    let mut host_streams: Vec<_> = (0..2)
        .map(|_| open(address, "GET", events, &[&cookie(host)], ""))
        .collect();
    for host_stream in &mut host_streams {
        read_until(host_stream, &mut String::new(), "event: version", 1);
    }
    let _idle: Vec<_> = (0..30)
        .map(|_| TcpStream::connect(address).unwrap())
        .collect();
    let mut health = open(address, "GET", "/api/health", &[], "");
    health
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut response = String::new();
    health.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200"));
    drop(_idle);

    let revoke = call(
        address,
        "POST",
        &format!("/api/v1/sessions/{NAME}/revoke"),
        &[&bearer(host)],
        &json!({"member_id": setup.member["member_id"]}),
    );
    assert_eq!(revoke.0, 204);
    stream.read_to_end(&mut rest).unwrap();
    for mut other in others {
        other.read_to_end(&mut rest).unwrap();
    }
    // The host stream stays open and sees the revocation as a new version.
    read_until(
        &mut host_streams[0],
        &mut String::new(),
        "event: version",
        1,
    );
    assert_eq!(raw(address, "GET", events, &[&cookie(member)], "").0, 401);
}

fn mint(setup: &Setup, credentials: &Value) -> (u16, Value) {
    let result = call(
        setup.address,
        "POST",
        "/api/v1/dashboard/ticket",
        &[&bearer(token(credentials))],
        &json!({ "session": NAME }),
    );
    (result.0, result.2)
}

fn ticket_login(setup: &Setup, body: &Value) -> (u16, String, Value) {
    call(setup.address, "POST", "/api/v1/dashboard/login", &[], body)
}

#[test]
fn ticket_signs_in_once_with_the_normal_cookie() {
    let setup = start();
    let (status, minted) = mint(&setup, &setup.member);
    assert_eq!(status, 200);
    let ticket = minted["ticket"].as_str().unwrap();
    assert_eq!(ticket.len(), 64);
    assert!(!minted.to_string().contains(token(&setup.member)));
    let (status, head, _) = ticket_login(&setup, &json!({ "ticket": ticket }));
    assert_eq!(status, 204);
    let expected = format!(
        "set-cookie: hc_dash={NAME}:{}; httponly; secure; samesite=strict; path=/api/v1/dashboard; max-age=43200",
        token(&setup.member)
    );
    assert!(head.contains(&expected), "{head}");
    let state = raw(
        setup.address,
        "GET",
        "/api/v1/dashboard/state",
        &[&cookie(token(&setup.member))],
        "",
    );
    assert_eq!(state.0, 200);
    // Reuse, unknown, malformed, and wrong-type tickets all fail like a wrong credential.
    let wrong = ticket_login(&setup, &json!({ "session": NAME, "token": "0".repeat(64) }));
    assert_eq!(wrong.0, 401);
    for body in [
        json!({ "ticket": ticket }),
        json!({ "ticket": "1".repeat(64) }),
        json!({ "ticket": "short" }),
    ] {
        let failed = ticket_login(&setup, &body);
        assert_eq!(failed.0, 401);
        assert_eq!(failed.2, wrong.2);
        assert!(!failed.1.contains("set-cookie"));
    }
}

#[test]
fn ticket_mint_checks_body_and_credential_and_login_rejects_mixed_bodies() {
    let setup = start();
    let post = |headers: &[&str], body: Value| {
        call(
            setup.address,
            "POST",
            "/api/v1/dashboard/ticket",
            headers,
            &body,
        )
        .0
    };
    let auth = bearer(token(&setup.member));
    assert_eq!(post(&[&auth], json!({})), 400);
    assert_eq!(post(&[&auth], json!({ "session": NAME, "extra": 1 })), 400);
    assert_eq!(post(&[&auth], json!({ "session": "other-session" })), 401);
    assert_eq!(post(&[], json!({ "session": NAME })), 401);
    assert_eq!(
        post(&[&bearer(&"0".repeat(64))], json!({ "session": NAME })),
        401
    );
    let (_, minted) = mint(&setup, &setup.member);
    let both =
        json!({ "ticket": minted["ticket"], "session": NAME, "token": token(&setup.member) });
    assert_eq!(ticket_login(&setup, &both).0, 400);
    // The rejected body did not consume the ticket.
    assert_eq!(
        ticket_login(&setup, &json!({ "ticket": minted["ticket"] })).0,
        204
    );
}

#[test]
fn ticket_for_a_revoked_member_fails_and_each_credential_holds_four() {
    let setup = start();
    let host_ticket = mint(&setup, &setup.host).1["ticket"].clone();
    let tickets: Vec<Value> = (0..5)
        .map(|_| mint(&setup, &setup.member).1["ticket"].clone())
        .collect();
    // The oldest of five is replaced; the other member's ticket is untouched.
    assert_eq!(
        ticket_login(&setup, &json!({ "ticket": tickets[0] })).0,
        401
    );
    assert_eq!(
        ticket_login(&setup, &json!({ "ticket": host_ticket })).0,
        204
    );
    let member_id = setup.member["member_id"].clone();
    let revoked = call(
        setup.address,
        "POST",
        &format!("/api/v1/sessions/{NAME}/revoke"),
        &[&bearer(token(&setup.host))],
        &json!({ "member_id": member_id }),
    );
    assert_eq!(revoked.0, 204);
    assert_eq!(
        ticket_login(&setup, &json!({ "ticket": tickets[1] })).0,
        401
    );
    assert_eq!(mint(&setup, &setup.member).0, 401);
}

#[test]
fn tickets_share_the_join_and_credential_limits() {
    let setup = start();
    // Setup already spent one join attempt on the member.
    for _ in 0..29 {
        assert_eq!(
            ticket_login(&setup, &json!({ "ticket": "1".repeat(64) })).0,
            401
        );
    }
    assert_eq!(
        ticket_login(&setup, &json!({ "ticket": "1".repeat(64) })).0,
        429
    );
    let setup = start();
    for _ in 0..120 {
        assert_eq!(mint(&setup, &setup.member).0, 200);
    }
    assert_eq!(mint(&setup, &setup.member).0, 429);
}

fn asset(setup: &Setup, path: &str) -> String {
    let (status, head, body) = raw(setup.address, "GET", path, &[], "");
    assert_eq!(status, 200, "{path}");
    assert!(head.contains(&CSP.to_lowercase()), "{path}");
    String::from_utf8(body).unwrap()
}

#[test]
fn dashboard_assets_have_progress_revision_and_free_moving_graph() {
    let setup = start();
    let html = asset(&setup, "/");
    let js = asset(&setup, "/app.js");
    let css = asset(&setup, "/app.css");

    // No inline script, style, or event-handler attributes; no way to turn data into markup.
    assert!(!html.contains("<style") && !html.contains("<script>"));
    assert!(!html.contains(" style=") && !html.contains(" onclick=") && !html.contains(" onload="));
    for banned in [
        "innerHTML",
        "outerHTML",
        "insertAdjacentHTML",
        "document.write",
        "eval(",
        "new Function",
    ] {
        assert!(!js.contains(banned), "app.js uses {banned}");
    }

    // Layout persistence, validation, zoom bounds, drag threshold, reduced motion.
    assert!(js.contains("`hc.layout.${session}`"));
    for needle in [
        "parseLayout",
        "Number.isFinite",
        "LAYOUT_LIMIT",
        "JSON.parse",
        "ZOOM_MIN = 0.25",
        "ZOOM_MAX = 4",
        "DRAG_PX = 4",
        "prefers-reduced-motion",
        "'wheel'",
        "ArrowLeft",
    ] {
        assert!(js.contains(needle), "app.js lacks {needle}");
    }
    assert!(css.contains("prefers-reduced-motion"));
    for id in ["map-fit", "map-reset", "revision", "history", "zoom-level"] {
        assert!(
            html.contains(&format!("id=\"{id}\"")),
            "index.html lacks {id}"
        );
    }

    // Progress labels, state fields, and the revision marker.
    for needle in [
        "'integrated'",
        "`subtasks ${",
        "'self-reported'",
        "progress_percent",
        "progress_kind",
        "progress_note",
        "subtasks_done",
        "progress_updated_at",
        "changed_in_revision",
        "plan_revision",
        "plan_history",
    ] {
        assert!(js.contains(needle), "app.js lacks {needle}");
    }

    // Nothing external: assets load only from this origin.
    for asset in [&html, &js, &css] {
        assert!(!asset.contains("http://") || asset.matches("http://").count() == 1);
        assert!(!asset.contains("https://") && !asset.contains("//cdn"));
    }
    assert!(js.matches("http://").count() == 1 && js.contains("http://www.w3.org/2000/svg"));
    assert!(!css.contains("@import") && !css.contains("url(http"));
}

/// Runs the pure helpers (percent label, layout validation, zoom clamp) under Node when present.
#[test]
fn dashboard_pure_helpers_behave_under_node() {
    let node = std::process::Command::new("node").arg("--version").output();
    if node.map(|o| !o.status.success()).unwrap_or(true) {
        eprintln!("node not found: skipping the helper harness");
        return;
    }
    let setup = start();
    let js = asset(&setup, "/app.js");
    let begin = js.find("// pure helpers begin").unwrap();
    let end = js.find("// pure helpers end").unwrap();
    let script = format!(
        r#"{}
const assert = require('node:assert');
assert.equal(clampZoom(0.01), 0.25);
assert.equal(clampZoom(99), 4);
assert.equal(clampZoom(NaN), 1);
assert.equal(clampZoom(2), 2);
assert.equal(progressPercent({{}}), null);
assert.equal(progressPercent({{ progress_percent: null, progress_kind: null }}), null);
assert.equal(progressPercent({{ progress_percent: 40, progress_kind: 'reported' }}), 40);
assert.equal(progressPercent({{ progress_percent: 40 }}), null);
assert.equal(progressLabel({{ progress_percent: 100, progress_kind: 'integrated' }}), 'integrated');
assert.equal(progressLabel({{ progress_percent: 40, progress_kind: 'subtasks', subtasks: ['a','b','c','d','e'], subtasks_done: [0, 3] }}), 'subtasks 2/5');
assert.equal(progressLabel({{ progress_percent: 10, progress_kind: 'reported' }}), 'self-reported');
assert.equal(progressLabel({{ subtasks: ['a'] }}), null);
assert.equal(layoutKey('abc'), 'hc.layout.abc');
const ids = ['T001', 'T002', 'T003', 'T004', '__proto__'];
assert.equal(parseLayout('{{oops', ids).size, 0);
assert.equal(parseLayout(null, ids).size, 0);
assert.equal(parseLayout('[1,2]', ids).size, 0);
assert.equal(parseLayout('"x"', ids).size, 0);
const good = parseLayout(JSON.stringify({{
  T001: {{ x: 10, y: -20 }}, T002: {{ x: 1e9, y: 0 }}, T003: {{ x: '5', y: 5 }},
  T999: {{ x: 1, y: 1 }}, T004: null, __proto__: {{ x: 1, y: 1 }},
}}), ids);
assert.deepEqual([...good.keys()], ['T001']);
assert.deepEqual(good.get('T001'), {{ x: 10, y: -20 }});
assert.equal(parseLayout('{{"T001":{{"x":1,"y":1e999}}}}', ids).size, 0);
"#,
        &js[begin..end]
    );
    let mut child = std::process::Command::new("node")
        .arg("-")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn dashboard_settings_requires_host_and_same_origin() {
    let setup = start();
    let path = "/api/v1/dashboard/settings";
    let host_cookie = cookie(token(&setup.host));
    let member_cookie = cookie(token(&setup.member));
    let valid = ["Origin: http://localhost", "X-Hypercoop-Request: dashboard"];
    let request = json!({"member_limit": 6});
    assert_eq!(
        call(
            setup.address,
            "POST",
            path,
            &[&host_cookie, valid[0], valid[1]],
            &request
        )
        .0,
        200
    );
    assert_eq!(
        call(
            setup.address,
            "POST",
            path,
            &[&member_cookie, valid[0], valid[1]],
            &request
        )
        .0,
        403
    );
    assert_eq!(
        call(
            setup.address,
            "POST",
            path,
            &[&host_cookie, "Origin: http://evil.test", valid[1]],
            &request
        )
        .0,
        403
    );
    assert_eq!(
        call(
            setup.address,
            "POST",
            path,
            &[&host_cookie, valid[0]],
            &request
        )
        .0,
        403
    );
    assert_eq!(
        call(
            setup.address,
            "POST",
            path,
            &[&host_cookie, valid[0], valid[1]],
            &json!({"member_limit": 1})
        )
        .0,
        400
    );
    let state = call(
        setup.address,
        "GET",
        "/api/v1/dashboard/state",
        &[&host_cookie],
        &json!({}),
    );
    assert_eq!(state.2["member_limit"], 6);
    assert_eq!(state.2["member_limit_max"], 64);
}

#[test]
fn settings_validate_scheme_and_fetch_site() {
    let setup = start();
    let cookie = cookie(token(&setup.host));
    let cases = [
        ("localhost", "http://localhost", None, 200),
        ("localhost", "https://localhost", None, 403),
        (
            "127.0.0.1:8787",
            "http://127.0.0.1:8787",
            Some("same-origin"),
            200,
        ),
        ("[::1]:8787", "http://[::1]:8787", None, 200),
        ("example.test", "https://example.test", None, 200),
        ("example.test", "http://example.test", None, 403),
        ("localhost", "http://localhost", Some("cross-site"), 403),
        ("localhost", "http://localhost", Some("same-site"), 403),
    ];
    for (host, origin, fetch, expected) in cases {
        let mut stream = TcpStream::connect(setup.address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let body = r#"{"member_limit":6}"#;
        write!(stream, "POST /api/v1/dashboard/settings HTTP/1.1\r\nHost: {host}\r\n{cookie}\r\nOrigin: {origin}\r\nX-Hypercoop-Request: dashboard\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n", body.len()).unwrap();
        if let Some(fetch) = fetch {
            write!(stream, "Sec-Fetch-Site: {fetch}\r\n").unwrap();
        }
        write!(stream, "\r\n{body}").unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        assert_eq!(
            response
                .split_whitespace()
                .nth(1)
                .unwrap()
                .parse::<u16>()
                .unwrap(),
            expected,
            "{host} {origin} {fetch:?}"
        );
    }
}

#[test]
fn host_actions_are_protected_and_release_is_stale_safe() {
    let setup = start();
    let host_cookie = cookie(token(&setup.host));
    let member_cookie = cookie(token(&setup.member));
    let host_headers = [
        &host_cookie[..],
        "Origin: http://localhost",
        "X-Hypercoop-Request: dashboard",
    ];
    let member_headers = [
        &member_cookie[..],
        "Origin: http://localhost",
        "X-Hypercoop-Request: dashboard",
    ];
    let mut stream = open(
        setup.address,
        "GET",
        "/api/v1/dashboard/events",
        &[&host_cookie],
        "",
    );
    let mut events = String::new();
    read_until(&mut stream, &mut events, "event: version", 1);
    let rotate = "/api/v1/dashboard/rotate";
    let revoke = "/api/v1/dashboard/revoke";
    let release = "/api/v1/dashboard/release";
    for (path, body) in [
        (rotate, json!({})),
        (revoke, json!({"member_id": setup.member["member_id"]})),
        (release, json!({"task_id":"T001", "version": 0})),
    ] {
        assert_eq!(
            call(setup.address, "POST", path, &member_headers, &body).0,
            403
        );
        assert_eq!(
            call(
                setup.address,
                "POST",
                path,
                &[
                    &host_cookie,
                    "Origin: http://evil.test",
                    "X-Hypercoop-Request: dashboard"
                ],
                &body
            )
            .0,
            403
        );
        assert_eq!(
            call(
                setup.address,
                "POST",
                path,
                &[
                    &bearer(token(&setup.host)),
                    "Origin: http://localhost",
                    "X-Hypercoop-Request: dashboard"
                ],
                &body
            )
            .0,
            401
        );
    }
    let claim_path = format!("/api/v1/sessions/{NAME}/claim");
    let claim = call(
        setup.address,
        "POST",
        &claim_path,
        &[&bearer(token(&setup.member))],
        &json!({"task_id":"T001"}),
    );
    assert_eq!(claim.0, 200);
    let progress_path = format!("/api/v1/sessions/{NAME}/progress");
    assert_eq!(
        call(
            setup.address,
            "POST",
            &progress_path,
            &[&bearer(token(&setup.member))],
            &json!({"task":"T001", "claim":claim.2["id"], "percent":50})
        )
        .0,
        200
    );
    let state = || {
        call(
            setup.address,
            "GET",
            "/api/v1/dashboard/state",
            &[&host_cookie],
            &json!({}),
        )
        .2
    };
    let before = state();
    let version = before["version"].as_u64().unwrap();
    assert_eq!(
        call(
            setup.address,
            "POST",
            release,
            &host_headers,
            &json!({"task_id":"T001", "version":version - 1})
        )
        .0,
        409
    );
    assert_eq!(state()["tasks"][0]["progress_percent"], 50);
    let response = call(
        setup.address,
        "POST",
        release,
        &host_headers,
        &json!({"task_id":"T001", "version":version}),
    );
    assert_eq!(response.0, 200);
    read_until(&mut stream, &mut events, "event: version", 4);
    assert!(response.1.contains("cache-control: no-store"));
    let after = state();
    assert_eq!(after["tasks"][0]["status"], "ready");
    assert!(after["tasks"][0]["progress_percent"].is_null());
    assert!(!after.to_string().contains(claim.2["id"].as_str().unwrap()));
    assert_eq!(
        call(
            setup.address,
            "POST",
            release,
            &host_headers,
            &json!({"task_id":"T001", "version":version})
        )
        .0,
        409
    );
    let rotated = call(setup.address, "POST", rotate, &host_headers, &json!({}));
    assert_eq!(rotated.0, 200);
    assert!(rotated.1.contains("cache-control: no-store"));
    assert_ne!(rotated.2["key"], setup.host["invitation"]["key"]);
    assert!(rotated.2["expires_at"].as_u64().unwrap() > 0);
    assert!(
        !state()
            .to_string()
            .contains(rotated.2["key"].as_str().unwrap())
    );
    assert_eq!(
        call(
            setup.address,
            "POST",
            revoke,
            &host_headers,
            &json!({"member_id":setup.host["member_id"]})
        )
        .0,
        403
    );
    assert_eq!(
        call(
            setup.address,
            "POST",
            revoke,
            &host_headers,
            &json!({"member_id":setup.member["member_id"]})
        )
        .0,
        200
    );
    assert_eq!(
        call(
            setup.address,
            "GET",
            "/api/v1/dashboard/state",
            &[&member_cookie],
            &json!({})
        )
        .0,
        401
    );
}

#[test]
fn dashboard_state_carries_card_fields_and_typed_edges() {
    let directory = tempfile::tempdir().unwrap();
    let store = SessionStore::open(&directory.path().join("sessions.sqlite")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let admin = "a".repeat(64);
    let server_admin = admin.clone();
    thread::spawn(move || serve(listener, store, &server_admin).unwrap());
    let hashes =
        json!({"prd": "a".repeat(64), "architecture": "b".repeat(64), "tasks": "c".repeat(64)});
    let task = |id: &str, deps: Value, ac: Value, files: Value, extra: Value| {
        let mut t = json!({
            "id": id, "description": "Work", "completed": false, "dependencies": deps,
            "acceptance": ac, "files": files, "class": "impl",
        });
        t.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        t
    };
    let create = json!({
        "name": NAME, "owner": "Host",
        "plan": {"repository": "github.com/team/project", "hashes": hashes,
            "criteria": {"AC-001": "First criterion text", "AC-002": "Second"},
            "tasks": [
                task("T001", json!([]), json!(["AC-001"]), json!(["src/a.rs"]),
                     json!({"milestone": "M1", "boost": 2})),
                task("T002", json!(["T001"]), json!(["AC-001", "AC-002"]), json!(["src/a.rs"]), json!({})),
                task("T003", json!([]), json!(["AC-003"]), json!([]), json!({})),
            ]}
    });
    let host = call(
        address,
        "POST",
        "/api/v1/sessions",
        &[&bearer(&admin)],
        &create,
    );
    assert_eq!(host.0, 201, "{:?}", host.2);
    let (status, _, body) = call(
        address,
        "GET",
        "/api/v1/dashboard/state",
        &[&cookie(token(&host.2))],
        &Value::Null,
    );
    assert_eq!(status, 200, "{body:?}");
    let tasks = body["tasks"].as_array().unwrap();
    let t1 = &tasks[0];
    assert_eq!(t1["milestone"], "M1");
    assert_eq!(t1["boost"], 2);
    assert_eq!(t1["lane"], "M1");
    assert_eq!(t1["lane_kind"], "milestone");
    assert_eq!(t1["class"], "impl");
    assert_eq!(t1["files"], json!(["src/a.rs"]));
    assert_eq!(
        t1["criteria"],
        json!([{"id": "AC-001", "text": "First criterion text"}])
    );
    assert_eq!(t1["qa_attempts"], Value::Null);
    assert_eq!(t1["escalated"], Value::Null);
    assert_eq!(t1["usage_cost"], Value::Null);
    assert_eq!(t1["wave"], 0);
    assert_eq!(tasks[1]["lane"], "impl");
    assert_eq!(tasks[1]["lane_kind"], "class");
    assert_eq!(tasks[1]["wave"], 1);
    assert_eq!(
        tasks[2]["criteria"],
        json!([{"id": "AC-003", "text": null}])
    );
    assert!(tasks[0].get("owner").is_some() && tasks[0].get("progress_percent").is_some());

    let edges = body["edges"].as_array().unwrap();
    let find = |kind: &str| {
        edges
            .iter()
            .filter(|e| e["kind"] == kind)
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(
        find("depends"),
        [json!({"from": "T001", "to": "T002", "kind": "depends", "label": null})]
    );
    assert_eq!(
        find("files"),
        [json!({"from": "T001", "to": "T002", "kind": "files", "label": "src/a.rs"})]
    );
    assert_eq!(
        find("ac"),
        [json!({"from": "T001", "to": "T002", "kind": "ac", "label": "AC-001"})]
    );
    assert_eq!(edges.len(), 3);
    let lanes = body["lanes"].as_array().unwrap();
    assert!(
        lanes
            .iter()
            .any(|l| l["kind"] == "milestone" && l["label"] == "M1")
    );
}
