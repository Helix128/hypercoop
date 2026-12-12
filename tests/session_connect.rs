#![cfg(unix)]
use hypercoop::session_connect::{start, status};
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

#[test]
fn flow_protects_capability_and_cancels_without_exposing_secrets() {
    let tmp = tempfile::tempdir().unwrap();
    let script = tmp.path().join("browser");
    let capture = tmp.path().join("url");
    std::fs::write(
        &script,
        format!("#!/bin/sh\nprintf '%s' \"$1\" > '{}'\n", capture.display()),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    unsafe {
        std::env::set_var("HYPERCOOP_BROWSER", &script);
    }
    assert!(
        start(
            tmp.path(),
            "join",
            "http://example.test",
            ["html", "css", "js"]
        )
        .is_err()
    );
    let result = start(
        tmp.path(),
        "join",
        "http://127.0.0.1:8787",
        ["html", "css", "js"],
    )
    .unwrap();
    assert_eq!(result, json!({"status":"pending"}));
    assert!(start(tmp.path(), "join", "http://127.0.0.1:8787", ["", "", ""]).is_err());
    let url = std::fs::read_to_string(capture).unwrap();
    let (base, cap) = url.split_once("/#").unwrap();
    let host = base.strip_prefix("http://").unwrap();
    assert_eq!(cap.len(), 64);
    let request = |path: &str, origin: &str, key: &str, body: &str| {
        let mut stream = TcpStream::connect(host).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        write!(stream, "POST {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nX-Hypercoop-Flow: {key}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut out = String::new();
        stream.read_to_string(&mut out).unwrap();
        out
    };
    let origin = format!("http://{host}");
    assert!(request("/context", "http://evil.test", cap, "{}").starts_with("HTTP/1.1 403"));
    assert!(request("/context", &origin, "wrong", "{}").starts_with("HTTP/1.1 403"));
    let mut oversized = TcpStream::connect(host).unwrap();
    write!(
        oversized,
        "POST /context HTTP/1.1\r\nHost: {host}\r\nContent-Length: 17000\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    oversized.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 400"));
    assert!(request("/submit", &origin, cap, "{bad").starts_with("HTTP/1.1 400"));
    let context = request("/context", &origin, cap, "{}");
    assert!(context.contains("http://127.0.0.1:8787"));
    assert!(
        context.contains("cache-control: no-store") || context.contains("Cache-Control: no-store")
    );
    assert!(!status(tmp.path()).to_string().contains(cap));
    assert!(request("/cancel", &origin, cap, "{}").contains("\"ok\":true"));
    assert_eq!(status(tmp.path()), json!({"status":"cancelled"}));
    assert!(TcpStream::connect(host).is_err());
    start(tmp.path(), "join", "http://127.0.0.1:8787", ["", "", ""]).unwrap();
    let next = std::fs::read_to_string(tmp.path().join("url")).unwrap();
    let (base, cap) = next.split_once("/#").unwrap();
    let host = base.strip_prefix("http://").unwrap();
    let mut stream = TcpStream::connect(host).unwrap();
    let body = r#"{"name":"demo","owner":"test","secret":"bad"}"#;
    write!(stream, "POST /submit HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nX-Hypercoop-Flow: {cap}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    assert!(response.contains("error"));
    assert!(TcpStream::connect(host).is_err());
    unsafe {
        std::env::remove_var("HYPERCOOP_BROWSER");
    }
}
