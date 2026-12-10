use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

use hypercoop::session_server::serve;
use hypercoop::session_store::SessionStore;
use serde_json::{Value, json};

const REPO: &str = "github.com/team/project";
const JSON: (&str, &str) = ("Content-Type", "application/json");

struct Resp {
    status: u16,
    head: String,
    body: String,
}

impl Resp {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap()
    }

    fn cookie(&self) -> String {
        self.head
            .lines()
            .find_map(|line| line.strip_prefix("set-cookie: "))
            .unwrap()
            .to_owned()
    }
}

fn send(
    address: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Resp {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    )
    .unwrap();
    for (name, value) in headers {
        write!(stream, "{name}: {value}\r\n").unwrap();
    }
    write!(stream, "\r\n{body}").unwrap();
    let mut response = String::new();
    if let Err(error) = stream.read_to_string(&mut response) {
        panic!("{method} {path}: reading the response failed: {error}");
    }
    let Some((head, body)) = response.split_once("\r\n\r\n") else {
        panic!("{method} {path}: malformed response {response:?}");
    };
    Resp {
        status: head.split_whitespace().nth(1).unwrap().parse().unwrap(),
        head: head.to_lowercase(),
        body: body.to_owned(),
    }
}

struct Server {
    _directory: tempfile::TempDir,
    address: SocketAddr,
    admin: String,
}

fn start() -> Server {
    let directory = tempfile::tempdir().unwrap();
    let store = SessionStore::open(&directory.path().join("sessions.sqlite")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let admin = "a".repeat(64);
    let secret = admin.clone();
    thread::spawn(move || serve(listener, store, &secret).unwrap());
    Server {
        _directory: directory,
        address,
        admin,
    }
}

fn plan() -> Value {
    json!({
        "repository": REPO,
        "hashes": {"prd": "a".repeat(64), "architecture": "b".repeat(64), "tasks": "c".repeat(64)},
        "tasks": [{
            "id": "T001", "description": "SECRETDESC", "completed": false, "dependencies": [],
            "acceptance": ["AC-001"], "files": ["src/main.rs"], "class": "impl",
        }]
    })
}

struct Member {
    host: String,
    member: String,
    member_id: String,
    invitation: String,
}

impl Server {
    fn post(&self, path: &str, token: &str, body: &Value) -> Resp {
        let auth = format!("Bearer {token}");
        send(
            self.address,
            "POST",
            path,
            &[("Authorization", &auth), JSON],
            &body.to_string(),
        )
    }

    fn create_host(&self, name: &str) -> Value {
        let response = self.post(
            "/api/v1/sessions",
            &self.admin,
            &json!({"name": name, "owner": "Host", "plan": plan()}),
        );
        assert_eq!(response.status, 201, "{}", response.body);
        response.json()
    }

    fn create(&self, name: &str) -> Member {
        let created = self.create_host(name);
        let join = self.post(
            &format!("/api/v1/sessions/{name}/join"),
            "",
            &json!({
                "invitation": created["invitation"]["key"], "owner": "Member",
                "repository": REPO, "hashes": plan()["hashes"],
            }),
        );
        assert_eq!(join.status, 201, "{}", join.body);
        let joined = join.json();
        Member {
            host: created["token"].as_str().unwrap().into(),
            member: joined["token"].as_str().unwrap().into(),
            member_id: joined["member_id"].as_str().unwrap_or("none").into(),
            invitation: created["invitation"]["key"].as_str().unwrap().into(),
        }
    }

    fn admin_ticket(&self) -> String {
        let response = self.post("/api/v1/admin/ticket", &self.admin, &json!({}));
        assert_eq!(response.status, 200, "{}", response.body);
        response.json()["ticket"].as_str().unwrap().into()
    }

    fn admin_login(&self) -> Admin {
        let ticket = self.admin_ticket();
        let response = send(
            self.address,
            "POST",
            "/api/v1/admin/login",
            &[JSON],
            &json!({"ticket": ticket}).to_string(),
        );
        assert_eq!(response.status, 200, "{}", response.body);
        Admin {
            cookie: response.cookie().split(';').next().unwrap().to_owned(),
            csrf: response.json()["csrf"].as_str().unwrap().into(),
        }
    }

    fn list(&self, cookie: &str) -> Resp {
        send(
            self.address,
            "GET",
            "/api/v1/admin/sessions",
            &[("Cookie", cookie)],
            "",
        )
    }

    fn delete(&self, admin: &Admin, name: &str, confirm: &str) -> Resp {
        let origin = format!("http://{}", self.address);
        send(
            self.address,
            "POST",
            &format!("/api/v1/admin/sessions/{name}/delete"),
            &[
                ("Cookie", &admin.cookie),
                JSON,
                ("X-HC-CSRF", &admin.csrf),
                ("Origin", &origin),
            ],
            &json!({"confirm": confirm}).to_string(),
        )
    }
}

struct Admin {
    cookie: String,
    csrf: String,
}

fn session_cookie(server: &Server, name: &str, token: &str) -> String {
    let ticket = server.post(
        "/api/v1/dashboard/ticket",
        token,
        &json!({ "session": name }),
    );
    let login = send(
        server.address,
        "POST",
        "/api/v1/dashboard/login",
        &[JSON],
        &json!({"ticket": ticket.json()["ticket"]}).to_string(),
    );
    assert_eq!(login.status, 204);
    login.cookie().split(';').next().unwrap().to_owned()
}

#[test]
fn happy_path_lists_deletes_and_leaks_nothing() {
    let server = start();
    let team = server.create("demo-team");
    server.create("other-team");
    let admin = server.admin_login();
    let listed = server.list(&admin.cookie);
    assert_eq!(listed.status, 200);
    assert!(listed.head.contains("cache-control: no-store"));
    assert!(listed.head.contains("frame-ancestors 'none'"));
    let overview = listed.json();
    assert_eq!(overview["session_count"], 2);
    for secret in [
        &team.host,
        &team.member,
        &team.member_id,
        &team.invitation,
        &server.admin,
        &admin.csrf,
    ] {
        assert!(
            !listed.body.contains(secret.as_str()),
            "list leaks a secret"
        );
    }
    assert!(!listed.body.contains("SECRETDESC"));

    let deleted = server.delete(&admin, "demo-team", "demo-team");
    assert_eq!(deleted.status, 204, "{}", deleted.body);
    assert!(deleted.head.contains("cache-control: no-store"));
    let overview = server.list(&admin.cookie).json();
    assert_eq!(overview["session_count"], 1);
    assert_eq!(overview["sessions"][0]["name"], "other-team");
    // The deleted session's member credential is dead.
    let view = send(
        server.address,
        "GET",
        "/api/v1/sessions/demo-team",
        &[("Authorization", &format!("Bearer {}", team.member))],
        "",
    );
    assert_eq!(view.status, 401);
    assert_eq!(server.delete(&admin, "demo-team", "demo-team").status, 404);
}

#[test]
fn ticket_and_login_reject_bad_input() {
    let server = start();
    let team = server.create("demo-team");
    let ticket_path = "/api/v1/admin/ticket";
    // No credential, wrong secret, member Bearer, session-cookie-only.
    let anonymous = send(server.address, "POST", ticket_path, &[], "");
    assert_eq!(anonymous.status, 401);
    assert!(anonymous.head.contains("cache-control: no-store"));
    assert_eq!(
        server.post(ticket_path, &"b".repeat(64), &json!({})).status,
        401
    );
    assert_eq!(
        server.post(ticket_path, &team.member, &json!({})).status,
        401
    );
    assert_eq!(server.post(ticket_path, &team.host, &json!({})).status, 401);
    let dash = session_cookie(&server, "demo-team", &team.host);
    let by_cookie = send(
        server.address,
        "POST",
        ticket_path,
        &[("Cookie", &dash)],
        "",
    );
    assert_eq!(by_cookie.status, 401);

    let login = |headers: &[(&str, &str)], body: Value| {
        send(
            server.address,
            "POST",
            "/api/v1/admin/login",
            headers,
            &body.to_string(),
        )
    };
    // Reuse.
    let ticket = server.admin_ticket();
    assert_eq!(login(&[JSON], json!({"ticket": ticket})).status, 200);
    assert_eq!(login(&[JSON], json!({"ticket": ticket})).status, 401);
    // Wrong content type, unknown fields, raw secret, malformed ticket.
    let ticket = server.admin_ticket();
    assert_eq!(
        login(&[("Content-Type", "text/plain")], json!({"ticket": ticket})).status,
        415
    );
    assert_eq!(login(&[], json!({"ticket": ticket})).status, 415);
    assert_eq!(
        login(&[JSON], json!({"ticket": ticket, "extra": 1})).status,
        400
    );
    assert_eq!(login(&[JSON], json!({"secret": server.admin})).status, 400);
    assert_eq!(login(&[JSON], json!({"ticket": server.admin})).status, 401);
    assert_eq!(login(&[JSON], json!({"ticket": "zz"})).status, 401);
    // The untouched ticket still works after the failures above.
    assert_eq!(login(&[JSON], json!({"ticket": ticket})).status, 200);
}

#[test]
fn ticket_kinds_never_cross() {
    let server = start();
    let team = server.create("demo-team");
    let session_ticket = server
        .post(
            "/api/v1/dashboard/ticket",
            &team.host,
            &json!({"session": "demo-team"}),
        )
        .json()["ticket"]
        .as_str()
        .unwrap()
        .to_owned();
    let admin_login = |ticket: &str| {
        send(
            server.address,
            "POST",
            "/api/v1/admin/login",
            &[JSON],
            &json!({ "ticket": ticket }).to_string(),
        )
    };
    let session_login = |ticket: &str| {
        send(
            server.address,
            "POST",
            "/api/v1/dashboard/login",
            &[JSON],
            &json!({ "ticket": ticket }).to_string(),
        )
    };
    let response = admin_login(&session_ticket);
    assert_eq!(response.status, 401);
    assert!(!response.head.contains("set-cookie"));
    let admin_ticket = server.admin_ticket();
    let response = session_login(&admin_ticket);
    assert_eq!(response.status, 401);
    assert!(!response.head.contains("set-cookie"));
}

#[test]
fn admin_routes_reject_missing_and_foreign_credentials() {
    let server = start();
    let team = server.create("demo-team");
    let dash = session_cookie(&server, "demo-team", &team.host);
    let admin = server.admin_login();
    let origin = format!("http://{}", server.address);
    let routes = [
        ("GET", "/api/v1/admin/sessions"),
        ("POST", "/api/v1/admin/sessions/demo-team/delete"),
        ("POST", "/api/v1/admin/logout"),
    ];
    let body = json!({"confirm": "demo-team"}).to_string();
    for (method, path) in routes {
        let member = format!("Bearer {}", team.member);
        let host = format!("Bearer {}", team.host);
        let owner = format!("Bearer {}", server.admin);
        let garbage = format!("hc_admin={}", "d".repeat(64));
        let attempts: [&[(&str, &str)]; 7] = [
            &[],
            &[("Authorization", &member), JSON],
            &[("Authorization", &host), JSON],
            &[("Authorization", &owner), JSON],
            &[("Cookie", &dash), JSON],
            &[("Cookie", &garbage), JSON],
            &[("Cookie", "hc_admin=short"), JSON],
        ];
        for headers in attempts {
            let mut headers = headers.to_vec();
            headers.push(("X-HC-CSRF", &admin.csrf));
            headers.push(("Origin", &origin));
            let response = send(server.address, method, path, &headers, &body);
            assert_eq!(response.status, 401, "{method} {path}: {}", response.body);
            assert!(response.head.contains("cache-control: no-store"));
        }
    }
    // Two admin cookies in one header are ambiguous and rejected.
    let doubled = format!("{}; {}", admin.cookie, admin.cookie);
    assert_eq!(server.list(&doubled).status, 401);
    // An admin cookie opens no session route.
    for (method, path) in [
        ("GET", "/api/v1/dashboard/state"),
        ("GET", "/api/v1/sessions/demo-team"),
        ("POST", "/api/v1/sessions/demo-team/claim"),
        ("POST", "/api/v1/dashboard/logout-nothing"),
    ] {
        let response = send(
            server.address,
            method,
            path,
            &[("Cookie", &admin.cookie), JSON],
            "{}",
        );
        assert!(
            response.status == 401 || response.status == 404,
            "{path} {}",
            response.status
        );
    }
    let state = send(
        server.address,
        "GET",
        "/api/v1/dashboard/state",
        &[("Cookie", &admin.cookie)],
        "",
    );
    assert_eq!(state.status, 401);
    // Existing routes still behave and are not shadowed.
    assert_eq!(
        send(server.address, "GET", "/api/health", &[], "").status,
        200
    );
    let view = send(
        server.address,
        "GET",
        "/api/v1/sessions/demo-team",
        &[("Authorization", &format!("Bearer {}", team.host))],
        "",
    );
    assert_eq!(view.status, 200);
    // Unknown admin paths and methods.
    assert_eq!(
        send(server.address, "GET", "/api/v1/admin/nothing", &[], "").status,
        404
    );
    assert_eq!(
        send(
            server.address,
            "GET",
            "/api/v1/admin/sessions/demo-team/delete",
            &[("Cookie", &admin.cookie)],
            ""
        )
        .status,
        404
    );
}

#[test]
fn delete_checks_every_guard() {
    let server = start();
    server.create("demo-team");
    let admin = server.admin_login();
    let origin = format!("http://{}", server.address);
    let path = "/api/v1/admin/sessions/demo-team/delete";
    let body = json!({"confirm": "demo-team"}).to_string();
    let call =
        |headers: &[(&str, &str)], body: &str| send(server.address, "POST", path, headers, body);
    let cookie = ("Cookie", admin.cookie.as_str());
    let csrf = ("X-HC-CSRF", admin.csrf.as_str());
    let good_origin = ("Origin", origin.as_str());
    let wrong_csrf = "e".repeat(64);
    let evil = "http://evil.example";
    let bare_host = server.address.to_string();
    let same_host_other_port = format!("http://127.0.0.1:{}", server.address.port() ^ 1);
    type Case<'a> = (&'a str, Vec<(&'a str, &'a str)>, String, u16);
    let cases: Vec<Case> = vec![
        (
            "no csrf",
            vec![cookie, JSON, good_origin],
            body.clone(),
            403,
        ),
        (
            "wrong csrf",
            vec![cookie, JSON, ("X-HC-CSRF", &wrong_csrf), good_origin],
            body.clone(),
            403,
        ),
        (
            "empty csrf",
            vec![cookie, JSON, ("X-HC-CSRF", ""), good_origin],
            body.clone(),
            403,
        ),
        ("no origin", vec![cookie, JSON, csrf], body.clone(), 403),
        (
            "mismatching origin",
            vec![cookie, JSON, csrf, ("Origin", evil)],
            body.clone(),
            403,
        ),
        (
            "other port",
            vec![cookie, JSON, csrf, ("Origin", &same_host_other_port)],
            body.clone(),
            403,
        ),
        (
            "null origin",
            vec![cookie, JSON, csrf, ("Origin", "null")],
            body.clone(),
            403,
        ),
        (
            "bare host origin",
            vec![cookie, JSON, csrf, ("Origin", &bare_host)],
            body.clone(),
            403,
        ),
        (
            "wrong content type",
            vec![cookie, ("Content-Type", "text/plain"), csrf, good_origin],
            body.clone(),
            415,
        ),
        (
            "form content type",
            vec![
                cookie,
                ("Content-Type", "application/x-www-form-urlencoded"),
                csrf,
                good_origin,
            ],
            body.clone(),
            415,
        ),
        (
            "no content type",
            vec![cookie, csrf, good_origin],
            body.clone(),
            415,
        ),
        (
            "wrong confirm",
            vec![cookie, JSON, csrf, good_origin],
            json!({"confirm": "other-team"}).to_string(),
            400,
        ),
        (
            "empty confirm",
            vec![cookie, JSON, csrf, good_origin],
            json!({"confirm": ""}).to_string(),
            400,
        ),
        (
            "unknown field",
            vec![cookie, JSON, csrf, good_origin],
            json!({"confirm": "demo-team", "force": true}).to_string(),
            400,
        ),
        (
            "no body",
            vec![cookie, JSON, csrf, good_origin],
            String::new(),
            400,
        ),
    ];
    for (label, headers, body, expected) in cases {
        let response = call(&headers, &body);
        assert_eq!(response.status, expected, "{label}: {}", response.body);
        assert!(response.head.contains("cache-control: no-store"), "{label}");
    }
    // Nothing above deleted anything.
    assert_eq!(server.list(&admin.cookie).json()["session_count"], 1);
    // Unknown name with the right confirmation is 404.
    assert_eq!(server.delete(&admin, "ghost", "ghost").status, 404);
    assert_eq!(server.delete(&admin, "demo-team", "demo-team").status, 204);
}

#[test]
fn cookie_flags_are_exact_and_logout_invalidates() {
    let server = start();
    let ticket = server.admin_ticket();
    let login = send(
        server.address,
        "POST",
        "/api/v1/admin/login",
        &[JSON],
        &json!({ "ticket": ticket }).to_string(),
    );
    assert_eq!(login.status, 200);
    let cookie = login.cookie();
    let (pair, flags) = cookie.split_once("; ").unwrap();
    let id = pair.strip_prefix("hc_admin=").unwrap();
    assert_eq!(id.len(), 64);
    assert_eq!(
        flags,
        "httponly; secure; samesite=strict; path=/api/v1/admin; max-age=3600"
    );
    let csrf = login.json()["csrf"].as_str().unwrap().to_owned();
    assert_eq!(csrf.len(), 64);
    assert_ne!(csrf, id);
    assert!(login.head.contains("cache-control: no-store"));
    assert!(!login.body.contains(id));
    assert_eq!(server.list(pair).status, 200);
    let logout = send(
        server.address,
        "POST",
        "/api/v1/admin/logout",
        &[("Cookie", pair)],
        "",
    );
    assert_eq!(logout.status, 204);
    assert!(logout.cookie().contains("max-age=0"));
    assert_eq!(server.list(pair).status, 401);
    let again = send(
        server.address,
        "POST",
        "/api/v1/admin/logout",
        &[("Cookie", pair)],
        "",
    );
    assert_eq!(again.status, 401);
}

#[test]
fn ninth_login_evicts_the_oldest_admin_session() {
    let server = start();
    let logins: Vec<_> = (0..9).map(|_| server.admin_login()).collect();
    assert_eq!(server.list(&logins[0].cookie).status, 401);
    for login in &logins[1..] {
        assert_eq!(server.list(&login.cookie).status, 200);
    }
}

#[test]
fn session_ticket_flood_does_not_block_admin_mint() {
    let server = start();
    // 16 credentials with 4 tickets each fill the session ticket store.
    let hosts: Vec<_> = (0..16)
        .map(|i| {
            let created = server.create_host(&format!("flood-{i}"));
            created["token"].as_str().unwrap().to_owned()
        })
        .collect();
    let mint = |i: usize| {
        server.post(
            "/api/v1/dashboard/ticket",
            &hosts[i],
            &json!({"session": format!("flood-{i}")}),
        )
    };
    for i in 0..16 {
        for _ in 0..4 {
            assert_eq!(mint(i).status, 200);
        }
    }
    // The store is full now: a fresh credential is refused.
    let extra = server.create_host("flood-extra");
    let refused = server.post(
        "/api/v1/dashboard/ticket",
        extra["token"].as_str().unwrap(),
        &json!({"session": "flood-extra"}),
    );
    assert_eq!(refused.status, 429);
    // Admin mint and login still work.
    server.admin_login();
}

#[test]
fn delete_ends_open_streams_within_one_heartbeat_and_drops_tickets() {
    let server = start();
    let team = server.create("demo-team");
    let other = server.create("other-team");
    let cookie = session_cookie(&server, "demo-team", &team.host);
    let mut stream = TcpStream::connect(server.address).unwrap();
    write!(
        stream,
        "GET /api/v1/dashboard/events HTTP/1.1\r\nHost: {}\r\nCookie: {cookie}\r\n\r\n",
        server.address
    )
    .unwrap();
    stream
        .set_read_timeout(Some(Duration::from_millis(1500)))
        .unwrap();
    let mut buffer = [0; 1024];
    assert!(stream.read(&mut buffer).unwrap() > 0);
    // Outstanding tickets: one for the doomed session, one for another.
    let doomed = server
        .post(
            "/api/v1/dashboard/ticket",
            &team.host,
            &json!({"session": "demo-team"}),
        )
        .json()["ticket"]
        .as_str()
        .unwrap()
        .to_owned();
    let kept = server
        .post(
            "/api/v1/dashboard/ticket",
            &other.host,
            &json!({"session": "other-team"}),
        )
        .json()["ticket"]
        .as_str()
        .unwrap()
        .to_owned();
    let admin = server.admin_login();
    let started = Instant::now();
    assert_eq!(server.delete(&admin, "demo-team", "demo-team").status, 204);
    // The heartbeat is 15 s; only the wake-up can end the stream this soon.
    stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) => panic!("stream did not end: {error}"),
        }
    }
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "the wake-up must end the stream well before the heartbeat"
    );
    let login = |ticket: &str| {
        send(
            server.address,
            "POST",
            "/api/v1/dashboard/login",
            &[JSON],
            &json!({ "ticket": ticket }).to_string(),
        )
    };
    assert_eq!(login(&doomed).status, 401);
    assert_eq!(login(&kept).status, 204);
    // The old cookie is dead too.
    let state = send(
        server.address,
        "GET",
        "/api/v1/dashboard/state",
        &[("Cookie", &cookie)],
        "",
    );
    assert_eq!(state.status, 401);
}

#[test]
fn admin_ticket_and_login_share_the_join_limit() {
    // 30 attempts per window, then 429, as for session joins.
    let server = start();
    for _ in 0..30 {
        assert_eq!(
            server
                .post("/api/v1/admin/ticket", &server.admin, &json!({}))
                .status,
            200
        );
    }
    let limited = server.post("/api/v1/admin/ticket", &server.admin, &json!({}));
    assert_eq!(limited.status, 429);
    assert!(limited.head.contains("retry-after"));

    let server = start();
    let login = |ticket: &str| {
        send(
            server.address,
            "POST",
            "/api/v1/admin/login",
            &[JSON],
            &json!({ "ticket": ticket }).to_string(),
        )
    };
    let bogus = "9".repeat(64);
    for _ in 0..30 {
        assert_eq!(login(&bogus).status, 401);
    }
    assert_eq!(login(&bogus).status, 429);
    // Mint shares the same quota.
    assert_eq!(
        server
            .post("/api/v1/admin/ticket", &server.admin, &json!({}))
            .status,
        429
    );
}

#[test]
fn delete_rejects_duplicate_origin_and_csrf_headers() {
    let server = start();
    server.create("demo-team");
    let admin = server.admin_login();
    let origin = format!("http://{}", server.address);
    let path = "/api/v1/admin/sessions/demo-team/delete";
    let body = json!({"confirm": "demo-team"}).to_string();
    let cookie = ("Cookie", admin.cookie.as_str());
    let csrf = ("X-HC-CSRF", admin.csrf.as_str());
    let good = ("Origin", origin.as_str());
    let wrong = "e".repeat(64);
    let cases: Vec<(&str, Vec<(&str, &str)>)> = vec![
        ("two origins", vec![cookie, JSON, csrf, good, good]),
        (
            "origin match then mismatch",
            vec![cookie, JSON, csrf, good, ("Origin", "http://evil.example")],
        ),
        (
            "origin mismatch then match",
            vec![cookie, JSON, csrf, ("Origin", "http://evil.example"), good],
        ),
        ("two csrf", vec![cookie, JSON, csrf, csrf, good]),
        (
            "csrf match then wrong",
            vec![cookie, JSON, csrf, ("X-HC-CSRF", &wrong), good],
        ),
        (
            "csrf wrong then match",
            vec![cookie, JSON, ("X-HC-CSRF", &wrong), csrf, good],
        ),
    ];
    for (label, headers) in cases {
        let response = send(server.address, "POST", path, &headers, &body);
        assert_eq!(response.status, 403, "{label}: {}", response.body);
    }
    assert_eq!(server.list(&admin.cookie).json()["session_count"], 1);
    assert_eq!(server.delete(&admin, "demo-team", "demo-team").status, 204);
}
