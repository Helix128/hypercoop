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
