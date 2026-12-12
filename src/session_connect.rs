//! Short-lived loopback form for handing secrets directly from the human to the client.
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};
use subtle::ConstantTimeEq;

use crate::session_client::{self, SharedSession};

const LIFETIME: Duration = Duration::from_secs(180);
const MAX_REQUEST: usize = 16 * 1024;

struct Flow {
    root: PathBuf,
    id: String,
    status: &'static str,
}
static FLOW: OnceLock<Mutex<Option<Flow>>> = OnceLock::new();
fn flow() -> &'static Mutex<Option<Flow>> {
    FLOW.get_or_init(|| Mutex::new(None))
}

/// Starts one connection flow per process, opening its capability only in the local browser.
pub fn start(
    root: &Path,
    action: &str,
    server: &str,
    assets: [&'static str; 3],
) -> Result<Value, String> {
    if !matches!(action, "create" | "join") {
        return Err("invalid action".into());
    }
    if !cfg!(target_os = "linux") && action == "create" {
        return Err("session create requires Linux".into());
    }
    let server =
        session_client::server_origin(server).map_err(|_| "invalid server origin".to_string())?;
    let root = root
        .canonicalize()
        .map_err(|_| "invalid project directory".to_string())?;
    if !root.is_dir() {
        return Err("invalid project directory".into());
    }
    let mut state = flow()
        .lock()
        .map_err(|_| "connection unavailable".to_string())?;
    if state.as_ref().is_some_and(|f| f.status == "pending") {
        return Err("a connection is already pending".into());
    }
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|_| "cannot start local connection".to_string())?;
    listener
        .set_nonblocking(true)
        .map_err(|_| "cannot start local connection".to_string())?;
    let host = listener
        .local_addr()
        .map_err(|_| "cannot start local connection".to_string())?
        .to_string();
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| "cannot start local connection".to_string())?;
    let capability: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let url = format!("http://{host}/#{capability}");
    *state = Some(Flow {
        root: root.clone(),
        id: capability.clone(),
        status: "pending",
    });
    drop(state);
    let action = action.to_owned();
    let thread_capability = capability.clone();
    let wake_address = host.clone();
    std::thread::spawn(move || {
        serve(
            listener,
            host,
            thread_capability,
            root,
            action,
            server,
            assets,
        )
    });
    if !session_client::open_browser(&url) {
        set_status(&capability, "failed");
        let _ = TcpStream::connect(wake_address);
        return Err("could not open browser".into());
    }
    Ok(json!({"status":"pending"}))
}

/// Returns only non-secret flow state for the selected project.
pub fn status(root: &Path) -> Value {
    let root = root.canonicalize().ok();
    let state = flow().lock().ok();
    let value = state
        .as_ref()
        .and_then(|s| s.as_ref())
        .filter(|f| root.as_ref() == Some(&f.root))
        .map_or("idle", |f| f.status);
    json!({"status":value})
}
fn set_status(id: &str, status: &'static str) {
    if let Ok(mut state) = flow().lock()
        && let Some(flow) = state.as_mut().filter(|flow| flow.id == id)
    {
        flow.status = status;
    }
}
fn pending(root: &Path, id: &str) -> bool {
    flow()
        .lock()
        .ok()
        .and_then(|state| {
            state
                .as_ref()
                .map(|f| f.root == root && f.id == id && f.status == "pending")
        })
        .unwrap_or(false)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Submit {
    name: String,
    owner: String,
    secret: String,
}

#[allow(clippy::too_many_arguments)]
fn serve(
    listener: TcpListener,
    host: String,
    capability: String,
    root: PathBuf,
    action: String,
    server: String,
    assets: [&'static str; 3],
) {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        set_status(&capability, "failed");
        return;
    };
    runtime.block_on(async {
        let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
            set_status(&capability, "failed");
            return;
        };
        let mut listener = Some(listener);
        let deadline = Instant::now() + LIFETIME;
        while let Some(active) = listener.as_ref() {
            let accepted =
                tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), active.accept())
                    .await;
            if !pending(&root, &capability) {
                return;
            }
            let (stream, _) = match accepted {
                Ok(Ok(stream)) => stream,
                Ok(Err(_)) => {
                    set_status(&capability, "failed");
                    return;
                }
                Err(_) => {
                    set_status(&capability, "expired");
                    return;
                }
            };
            let Ok(mut stream) = stream.into_std() else {
                set_status(&capability, "failed");
                return;
            };
            if stream.set_nonblocking(false).is_err() {
                set_status(&capability, "failed");
                return;
            }
            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
            handle(
                &mut stream,
                &host,
                &capability,
                &root,
                &action,
                &server,
                assets,
                deadline,
                &mut listener,
            );
        }
    });
}

#[allow(clippy::too_many_arguments)] // Request handling shares the immutable flow context.
fn handle(
    stream: &mut TcpStream,
    host: &str,
    capability: &str,
    root: &Path,
    action: &str,
    server: &str,
    assets: [&'static str; 3],
    deadline: Instant,
    listener: &mut Option<tokio::net::TcpListener>,
) {
    let Some((head, body)) = read_request(stream, deadline) else {
        reply(
            stream,
            400,
            "application/json",
            br#"{"error":"invalid request"}"#,
        );
        return;
    };
    let Ok(head) = std::str::from_utf8(&head) else {
        return;
    };
    let mut lines = head.split("\r\n");
    let Some(first) = lines.next() else {
        return;
    };
    let parts: Vec<_> = first.split(' ').collect();
    if parts.len() != 3 || parts[2] != "HTTP/1.1" {
        reply(stream, 400, "application/json", b"{}");
        return;
    }
    let mut headers = std::collections::HashMap::new();
    for line in lines.filter(|l| !l.is_empty()) {
        let Some((name, value)) = line.split_once(':') else {
            reply(stream, 400, "application/json", b"{}");
            return;
        };
        if headers
            .insert(name.to_ascii_lowercase(), value.trim())
            .is_some()
        {
            reply(stream, 400, "application/json", b"{}");
            return;
        }
    }
    if headers.get("host").copied() != Some(host) {
        reply(stream, 403, "application/json", b"{}");
        return;
    }
    if parts[0] == "GET" {
        let asset = match parts[1] {
            "/" => Some(("text/html; charset=utf-8", assets[0])),
            "/app.css" => Some(("text/css; charset=utf-8", assets[1])),
            "/app.js" => Some(("text/javascript; charset=utf-8", assets[2])),
            _ => None,
        };
        if let Some((content_type, content)) = asset {
            reply(stream, 200, content_type, content.as_bytes());
        } else {
            reply(stream, 404, "application/json", b"{}");
        }
        return;
    }
    let origin = format!("http://{host}");
    let valid_cap = headers
        .get("x-hypercoop-flow")
        .is_some_and(|v| bool::from(v.as_bytes().ct_eq(capability.as_bytes())));
    let json = headers.get("content-type").is_some_and(|v| {
        v.split(';')
            .next()
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"))
    });
    if parts[0] != "POST"
        || headers.get("origin").copied() != Some(origin.as_str())
        || !valid_cap
        || !json
        || headers
            .get("sec-fetch-site")
            .is_some_and(|v| *v != "same-origin")
    {
        reply(stream, 403, "application/json", b"{}");
        return;
    }
    if Instant::now() >= deadline || !pending(root, capability) {
        set_status(capability, "expired");
        reply(
            stream,
            403,
            "application/json",
            br#"{"error":"flow expired"}"#,
        );
        return;
    }
    let response = match parts[1] {
        "/context"
            if serde_json::from_slice::<serde_json::Map<String, Value>>(&body)
                .is_ok_and(|m| m.is_empty()) =>
        {
            json!({"action":action,"server":server,"project":root.to_string_lossy()})
        }
        "/cancel"
            if serde_json::from_slice::<serde_json::Map<String, Value>>(&body)
                .is_ok_and(|m| m.is_empty()) =>
        {
            drop(listener.take());
            set_status(capability, "cancelled");
            json!({"ok":true})
        }
        "/submit" => {
            let Ok(submit) = serde_json::from_slice::<Submit>(&body) else {
                reply(
                    stream,
                    400,
                    "application/json",
                    br#"{"error":"invalid form"}"#,
                );
                return;
            };
            drop(listener.take());
            let result = if action == "create" {
                SharedSession::create(root, server, &submit.name, &submit.owner, &submit.secret)
                    .map(|invitation| {
                        session_client::write_invitation(server, &submit.name, &invitation).is_err()
                    })
            } else {
                SharedSession::join(root, server, &submit.name, &submit.owner, &submit.secret)
                    .map(|()| false)
            };
            match result {
                Ok(invitation_failed) => {
                    set_status(capability, "connected");
                    let mut response =
                        json!({"ok":true,"dashboard_url":SharedSession::dashboard_url(root).ok()});
                    if invitation_failed {
                        response["warning"] = json!(
                            "Session created, but the invitation could not be saved. Rotate it from the dashboard."
                        );
                    }
                    response
                }
                Err(_) => {
                    set_status(capability, "failed");
                    json!({"error":"Could not connect. Check the details and try again."})
                }
            }
        }
        _ => {
            reply(
                stream,
                400,
                "application/json",
                br#"{"error":"invalid request"}"#,
            );
            return;
        }
    };
    reply(
        stream,
        200,
        "application/json",
        response.to_string().as_bytes(),
    );
}

fn read_request(stream: &mut TcpStream, flow_deadline: Instant) -> Option<(Vec<u8>, Vec<u8>)> {
    let deadline = (Instant::now() + Duration::from_secs(2)).min(flow_deadline);
    let mut data = Vec::new();
    let mut buffer = [0u8; 1024];
    let header_end = loop {
        stream
            .set_read_timeout(Some(deadline.checked_duration_since(Instant::now())?))
            .ok()?;
        let read = stream.read(&mut buffer).ok()?;
        if read == 0 {
            return None;
        }
        data.extend_from_slice(&buffer[..read]);
        if data.len() > MAX_REQUEST {
            return None;
        }
        if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let headers = std::str::from_utf8(&data[..header_end]).ok()?;
    let mut lengths = headers
        .split("\r\n")
        .skip(1)
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.eq_ignore_ascii_case("content-length"));
    let length = match lengths.next() {
        Some((_, value)) => value.trim().parse::<usize>().ok()?,
        None => 0,
    };
    if lengths.next().is_some()
        || headers.split("\r\n").any(|line| {
            line.split_once(':')
                .is_some_and(|(n, _)| n.eq_ignore_ascii_case("transfer-encoding"))
        })
        || header_end.checked_add(length)? > MAX_REQUEST
    {
        return None;
    }
    while data.len() < header_end + length {
        stream
            .set_read_timeout(Some(deadline.checked_duration_since(Instant::now())?))
            .ok()?;
        let read = stream.read(&mut buffer).ok()?;
        if read == 0 {
            return None;
        }
        data.extend_from_slice(&buffer[..read]);
        if data.len() > MAX_REQUEST {
            return None;
        }
    }
    if data.len() != header_end + length {
        return None;
    }
    Some((data[..header_end].to_vec(), data[header_end..].to_vec()))
}
fn reply(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status} OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nContent-Security-Policy: default-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(body);
}
