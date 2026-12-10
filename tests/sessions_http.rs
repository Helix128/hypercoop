use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

use hypercoop::session_server::serve;
use hypercoop::session_store::SessionStore;
use serde_json::{Value, json};

fn start(admin: &str) -> (tempfile::TempDir, SocketAddr) {
    let directory = tempfile::tempdir().unwrap();
    let store = SessionStore::open(&directory.path().join("sessions.sqlite")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let admin = admin.to_owned();
    thread::spawn(move || serve(listener, store, &admin).unwrap());
    (directory, address)
}

fn request(
    address: SocketAddr,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &str,
) -> (u16, String, Value) {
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
    if let Some(token) = token {
        write!(stream, "Authorization: Bearer {token}\r\n").unwrap();
    }
    write!(stream, "\r\n{body}").unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    let payload = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(body).unwrap()
    };
    (status, head.to_owned(), payload)
}

#[test]
fn http_session_checks_credentials_roles_and_request_limits() {
    let admin = "a".repeat(64);
    let (_directory, address) = start(&admin);
    let call =
        |method, path, token, body: Value| request(address, method, path, token, &body.to_string());
    let health = request(address, "GET", "/api/health", None, "");
    assert_eq!(health.0, 200);
    assert_eq!(health.2, json!({"status": "ok"}));
    assert_eq!(
        request(address, "GET", "/api/v1/sessions/demo-team", None, "").0,
        401
    );

    let hashes = json!({
        "prd": "a".repeat(64),
        "architecture": "b".repeat(64),
        "tasks": "c".repeat(64),
    });
    let create = json!({
        "name": "demo-team", "owner": "Host",
        "plan": {"repository": "github.com/team/project", "hashes": hashes, "tasks": [{
            "id": "T001", "description": "Feature", "completed": false, "dependencies": [],
            "acceptance": ["AC-001"], "files": ["src/main.rs"], "class": "impl",
        }]}
    });
    assert_eq!(
        call("POST", "/api/v1/sessions", None, create.clone()).0,
        401
    );
    let wrong_admin = "b".repeat(64);
    assert_eq!(
        call(
            "POST",
            "/api/v1/sessions",
            Some(&wrong_admin),
            create.clone()
        )
        .0,
        401
    );
    let oversized = " ".repeat(256 * 1024 + 1);
    assert_eq!(
        request(
            address,
            "POST",
            "/api/v1/sessions",
            Some(&admin),
            &oversized
        )
        .0,
        413
    );
    let malformed = call(
        "POST",
        "/api/v1/sessions",
        Some(&admin),
        json!({"secret": "sentinel"}),
    );
    assert_eq!(malformed.0, 400);
    assert_eq!(malformed.2, json!({"error": "invalid JSON request"}));

    let (status, headers, host) = call("POST", "/api/v1/sessions", Some(&admin), create.clone());
    assert_eq!(status, 201);
    assert!(headers.contains("cache-control: no-store"));
    let host_token = host["token"].as_str().unwrap();
    let mut other_create = create;
    other_create["name"] = json!("other-session");
    let other = call("POST", "/api/v1/sessions", Some(&admin), other_create);
    assert_eq!(other.0, 201);
    let foreign = request(
        address,
        "GET",
        "/api/v1/sessions/other-session",
        Some(host_token),
        "",
    );
    assert_eq!(foreign.0, 401);
    assert!(!foreign.2.to_string().contains(host_token));
    let foreign = request(
        address,
        "GET",
        "/api/v1/sessions/demo-team",
        other.2["token"].as_str(),
        "",
    );
    assert_eq!(foreign.0, 401);
    let join = json!({
        "invitation": host["invitation"]["key"], "owner": "Member",
        "repository": "github.com/team/project", "hashes": hashes,
    });
    let (status, _, member) = call(
        "POST",
        "/api/v1/sessions/demo-team/join",
        None,
        join.clone(),
    );
    assert_eq!(status, 201);
    let member_token = member["token"].as_str().unwrap();
    let (status, _, claim) = call(
        "POST",
        "/api/v1/sessions/demo-team/claim",
        Some(member_token),
        json!({"task_id": "T001"}),
    );
    assert_eq!(status, 200);
    assert_eq!(claim["owner"], "Member");
    assert_eq!(claim["client"], "unknown");
    for client in ["Bad Client", &"a".repeat(33), ""] {
        let invalid = call(
            "POST",
            "/api/v1/sessions/demo-team/claim",
            Some(member_token),
            json!({"task_id": "T001", "client": client}),
        );
        assert_eq!(invalid.0, 400);
    }
    let (status, _, repeated) = call(
        "POST",
        "/api/v1/sessions/demo-team/claim",
        Some(member_token),
        json!({"task_id": "T001", "client": "claude-code"}),
    );
    assert_eq!(status, 200);
    assert_eq!(repeated["id"], claim["id"]);

    let conflict = call(
        "POST",
        "/api/v1/sessions/demo-team/claim",
        Some(host_token),
        json!({"task_id": "T001"}),
    );
    assert_eq!(conflict.0, 409);
    assert!(conflict.2["error"].as_str().unwrap().contains("Member"));
    let release = json!({"task_id": "T001", "reservation_id": claim["id"]});
    assert_eq!(
        call(
            "POST",
            "/api/v1/sessions/demo-team/release",
            Some(member_token),
            release
        )
        .0,
        204
    );
    let (status, _, host_claim) = call(
        "POST",
        "/api/v1/sessions/demo-team/claim",
        Some(host_token),
        json!({"task_id": "T001", "client": "cli"}),
    );
    assert_eq!(status, 200);
    assert_eq!(host_claim["client"], "cli");
    let complete = json!({"task_id": "T001", "commit": "d".repeat(40)});
    assert_eq!(
        call(
            "POST",
            "/api/v1/sessions/demo-team/complete",
            Some(member_token),
            complete.clone()
        )
        .0,
        403
    );
    assert_eq!(
        call(
            "POST",
            "/api/v1/sessions/demo-team/complete",
            Some(host_token),
            complete
        )
        .0,
        204
    );
    let view = request(
        address,
        "GET",
        "/api/v1/sessions/demo-team",
        Some(member_token),
        "",
    );
    assert_eq!(view.0, 200);
    assert_eq!(view.2["completed"]["T001"], "d".repeat(40));
    assert!(!view.2.to_string().contains(member_token));

    assert_eq!(
        call(
            "POST",
            "/api/v1/sessions/demo-team/rotate-invitation",
            Some(host_token),
            json!({})
        )
        .0,
        200
    );
    for _ in 0..29 {
        assert_eq!(
            call(
                "POST",
                "/api/v1/sessions/demo-team/join",
                None,
                join.clone()
            )
            .0,
            401
        );
    }
    let (status, headers, _) = call("POST", "/api/v1/sessions/demo-team/join", None, join);
    assert_eq!(status, 429);
    assert!(headers.contains("retry-after: 60"));
    assert_eq!(
        call(
            "POST",
            "/api/v1/sessions/demo-team/revoke",
            Some(host_token),
            json!({"member_id": member["member_id"]})
        )
        .0,
        204
    );
    assert_eq!(
        request(
            address,
            "GET",
            "/api/v1/sessions/demo-team",
            Some(member_token),
            ""
        )
        .0,
        401
    );
}

#[test]
fn serve_rejects_public_bind_and_invalid_admin_token() {
    let directory = tempfile::tempdir().unwrap();
    let store = SessionStore::open(&directory.path().join("sessions.sqlite")).unwrap();
    assert_eq!(
        serve(
            TcpListener::bind("0.0.0.0:0").unwrap(),
            store.clone(),
            &"a".repeat(64)
        )
        .unwrap_err()
        .kind(),
        std::io::ErrorKind::InvalidInput
    );
    assert_eq!(
        serve(TcpListener::bind("127.0.0.1:0").unwrap(), store, "short")
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::InvalidInput
    );
}

#[test]
fn repeated_credentials_are_limited_without_disclosing_them() {
    let admin = "a".repeat(64);
    let (_directory, address) = start(&admin);
    let invalid = "b".repeat(64);
    for _ in 0..120 {
        let result = request(
            address,
            "GET",
            "/api/v1/sessions/unknown",
            Some(&invalid),
            "",
        );
        assert_eq!(result.0, 401);
        assert!(!result.2.to_string().contains(&invalid));
    }
    let limited = request(
        address,
        "GET",
        "/api/v1/sessions/unknown",
        Some(&invalid),
        "",
    );
    assert_eq!(limited.0, 429);
    assert!(limited.1.contains("retry-after: 60"));
    assert!(!limited.2.to_string().contains(&invalid));
    assert_eq!(request(address, "GET", "/api/health", None, "").0, 200);
}

#[test]
fn legacy_routes_are_gone() {
    let admin = "a".repeat(64);
    let (_directory, address) = start(&admin);
    assert_eq!(request(address, "GET", "/v1/sessions/x", None, "").0, 404);
    assert_eq!(request(address, "GET", "/health", None, "").0, 404);
    assert_eq!(request(address, "GET", "/api/health", None, "").0, 200);
}

const REPO: &str = "github.com/team/project";

fn task(id: &str, description: &str, files: &[&str], subtasks: &[&str]) -> Value {
    json!({
        "id": id, "description": description, "completed": false, "dependencies": [],
        "acceptance": ["AC-001"], "files": files, "class": "impl", "subtasks": subtasks,
    })
}

fn plan(tasks: Vec<Value>) -> Value {
    let hashes =
        json!({"prd": "a".repeat(64), "architecture": "b".repeat(64), "tasks": "c".repeat(64)});
    json!({"repository": REPO, "hashes": hashes, "tasks": tasks})
}

fn base_plan() -> Value {
    plan(vec![
        task(
            "T001",
            "SECRETDESC one",
            &["src/a.rs"],
            &["first", "second"],
        ),
        task("T002", "SECRETDESC two", &["src/b.rs"], &[]),
    ])
}

struct Team {
    _directory: tempfile::TempDir,
    address: SocketAddr,
    host: String,
    member: String,
    other: String,
}

fn team() -> Team {
    let admin = "a".repeat(64);
    let (_directory, address) = start(&admin);
    let create = |name: &str| {
        let body = json!({"name": name, "owner": "Host", "plan": base_plan()});
        request(
            address,
            "POST",
            "/api/v1/sessions",
            Some(&admin),
            &body.to_string(),
        )
    };
    let (_, _, host) = create("demo-team");
    let (_, _, other) = create("other-team");
    let join = json!({
        "invitation": host["invitation"]["key"], "owner": "Member", "repository": REPO,
        "hashes": base_plan()["hashes"],
    });
    let (_, _, member) = request(
        address,
        "POST",
        "/api/v1/sessions/demo-team/join",
        None,
        &join.to_string(),
    );
    Team {
        _directory,
        address,
        host: host["token"].as_str().unwrap().into(),
        member: member["token"].as_str().unwrap().into(),
        other: other["token"].as_str().unwrap().into(),
    }
}

impl Team {
    fn post(&self, action: &str, token: Option<&str>, body: &Value) -> (u16, String, Value) {
        let path = format!("/api/v1/sessions/demo-team/{action}");
        request(self.address, "POST", &path, token, &body.to_string())
    }

    fn version(&self) -> u64 {
        self.dashboard()["version"].as_u64().unwrap()
    }

    fn dashboard(&self) -> Value {
        let (status, _, state) = request_with(
            self.address,
            "GET",
            "/api/v1/dashboard/state",
            &[("Cookie", &self.cookie())],
            "",
        );
        assert_eq!(status, 200);
        state
    }

    fn cookie(&self) -> String {
        let (_, _, ticket) = request(
            self.address,
            "POST",
            "/api/v1/dashboard/ticket",
            Some(&self.host),
            &json!({"session": "demo-team"}).to_string(),
        );
        let (_, head, _) = request_with(
            self.address,
            "POST",
            "/api/v1/dashboard/login",
            &[("Content-Type", "application/json")],
            &json!({"ticket": ticket["ticket"]}).to_string(),
        );
        head.lines()
            .find_map(|line| line.strip_prefix("set-cookie: "))
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    }
}

fn request_with(
    address: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (u16, String, Value) {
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
    for (name, value) in headers {
        write!(stream, "{name}: {value}\r\n").unwrap();
    }
    write!(stream, "\r\n{body}").unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    let payload = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(body).unwrap()
    };
    (status, head.to_lowercase(), payload)
}

fn revised() -> Value {
    plan(vec![
        task(
            "T001",
            "SECRETDESC one",
            &["src/a.rs"],
            &["first", "second"],
        ),
        task("T002", "SECRETDESC two", &["src/b.rs"], &[]),
        task("T003", "SECRETDESC three", &["src/c.rs"], &[]),
    ])
}

#[test]
fn plan_routes_authorize_active_members_with_bearer() {
    let t = team();
    let check = json!({"plan": revised(), "release_claims": false});
    let push = json!({"plan": revised(), "release_claims": false, "base_revision": 1});
    let cookie = t.cookie();
    for (action, body) in [("plan-check", &check), ("plan", &push)] {
        assert_eq!(t.post(action, None, body).0, 401, "{action} no credential");
        assert_eq!(
            t.post(action, Some(&t.other), body).0,
            401,
            "{action} wrong session"
        );
        let path = format!("/api/v1/sessions/demo-team/{action}");
        let (status, _, _) = request_with(
            t.address,
            "POST",
            &path,
            &[("Cookie", &cookie)],
            &body.to_string(),
        );
        assert_eq!(status, 401, "{action} cookie only");
    }
    let progress = json!({"task": "T001", "claim": "x", "percent": 5});
    let (status, _, _) = request_with(
        t.address,
        "POST",
        "/api/v1/sessions/demo-team/progress",
        &[("Cookie", &cookie)],
        &progress.to_string(),
    );
    assert_eq!(status, 401);
    assert_eq!(t.post("progress", None, &progress).0, 401);
    assert_eq!(t.post("progress", Some(&t.other), &progress).0, 401);
    // Nothing above changed the session.
    assert_eq!(t.dashboard()["plan_revision"], 1);
}

#[test]
fn plan_check_previews_without_version_bump() {
    let t = team();
    let before = t.version();
    let (status, _, diff) = t.post(
        "plan-check",
        Some(&t.host),
        &json!({"plan": revised(), "release_claims": false}),
    );
    assert_eq!(status, 200);
    assert_eq!(diff["added"], json!(["T003"]));
    assert_eq!(diff["changed"], json!([]));
    assert_eq!(diff["removed"], json!([]));
    assert_eq!(diff["released"], json!([]));
    assert!(diff["warnings"]["critical_path_before"].is_number());
    assert!(diff["warnings"]["critical_path_after"].is_number());
    assert!(diff.get("plan_revision").is_none());
    assert_eq!(t.version(), before);
    assert_eq!(t.dashboard()["plan_revision"], 1);
    // An unchanged plan is a no-op and rejected.
    let same = t.post(
        "plan-check",
        Some(&t.host),
        &json!({"plan": base_plan(), "release_claims": false}),
    );
    assert_eq!(same.0, 409);
}

#[test]
fn plan_push_bumps_revision_and_reports_stale_base() {
    let t = team();
    let before = t.version();
    let push = json!({"plan": revised(), "release_claims": false, "base_revision": 1});
    let (status, _, done) = t.post("plan", Some(&t.host), &push);
    assert_eq!(status, 200);
    assert_eq!(done["added"], json!(["T003"]));
    assert_eq!(done["plan_revision"], 2);
    assert_eq!(t.version(), before + 1);
    let state = t.dashboard();
    assert_eq!(state["plan_revision"], 2);
    assert_eq!(state["plan_history"][0]["revision"], 2);
    assert_eq!(state["plan_history"][0]["added"], json!(["T003"]));
    let t3 = state["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "T003")
        .unwrap();
    assert_eq!(t3["changed_in_revision"], 2);
    for field in [
        "subtasks",
        "progress_percent",
        "progress_kind",
        "progress_note",
        "subtasks_done",
    ] {
        assert!(t3.get(field).is_some(), "{field}");
    }
    // Stale base revision.
    let more = plan(vec![
        task(
            "T001",
            "SECRETDESC one",
            &["src/a.rs"],
            &["first", "second"],
        ),
        task("T002", "SECRETDESC two", &["src/b.rs"], &[]),
    ]);
    let stale = t.post(
        "plan",
        Some(&t.host),
        &json!({"plan": more, "release_claims": false, "base_revision": 1}),
    );
    assert_eq!(stale.0, 409);
    assert!(stale.2["error"].as_str().unwrap().contains("revision is 2"));
}

#[test]
fn member_checks_and_pushes_but_cannot_release_claims_or_use_stale_base() {
    let t = team();
    let member = Some(t.member.as_str());
    let shrunk = plan(vec![
        task(
            "T001",
            "SECRETDESC one changed",
            &["src/a.rs"],
            &["first", "second"],
        ),
        task("T002", "SECRETDESC two", &["src/b.rs"], &[]),
        task("T003", "SECRETDESC three", &["src/c.rs"], &[]),
    ]);
    let (status, _, check) = t.post(
        "plan-check",
        member,
        &json!({"plan": shrunk, "release_claims": false}),
    );
    assert_eq!(status, 200);
    assert_eq!(check["added"], json!(["T003"]));
    assert_eq!(check["changed"], json!(["T001"]));
    let push = |base: u64, release: bool| json!({"plan": shrunk, "release_claims": release, "base_revision": base});
    assert_eq!(t.post("plan", member, &push(9, false)).0, 409);
    // Non-host release_claims is rejected with a clear message and writes nothing.
    let (status, _, error) = t.post("plan", member, &push(1, true));
    assert_eq!(status, 400);
    assert!(error["error"].as_str().unwrap().contains("only the host"));
    assert_eq!(
        t.post(
            "plan-check",
            member,
            &json!({"plan": shrunk, "release_claims": true})
        )
        .0,
        400
    );
    assert_eq!(t.dashboard()["plan_revision"], 1);
    let (status, _, done) = t.post("plan", member, &push(1, false));
    assert_eq!(status, 200);
    assert_eq!(done["added"], json!(["T003"]));
    assert_eq!(done["changed"], json!(["T001"]));
    assert_eq!(done["plan_revision"], 2);
    assert_eq!(t.dashboard()["plan_revision"], 2);
    // Removed tasks are listed in the preview and the push result.
    let back = plan(vec![
        task(
            "T001",
            "SECRETDESC one",
            &["src/a.rs"],
            &["first", "second"],
        ),
        task("T002", "SECRETDESC two", &["src/b.rs"], &[]),
    ]);
    let (_, _, check) = t.post(
        "plan-check",
        member,
        &json!({"plan": back, "release_claims": false}),
    );
    assert_eq!(check["removed"], json!(["T003"]));
    let (status, _, done) = t.post(
        "plan",
        member,
        &json!({"plan": back, "release_claims": false, "base_revision": 2}),
    );
    assert_eq!(status, 200);
    assert_eq!(done["removed"], json!(["T003"]));
}

#[test]
fn revoked_member_cannot_check_or_push_plans() {
    let t = team();
    let state = t.dashboard();
    let id = state["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["owner"] == "Member")
        .unwrap()["id"]
        .clone();
    assert_eq!(
        t.post("revoke", Some(&t.host), &json!({"member_id": id})).0,
        204
    );
    let check = json!({"plan": revised(), "release_claims": false});
    let push = json!({"plan": revised(), "release_claims": false, "base_revision": 1});
    assert_eq!(t.post("plan-check", Some(&t.member), &check).0, 401);
    assert_eq!(t.post("plan", Some(&t.member), &push).0, 401);
}

#[test]
fn plan_push_release_claims_behaviour() {
    let t = team();
    let (_, _, claim) = t.post("claim", Some(&t.member), &json!({"task_id": "T002"}));
    let changed = plan(vec![
        task(
            "T001",
            "SECRETDESC one",
            &["src/a.rs"],
            &["first", "second"],
        ),
        task("T002", "SECRETDESC two", &["src/other.rs"], &[]),
    ]);
    let refused = t.post(
        "plan",
        Some(&t.host),
        &json!({"plan": changed, "release_claims": false, "base_revision": 1}),
    );
    assert_eq!(refused.0, 409);
    let (status, _, diff) = t.post(
        "plan",
        Some(&t.host),
        &json!({"plan": changed, "release_claims": true, "base_revision": 1}),
    );
    assert_eq!(status, 200);
    assert_eq!(diff["released"], json!(["T002"]));
    // The old claim is gone.
    let stale = t.post(
        "progress",
        Some(&t.member),
        &json!({"task": "T002", "claim": claim["id"], "percent": 10}),
    );
    assert!(
        stale.0 == 400 || stale.0 == 409 || stale.0 == 404,
        "{}",
        stale.0
    );
}

#[test]
fn plan_routes_reject_bad_bodies_and_fit_200_tasks() {
    let t = team();
    let good = json!({"plan": revised(), "release_claims": false});
    assert_eq!(
        t.post("plan-check", Some(&t.host), &json!({"plan": revised()}))
            .0,
        400
    );
    let mut unknown = good.clone();
    unknown["extra"] = json!(1);
    assert_eq!(t.post("plan-check", Some(&t.host), &unknown).0, 400);
    let mut push = json!({"plan": revised(), "release_claims": false, "base_revision": 1});
    push["extra"] = json!(1);
    assert_eq!(t.post("plan", Some(&t.host), &push).0, 400);
    let mut nested = good.clone();
    nested["plan"]["tasks"][0]["extra"] = json!(1);
    assert_eq!(t.post("plan-check", Some(&t.host), &nested).0, 400);
    let raw = request(
        t.address,
        "POST",
        "/api/v1/sessions/demo-team/plan-check",
        Some(&t.host),
        "{nope",
    );
    assert_eq!(raw.0, 400);
    assert_eq!(raw.2, json!({"error": "invalid JSON request"}));
    let oversized = " ".repeat(256 * 1024 + 1);
    for action in ["plan-check", "plan", "progress"] {
        let path = format!("/api/v1/sessions/demo-team/{action}");
        assert_eq!(
            request(t.address, "POST", &path, Some(&t.host), &oversized).0,
            413
        );
    }
    // A full 200-task plan fits under the body limit.
    let tasks = (1..=200)
        .map(|n| {
            task(
                &format!("T{n:03}"),
                &"d".repeat(150),
                &[&format!("src/f{n}.rs")],
                &[],
            )
        })
        .collect();
    let big = json!({"plan": plan(tasks), "release_claims": false, "base_revision": 1});
    assert!(big.to_string().len() < 256 * 1024);
    assert_eq!(t.post("plan", Some(&t.host), &big).0, 200);
}

#[test]
fn progress_round_trip_and_errors() {
    let t = team();
    let (_, _, claim) = t.post("claim", Some(&t.member), &json!({"task_id": "T001"}));
    let (_, _, claim2) = t.post("claim", Some(&t.member), &json!({"task_id": "T002"}));
    let before = t.version();
    let (status, _, view) = t.post(
        "progress",
        Some(&t.member),
        &json!({"task": "T001", "claim": claim["id"], "subtasks_done": [0], "note": "going"}),
    );
    assert_eq!(status, 200);
    assert_eq!(view["task"], "T001");
    assert_eq!(view["progress_percent"], 50);
    assert_eq!(view["progress_kind"], "subtasks");
    assert_eq!(t.version(), before + 1);
    let state = t.dashboard();
    let row = state["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "T001")
        .unwrap();
    assert_eq!(row["progress_percent"], 50);
    assert_eq!(row["progress_kind"], "subtasks");
    assert_eq!(row["progress_note"], "going");
    let (status, _, view) = t.post(
        "progress",
        Some(&t.member),
        &json!({"task": "T002", "claim": claim2["id"], "percent": 30}),
    );
    assert_eq!(status, 200);
    assert_eq!(view["progress_kind"], "reported");
    // Wrong claim id, wrong holder, unknown field.
    let wrong = t.post(
        "progress",
        Some(&t.member),
        &json!({"task": "T001", "claim": "nope", "percent": 1}),
    );
    assert!(matches!(wrong.0, 400 | 403 | 404 | 409), "{}", wrong.0);
    let not_holder = t.post(
        "progress",
        Some(&t.host),
        &json!({"task": "T001", "claim": claim["id"], "subtasks_done": [1]}),
    );
    assert!(matches!(not_holder.0, 403 | 409), "{}", not_holder.0);
    let unknown = t.post(
        "progress",
        Some(&t.member),
        &json!({"task": "T001", "claim": claim["id"], "x": 1}),
    );
    assert_eq!(unknown.0, 400);
    let bad = t.post(
        "progress",
        Some(&t.member),
        &json!({"task": "T001", "claim": claim["id"], "percent": 5}),
    );
    assert_eq!(bad.0, 400);
}

#[test]
fn error_bodies_carry_no_descriptions() {
    let t = team();
    let mut bad = revised();
    bad["tasks"][2]["dependencies"] = json!(["T404"]);
    let (_, _, claim) = t.post("claim", Some(&t.member), &json!({"task_id": "T001"}));
    let replies = [
        t.post(
            "plan-check",
            Some(&t.host),
            &json!({"plan": bad, "release_claims": false}),
        ),
        t.post(
            "plan",
            Some(&t.host),
            &json!({"plan": bad, "release_claims": false, "base_revision": 1}),
        ),
        t.post(
            "plan",
            Some(&t.host),
            &json!({"plan": revised(), "release_claims": false, "base_revision": 9}),
        ),
        t.post(
            "plan-check",
            Some(&t.member),
            &json!({"plan": revised(), "release_claims": true}),
        ),
        t.post(
            "progress",
            Some(&t.member),
            &json!({"task": "T001", "claim": claim["id"], "percent": 5, "note": "SECRETNOTE\u{7}"}),
        ),
        t.post(
            "progress",
            Some(&t.host),
            &json!({"task": "T001", "claim": claim["id"], "note": "SECRETNOTE"}),
        ),
    ];
    for (status, _, body) in replies {
        assert!(status >= 400, "{status}");
        let text = body.to_string();
        assert!(!text.contains("SECRET"), "{text}");
        assert!(!text.contains(&t.host) && !text.contains(&t.member));
    }
}

/// Open dashboard event stream that counts the version events pushed after each action.
struct Events(TcpStream);

impl Events {
    fn open(t: &Team) -> Self {
        let mut stream = TcpStream::connect(t.address).unwrap();
        write!(
            stream,
            "GET /api/v1/dashboard/events HTTP/1.1\r\nHost: localhost\r\nCookie: {}\r\n\r\n",
            t.cookie()
        )
        .unwrap();
        let mut events = Self(stream);
        // The first frame is the current version.
        assert_eq!(events.drain(Duration::from_millis(1500)), 1);
        events
    }

    /// Counts version events that arrive until the stream is quiet for `quiet`.
    fn drain(&mut self, quiet: Duration) -> usize {
        self.0.set_read_timeout(Some(quiet)).unwrap();
        let (mut seen, mut buffer) = (String::new(), [0; 1024]);
        while let Ok(read) = self.0.read(&mut buffer) {
            assert!(read > 0, "stream closed");
            seen.push_str(&String::from_utf8_lossy(&buffer[..read]));
        }
        seen.matches("event: version").count()
    }

    fn after(&mut self) -> usize {
        self.drain(Duration::from_millis(700))
    }
}

#[test]
fn successful_writes_publish_one_event_and_everything_else_none() {
    let t = team();
    let mut events = Events::open(&t);
    let host = Some(t.host.as_str());
    let member = Some(t.member.as_str());
    let check = json!({"plan": revised(), "release_claims": false});
    let bad = {
        let mut bad = revised();
        bad["tasks"][2]["dependencies"] = json!(["T404"]);
        bad
    };

    assert_eq!(t.post("plan-check", host, &check).0, 200);
    assert_eq!(events.after(), 0, "plan-check success");
    assert_eq!(
        t.post(
            "plan-check",
            host,
            &json!({"plan": bad, "release_claims": false})
        )
        .0,
        400
    );
    assert_eq!(events.after(), 0, "plan-check failures");

    let push = |base: u64, plan: &Value| json!({"plan": plan, "release_claims": false, "base_revision": base});
    assert_eq!(t.post("plan", host, &push(9, &revised())).0, 409);
    assert_eq!(t.post("plan", host, &push(1, &bad)).0, 400);
    assert_eq!(events.after(), 0, "plan failures");

    assert_eq!(t.post("plan", host, &push(1, &revised())).0, 200);
    assert_eq!(events.after(), 1, "plan success");

    // Progress: unclaimed and wrong claim fail silently, then one event on success.
    let unclaimed = json!({"task": "T001", "claim": "x", "percent": 5});
    assert!(t.post("progress", member, &unclaimed).0 >= 400);
    let (_, _, claim) = t.post("claim", member, &json!({"task_id": "T002"}));
    events.after();
    let wrong = json!({"task": "T002", "claim": "nope", "percent": 5});
    assert!(t.post("progress", member, &wrong).0 >= 400);
    assert_eq!(events.after(), 0, "progress failures");
    let ok = json!({"task": "T002", "claim": claim["id"], "percent": 5});
    assert_eq!(t.post("progress", member, &ok).0, 200);
    assert_eq!(events.after(), 1, "progress success");
}
