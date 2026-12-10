use std::convert::Infallible;
use std::io;
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, RETRY_AFTER};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::sync::Semaphore;

use crate::contracts::Hashes;
use crate::session_store::{SessionPlan, SessionStore, StoreError};

const BODY_LIMIT: usize = 256 * 1024;
const JOIN_WINDOW: Duration = Duration::from_secs(60);
const JOINS_PER_WINDOW: u32 = 30;
const MAX_CONNECTIONS: usize = 32;
const REQUEST_WINDOW: Duration = Duration::from_secs(60);
const REQUESTS_PER_WINDOW: u32 = 3_000;
const REQUESTS_PER_CREDENTIAL: u32 = 120;
const CREDENTIAL_BUCKETS: usize = 1_024;

type HttpResponse = Response<Full<Bytes>>;

pub fn serve(listener: TcpListener, store: SessionStore, admin_token: &str) -> io::Result<()> {
    if !listener.local_addr()?.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the HTTP server must listen on loopback",
        ));
    }
    if !token_format(admin_token) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the server admin token must be 64 lowercase hexadecimal characters",
        ));
    }
    listener.set_nonblocking(true)?;
    let state = Arc::new(ServerState {
        store,
        admin_digest: Sha256::digest(admin_token).into(),
        joins: Mutex::new((Instant::now(), 0)),
        requests: Mutex::new(RequestWindow::new()),
    });
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?
        .block_on(async {
            let listener = tokio::net::TcpListener::from_std(listener)?;
            let capacity = Arc::new(Semaphore::new(MAX_CONNECTIONS));
            loop {
                let permit = capacity
                    .clone()
                    .acquire_owned()
                    .await
                    .expect("open semaphore");
                let (stream, _) = listener.accept().await?;
                let state = state.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let service = service_fn(move |request| {
                        let state = state.clone();
                        async move {
                            let response = handle(state, request)
                                .await
                                .unwrap_or_else(HttpError::response);
                            Ok::<_, Infallible>(response)
                        }
                    });
                    let connection = http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(Duration::from_secs(5))
                        .max_buf_size(8192)
                        .keep_alive(false)
                        .serve_connection(TokioIo::new(stream), service);
                    let _ = tokio::time::timeout(Duration::from_secs(20), connection).await;
                });
            }
        })
}

struct ServerState {
    store: SessionStore,
    admin_digest: [u8; 32],
    joins: Mutex<(Instant, u32)>,
    requests: Mutex<RequestWindow>,
}

struct RequestWindow {
    started: Instant,
    total: u32,
    credentials: [u32; CREDENTIAL_BUCKETS],
}

impl RequestWindow {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            total: 0,
            credentials: [0; CREDENTIAL_BUCKETS],
        }
    }

    fn admit(&mut self, token: Option<&str>) -> Result<(), HttpError> {
        if self.started.elapsed() >= REQUEST_WINDOW {
            *self = Self::new();
        }
        if self.total >= REQUESTS_PER_WINDOW {
            return Err(HttpError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "request limit reached",
            ));
        }
        self.total += 1;
        if let Some(token) = token {
            // shortcut: credential buckets can collide; use trusted client identity for larger deployments.
            let digest = Sha256::digest(token);
            let bucket = u16::from_be_bytes([digest[0], digest[1]]) as usize % CREDENTIAL_BUCKETS;
            if self.credentials[bucket] >= REQUESTS_PER_CREDENTIAL {
                return Err(HttpError::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    "request limit reached",
                ));
            }
            self.credentials[bucket] += 1;
        }
        Ok(())
    }
}

impl ServerState {
    fn admit_join(&self) -> Result<(), HttpError> {
        // shortcut: the single-team origin uses a shared quota behind the tunnel; use trusted per-client identity for multi-team hosting.
        let mut window = self.joins.lock().map_err(|_| internal())?;
        if window.0.elapsed() >= JOIN_WINDOW {
            *window = (Instant::now(), 0);
        }
        if window.1 >= JOINS_PER_WINDOW {
            return Err(HttpError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "join limit reached",
            ));
        }
        window.1 += 1;
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    name: String,
    owner: String,
    plan: SessionPlan,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Join {
    invitation: String,
    owner: String,
    repository: String,
    hashes: Hashes,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Claim {
    task_id: String,
    #[serde(default)]
    client: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Release {
    task_id: String,
    reservation_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Complete {
    task_id: String,
    commit: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Revoke {
    member_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rotate {}

enum Operation {
    Create,
    Join(String),
    View(String),
    Claim(String),
    Release(String),
    Complete(String),
    Rotate(String),
    Revoke(String),
}

impl Operation {
    fn from_request(request: &Request<Incoming>) -> Result<Self, HttpError> {
        let path = request.uri().path();
        if request.uri().query().is_some() || path.len() > 128 {
            return Err(HttpError::new(StatusCode::NOT_FOUND, "unknown endpoint"));
        }
        let parts: Vec<_> = path.split('/').collect();
        let operation = match (request.method(), parts.as_slice()) {
            (&Method::POST, ["", "api", "v1", "sessions"]) => Self::Create,
            (&Method::GET, ["", "api", "v1", "sessions", name]) => Self::View((*name).into()),
            (&Method::POST, ["", "api", "v1", "sessions", name, action]) => match *action {
                "join" => Self::Join((*name).into()),
                "claim" => Self::Claim((*name).into()),
                "release" => Self::Release((*name).into()),
                "complete" => Self::Complete((*name).into()),
                "rotate-invitation" => Self::Rotate((*name).into()),
                "revoke" => Self::Revoke((*name).into()),
                _ => return Err(HttpError::new(StatusCode::NOT_FOUND, "unknown endpoint")),
            },
            _ => return Err(HttpError::new(StatusCode::NOT_FOUND, "unknown endpoint")),
        };
        Ok(operation)
    }

    fn execute(
        self,
        store: &SessionStore,
        token: &str,
        body: &[u8],
    ) -> Result<HttpResponse, HttpError> {
        match self {
            Self::Create => {
                let request: Create = parse(body)?;
                let credentials = store.create(&request.name, &request.owner, request.plan)?;
                json(StatusCode::CREATED, &credentials)
            }
            Self::Join(name) => {
                let request: Join = parse(body)?;
                let credentials = store.join(
                    &name,
                    &request.invitation,
                    &request.owner,
                    &request.repository,
                    &request.hashes,
                )?;
                json(StatusCode::CREATED, &credentials)
            }
            Self::View(name) => json(StatusCode::OK, &store.view(&name, token)?),
            Self::Claim(name) => {
                let request: Claim = parse(body)?;
                json(
                    StatusCode::OK,
                    &store.claim(&name, token, &request.task_id, request.client.as_deref())?,
                )
            }
            Self::Release(name) => {
                let request: Release = parse(body)?;
                store.release(&name, token, &request.task_id, &request.reservation_id)?;
                Ok(response(StatusCode::NO_CONTENT, Bytes::new()))
            }
            Self::Complete(name) => {
                let request: Complete = parse(body)?;
                store.complete(&name, token, &request.task_id, &request.commit)?;
                Ok(response(StatusCode::NO_CONTENT, Bytes::new()))
            }
            Self::Rotate(name) => {
                let _: Rotate = parse(body)?;
                json(StatusCode::OK, &store.rotate_invitation(&name, token)?)
            }
            Self::Revoke(name) => {
                let request: Revoke = parse(body)?;
                store.revoke(&name, token, &request.member_id)?;
                Ok(response(StatusCode::NO_CONTENT, Bytes::new()))
            }
        }
    }
}

async fn handle(
    state: Arc<ServerState>,
    request: Request<Incoming>,
) -> Result<HttpResponse, HttpError> {
    if request.method() == Method::GET
        && request
            .uri()
            .path_and_query()
            .is_some_and(|p| p == "/api/health")
    {
        return json(StatusCode::OK, &serde_json::json!({ "status": "ok" }));
    }
    let presented_token = bearer(&request).ok();
    state
        .requests
        .lock()
        .map_err(|_| internal())?
        .admit(presented_token)?;
    let operation = Operation::from_request(&request)?;
    let token = if matches!(operation, Operation::Join(_)) {
        state.admit_join()?;
        String::new()
    } else {
        let token = bearer(&request)?;
        if matches!(operation, Operation::Create) {
            let provided: [u8; 32] = Sha256::digest(token).into();
            if !bool::from(state.admin_digest.ct_eq(&provided)) {
                return Err(StoreError::Unauthorized.into());
            }
        }
        token.to_owned()
    };
    let body = if request.method() == Method::POST {
        tokio::time::timeout(
            Duration::from_secs(5),
            Limited::new(request.into_body(), BODY_LIMIT).collect(),
        )
        .await
        .map_err(|_| HttpError::new(StatusCode::REQUEST_TIMEOUT, "request body timed out"))?
        .map_err(|error| {
            if error.is::<LengthLimitError>() {
                HttpError::new(StatusCode::PAYLOAD_TOO_LARGE, "request body is too large")
            } else {
                HttpError::new(StatusCode::BAD_REQUEST, "invalid request body")
            }
        })?
        .to_bytes()
    } else {
        Bytes::new()
    };
    tokio::task::spawn_blocking(move || operation.execute(&state.store, &token, &body))
        .await
        .map_err(|_| internal())?
}

fn bearer(request: &Request<Incoming>) -> Result<&str, HttpError> {
    let headers = request.headers().get_all(AUTHORIZATION);
    let mut headers = headers.iter();
    let token = headers
        .next()
        .and_then(|header| header.to_str().ok())
        .and_then(|header| header.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("Bearer"))
        .map(|(_, token)| token)
        .filter(|token| token_format(token));
    match token {
        Some(token) if headers.next().is_none() => Ok(token),
        _ => Err(StoreError::Unauthorized.into()),
    }
}

fn token_format(token: &str) -> bool {
    token.len() == 64
        && token
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn parse<T: DeserializeOwned>(body: &[u8]) -> Result<T, HttpError> {
    serde_json::from_slice(body)
        .map_err(|_| HttpError::new(StatusCode::BAD_REQUEST, "invalid JSON request"))
}

fn response(status: StatusCode, body: Bytes) -> HttpResponse {
    let mut builder = Response::builder()
        .status(status)
        .header(CACHE_CONTROL, "no-store");
    if status != StatusCode::NO_CONTENT {
        builder = builder.header(CONTENT_TYPE, "application/json");
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        builder = builder.header(RETRY_AFTER, "60");
    }
    builder.body(Full::new(body)).expect("valid response")
}

fn json(status: StatusCode, payload: &impl Serialize) -> Result<HttpResponse, HttpError> {
    let body = serde_json::to_vec(payload).map_err(|_| internal())?;
    Ok(response(status, body.into()))
}

fn internal() -> HttpError {
    HttpError::new(StatusCode::INTERNAL_SERVER_ERROR, "server error")
}

struct HttpError {
    status: StatusCode,
    message: String,
}

impl HttpError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    fn response(self) -> HttpResponse {
        let body = serde_json::json!({ "error": self.message }).to_string();
        response(self.status, Bytes::from(body))
    }
}

impl From<StoreError> for HttpError {
    fn from(error: StoreError) -> Self {
        let status = match error {
            StoreError::Invalid(_) => StatusCode::BAD_REQUEST,
            StoreError::Unauthorized => StatusCode::UNAUTHORIZED,
            StoreError::Forbidden => StatusCode::FORBIDDEN,
            StoreError::NotFound => StatusCode::NOT_FOUND,
            StoreError::Conflict(_) => StatusCode::CONFLICT,
            StoreError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            StoreError::Internal => return internal(),
        };
        Self::new(status, error.to_string())
    }
}

#[cfg(test)]
mod rate_tests {
    use super::*;

    #[test]
    fn rate_limits_credential_and_global_requests_and_resets() {
        let mut window = RequestWindow::new();
        let token = "a".repeat(64);
        for _ in 0..REQUESTS_PER_CREDENTIAL {
            assert!(window.admit(Some(&token)).is_ok());
        }
        assert!(matches!(
            window.admit(Some(&token)),
            Err(HttpError {
                status: StatusCode::TOO_MANY_REQUESTS,
                ..
            })
        ));
        while window.total < REQUESTS_PER_WINDOW {
            let arbitrary = format!("{:064x}", window.total + 1);
            let _ = window.admit(Some(&arbitrary));
        }
        assert!(matches!(
            window.admit(None),
            Err(HttpError {
                status: StatusCode::TOO_MANY_REQUESTS,
                ..
            })
        ));
        window.started = Instant::now() - REQUEST_WINDOW;
        assert!(window.admit(Some(&token)).is_ok());
    }
}
