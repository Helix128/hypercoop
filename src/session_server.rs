use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::io;
use std::net::TcpListener;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Channel, Full, LengthLimitError, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{
    AUTHORIZATION, CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, COOKIE, REFERRER_POLICY,
    RETRY_AFTER, SET_COOKIE, X_CONTENT_TYPE_OPTIONS,
};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tokio::task::AbortHandle;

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
const CONNECTION_DEADLINE: Duration = Duration::from_secs(20);
const SSE_LIFETIME: Duration = Duration::from_secs(600);
const SSE_HEARTBEAT: Duration = Duration::from_secs(15);
const SSE_GLOBAL: usize = 16;
// A new stream past this count closes the credential's oldest one, so a reload never waits
// for the dead tab's slot to time out.
// ponytail: more open tabs than this per credential take turns reconnecting; raise it if that shows up.
const SSE_PER_CREDENTIAL: usize = 4;
const TICKET_TTL: Duration = Duration::from_secs(60);
const TICKETS_PER_CREDENTIAL: usize = 4;
const TICKETS_TOTAL: usize = 64;
const ADMIN_COOKIE_NAME: &str = "hc_admin";
const ADMIN_COOKIE_ATTRIBUTES: &str = "HttpOnly; Secure; SameSite=Strict; Path=/api/v1/admin";
const ADMIN_SESSION_TTL: Duration = Duration::from_secs(3600);
const ADMIN_SESSIONS_MAX: usize = 8;
const COOKIE_NAME: &str = "hc_dash";
const COOKIE_ATTRIBUTES: &str = "HttpOnly; Secure; SameSite=Strict; Path=/api/v1/dashboard";
const CSP: &str = "default-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

type HttpResponse = Response<BoxBody<Bytes, Infallible>>;
type ConnectionPermit = Arc<Mutex<Option<OwnedSemaphorePermit>>>;
type SseTask = (u64, AbortHandle);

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
        sse: Arc::new(Semaphore::new(SSE_GLOBAL)),
        sse_credentials: Mutex::new(HashMap::new()),
        sse_ids: AtomicU64::new(0),
        tickets: Mutex::new(Tickets::default()),
        admin_sessions: Mutex::new(Vec::new()),
        events: broadcast::channel(64).0,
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
                    // The SSE handler takes this permit out so streams do not hold CLI capacity.
                    let permit: ConnectionPermit = Arc::new(Mutex::new(Some(permit)));
                    let (extend, extended) = watch::channel(false);
                    let extend = Arc::new(extend);
                    let service = service_fn(move |request| {
                        let state = state.clone();
                        let permit = permit.clone();
                        let extend = extend.clone();
                        async move {
                            let response = handle(state, &permit, &extend, request)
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
                    let mut connection = std::pin::pin!(connection);
                    let mut limit = CONNECTION_DEADLINE;
                    // An authenticated event stream extends the deadline once to the stream lifetime.
                    while tokio::time::timeout(limit, connection.as_mut())
                        .await
                        .is_err()
                    {
                        if !*extended.borrow() || limit == SSE_LIFETIME {
                            break;
                        }
                        limit = SSE_LIFETIME;
                    }
                });
            }
        })
}

struct ServerState {
    store: SessionStore,
    admin_digest: [u8; 32],
    joins: Mutex<(Instant, u32)>,
    requests: Mutex<RequestWindow>,
    sse: Arc<Semaphore>,
    sse_credentials: Mutex<HashMap<[u8; 32], VecDeque<SseTask>>>,
    sse_ids: AtomicU64,
    tickets: Mutex<Tickets>,
    admin_sessions: Mutex<Vec<AdminLogin>>,
    events: broadcast::Sender<(String, u64)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Session,
    Admin,
}

/// One signed-in admin: only the digest of the cookie id is kept, in memory, oldest first.
struct AdminLogin {
    digest: [u8; 32],
    csrf: String,
    expires: Instant,
}

fn admin_login(logins: &mut Vec<AdminLogin>, id: &str, csrf: &str, now: Instant, ttl: Duration) {
    logins.retain(|login| login.expires > now);
    while logins.len() >= ADMIN_SESSIONS_MAX {
        logins.remove(0);
    }
    logins.push(AdminLogin {
        digest: Sha256::digest(id).into(),
        csrf: csrf.to_owned(),
        expires: now + ttl,
    });
}

/// Returns the CSRF token of a live admin session; expired ones are dropped on every access.
fn admin_lookup(logins: &mut Vec<AdminLogin>, id: &[u8; 32], now: Instant) -> Option<String> {
    logins.retain(|login| login.expires > now);
    logins
        .iter()
        .find(|login| login.digest == *id)
        .map(|login| login.csrf.clone())
}

struct Ticket {
    kind: Kind,
    digest: [u8; 32],
    credential: [u8; 32],
    session: String,
    token: String,
    expires: Instant,
}

/// Single-use sign-in tickets, oldest first. Only digests are kept, in memory only.
#[derive(Default)]
struct Tickets(Vec<Ticket>);

impl Tickets {
    fn mint(
        &mut self,
        kind: Kind,
        session: &str,
        token: &str,
        now: Instant,
        ttl: Duration,
    ) -> Result<String, HttpError> {
        self.0.retain(|ticket| ticket.expires > now);
        let credential: [u8; 32] = Sha256::digest(token).into();
        let mine: Vec<usize> = (0..self.0.len())
            .filter(|&i| self.0[i].credential == credential && self.0[i].kind == kind)
            .collect();
        if mine.len() >= TICKETS_PER_CREDENTIAL {
            self.0.remove(mine[0]);
        } else if self.0.iter().filter(|t| t.kind == kind).count() >= TICKETS_TOTAL {
            return Err(HttpError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "ticket limit reached",
            ));
        }
        let mut random = [0_u8; 32];
        getrandom::fill(&mut random).map_err(|_| internal())?;
        let ticket: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        self.0.push(Ticket {
            kind,
            digest: Sha256::digest(&ticket).into(),
            credential,
            session: session.to_owned(),
            // An admin ticket never carries the admin secret.
            token: if kind == Kind::Admin {
                String::new()
            } else {
                token.to_owned()
            },
            expires: now + ttl,
        });
        Ok(ticket)
    }

    /// Removes the ticket whether or not it is still valid and returns its session and credential,
    /// but only when it is of the expected kind.
    fn redeem(&mut self, ticket: &str, kind: Kind, now: Instant) -> Option<(String, String)> {
        self.0.retain(|ticket| ticket.expires > now);
        let digest: [u8; 32] = Sha256::digest(ticket).into();
        let found = self.0.iter().position(|t| t.digest == digest)?;
        let found = self.0.remove(found);
        (found.kind == kind).then_some((found.session, found.token))
    }

    /// Drops the sign-in tickets of a deleted session.
    fn purge(&mut self, session: &str) {
        self.0
            .retain(|ticket| ticket.kind == Kind::Admin || ticket.session != session);
    }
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

    fn admit(&self, token: Option<&str>) -> Result<(), HttpError> {
        self.requests.lock().map_err(|_| internal())?.admit(token)
    }

    fn sse_slot(self: &Arc<Self>, token: &str) -> Result<SseSlot, HttpError> {
        let global = self.sse.clone().try_acquire_owned().map_err(|_| {
            HttpError::new(StatusCode::SERVICE_UNAVAILABLE, "too many event streams")
        })?;
        Ok(SseSlot {
            _global: global,
            state: self.clone(),
            key: Sha256::digest(token).into(),
            id: self.sse_ids.fetch_add(1, Ordering::Relaxed),
        })
    }

    /// Tracks a running stream and closes the credential's oldest streams past the cap.
    fn sse_track(&self, key: [u8; 32], id: u64, task: AbortHandle) {
        let Ok(mut streams) = self.sse_credentials.lock() else {
            return task.abort();
        };
        let streams = streams.entry(key).or_default();
        streams.retain(|(_, task)| !task.is_finished());
        streams.push_back((id, task));
        while streams.len() > SSE_PER_CREDENTIAL {
            if let Some((_, oldest)) = streams.pop_front() {
                oldest.abort();
            }
        }
    }
}

struct SseSlot {
    _global: OwnedSemaphorePermit,
    state: Arc<ServerState>,
    key: [u8; 32],
    id: u64,
}

impl Drop for SseSlot {
    fn drop(&mut self) {
        if let Ok(mut streams) = self.state.sse_credentials.lock()
            && let Some(list) = streams.get_mut(&self.key)
        {
            list.retain(|(id, _)| *id != self.id);
            if list.is_empty() {
                streams.remove(&self.key);
            }
        }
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
struct PlanCheck {
    plan: SessionPlan,
    release_claims: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanPush {
    plan: SessionPlan,
    release_claims: bool,
    base_revision: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Progress {
    task: String,
    claim: String,
    subtasks_done: Option<Vec<u32>>,
    percent: Option<u8>,
    note: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Revoke {
    member_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rotate {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DashboardSettings {
    member_limit: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DashboardRelease {
    task_id: String,
    version: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credential {
    session: String,
    token: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TicketLogin {
    ticket: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Login {
    Credential(Credential),
    Ticket(TicketLogin),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mint {
    session: String,
}

enum Operation {
    Create,
    Join(String),
    View(String),
    Claim(String),
    Release(String),
    Complete(String),
    Rotate(String),
    Revoke(String),
    PlanCheck(String),
    PlanPush(String),
    Progress(String),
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
                "plan-check" => Self::PlanCheck((*name).into()),
                "plan" => Self::PlanPush((*name).into()),
                "progress" => Self::Progress((*name).into()),
                _ => return Err(HttpError::new(StatusCode::NOT_FOUND, "unknown endpoint")),
            },
            _ => return Err(HttpError::new(StatusCode::NOT_FOUND, "unknown endpoint")),
        };
        Ok(operation)
    }

    /// Runs the operation and returns the response plus the session it wrote, if any.
    fn execute(
        self,
        store: &SessionStore,
        token: &str,
        body: &[u8],
    ) -> Result<(HttpResponse, Option<String>), HttpError> {
        let response = match self {
            Self::Create => {
                let request: Create = parse(body)?;
                let credentials = store.create(&request.name, &request.owner, request.plan)?;
                return Ok((json(StatusCode::CREATED, &credentials)?, Some(request.name)));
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
                (json(StatusCode::CREATED, &credentials)?, name)
            }
            Self::View(name) => {
                return Ok((json(StatusCode::OK, &store.view(&name, token)?)?, None));
            }
            Self::Claim(name) => {
                let request: Claim = parse(body)?;
                let reservation =
                    store.claim(&name, token, &request.task_id, request.client.as_deref())?;
                (json(StatusCode::OK, &reservation)?, name)
            }
            Self::Release(name) => {
                let request: Release = parse(body)?;
                store.release(&name, token, &request.task_id, &request.reservation_id)?;
                (empty(), name)
            }
            Self::Complete(name) => {
                let request: Complete = parse(body)?;
                store.complete(&name, token, &request.task_id, &request.commit)?;
                (empty(), name)
            }
            Self::Rotate(name) => {
                let _: Rotate = parse(body)?;
                (
                    json(StatusCode::OK, &store.rotate_invitation(&name, token)?)?,
                    name,
                )
            }
            Self::PlanCheck(name) => {
                let request: PlanCheck = parse(body)?;
                let diff = store.check_plan(&name, token, &request.plan, request.release_claims)?;
                // Previews write nothing, so no event.
                return Ok((json(StatusCode::OK, &diff)?, None));
            }
            Self::PlanPush(name) => {
                let request: PlanPush = parse(body)?;
                let diff = store.revise_plan(
                    &name,
                    token,
                    &request.plan,
                    request.release_claims,
                    request.base_revision,
                )?;
                // The store accepts only base_revision == live, so the new revision is the next one.
                let mut value = serde_json::to_value(&diff).map_err(|_| internal())?;
                value["plan_revision"] = (request.base_revision + 1).into();
                (json(StatusCode::OK, &value)?, name)
            }
            Self::Progress(name) => {
                let request: Progress = parse(body)?;
                store.report_progress(
                    &name,
                    token,
                    &request.task,
                    &request.claim,
                    request.subtasks_done,
                    request.percent,
                    request.note,
                )?;
                let view = store.dashboard(&name, token)?;
                let task = view
                    .tasks
                    .into_iter()
                    .find(|task| task.id == request.task)
                    .ok_or(StoreError::NotFound)?;
                let value = serde_json::json!({
                    "task": task.id,
                    "subtasks": task.subtasks,
                    "subtasks_done": task.subtasks_done,
                    "progress_percent": task.progress_percent,
                    "progress_kind": task.progress_kind,
                    "progress_note": task.progress_note,
                    "progress_updated_at": task.progress_updated_at,
                });
                (json(StatusCode::OK, &value)?, name)
            }
            Self::Revoke(name) => {
                let request: Revoke = parse(body)?;
                store.revoke(&name, token, &request.member_id)?;
                (empty(), name)
            }
        };
        Ok((response.0, Some(response.1)))
    }
}

async fn handle(
    state: Arc<ServerState>,
    permit: &ConnectionPermit,
    extend: &watch::Sender<bool>,
    request: Request<Incoming>,
) -> Result<HttpResponse, HttpError> {
    let route = (
        request.method().clone(),
        request.uri().query().is_none(),
        request.uri().path(),
    );
    match route {
        (Method::GET, true, "/api/health") => {
            state.admit(None)?;
            return json(StatusCode::OK, &serde_json::json!({ "status": "ok" }));
        }
        (Method::GET, true, path) if asset(path).is_some() => {
            state.admit(None)?;
            let (content_type, cache, body) = asset(path).expect("known asset");
            return Ok(respond(
                StatusCode::OK,
                Some(content_type),
                cache,
                Full::new(Bytes::from_static(body)).boxed(),
            ));
        }
        (Method::POST, true, "/api/v1/dashboard/login") => return login(state, request).await,
        (Method::POST, true, "/api/v1/dashboard/ticket") => return mint(state, request).await,
        (Method::POST, true, "/api/v1/dashboard/logout") => {
            state.admit(None)?;
            let mut response = empty();
            response.headers_mut().insert(
                SET_COOKIE,
                format!("{COOKIE_NAME}=; {COOKIE_ATTRIBUTES}; Max-Age=0")
                    .parse()
                    .map_err(|_| internal())?,
            );
            return Ok(response);
        }
        (Method::GET, true, "/api/v1/dashboard/state") => {
            let (name, token) = dashboard_cookie(&request)?;
            state.admit(Some(&token))?;
            let view = blocking(move || Ok(state.store.dashboard(&name, &token)?)).await?;
            return json(StatusCode::OK, &view);
        }
        (
            Method::POST,
            true,
            path @ ("/api/v1/dashboard/settings"
            | "/api/v1/dashboard/revoke"
            | "/api/v1/dashboard/rotate"
            | "/api/v1/dashboard/release"),
        ) => {
            let path = path.to_owned();
            let (name, token) = dashboard_cookie(&request)?;
            state.admit(Some(&token))?;
            require_json(&request)?;
            let same_origin = single_header(&request, "host").is_some_and(|host| {
                let Ok(authority) = host.parse::<hyper::http::uri::Authority>() else {
                    return false;
                };
                let hostname = authority
                    .host()
                    .trim_start_matches('[')
                    .trim_end_matches(']');
                let loopback = hostname.eq_ignore_ascii_case("localhost")
                    || hostname
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.is_loopback());
                let scheme = if loopback { "http" } else { "https" };
                single_header(&request, "origin").is_some_and(|origin| {
                    origin.eq_ignore_ascii_case(&format!("{scheme}://{host}"))
                })
            });
            let fetch_headers = request.headers().get_all("sec-fetch-site");
            let mut fetch_headers = fetch_headers.iter();
            let fetch_ok = match fetch_headers.next() {
                None => true,
                Some(value) => value.as_bytes() == b"same-origin" && fetch_headers.next().is_none(),
            };
            if !same_origin
                || !fetch_ok
                || single_header(&request, "x-hypercoop-request") != Some("dashboard")
            {
                return Err(HttpError::new(StatusCode::FORBIDDEN, "request not allowed"));
            }
            let body = read_body(request).await?;
            return blocking(move || {
                let value = match path.as_str() {
                    "/api/v1/dashboard/settings" => {
                        let settings: DashboardSettings = parse(&body)?;
                        state
                            .store
                            .set_member_limit(&name, &token, settings.member_limit)?;
                        serde_json::to_value(state.store.dashboard(&name, &token)?)
                            .map_err(|_| internal())?
                    }
                    "/api/v1/dashboard/revoke" => {
                        let request: Revoke = parse(&body)?;
                        state.store.revoke(&name, &token, &request.member_id)?;
                        serde_json::json!({})
                    }
                    "/api/v1/dashboard/rotate" => {
                        let _: Rotate = parse(&body)?;
                        serde_json::to_value(state.store.rotate_invitation(&name, &token)?)
                            .map_err(|_| internal())?
                    }
                    "/api/v1/dashboard/release" => {
                        let request: DashboardRelease = parse(&body)?;
                        state.store.dashboard_release(
                            &name,
                            &token,
                            &request.task_id,
                            request.version,
                        )?;
                        serde_json::json!({})
                    }
                    _ => unreachable!(),
                };
                if let Ok(version) = state.store.version(&name) {
                    let _ = state.events.send((name, version));
                }
                json(StatusCode::OK, &value)
            })
            .await;
        }
        (Method::GET, true, "/api/v1/dashboard/events") => {
            return events(state, permit, extend, &request).await;
        }
        (_, true, path) if path.starts_with("/api/v1/admin/") => {
            return admin(state, request).await;
        }
        _ => {}
    }
    let presented_token = bearer(&request).ok();
    state.admit(presented_token)?;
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
        read_body(request).await?
    } else {
        Bytes::new()
    };
    blocking(move || {
        let (response, written) = operation.execute(&state.store, &token, &body)?;
        if let Some(name) = written
            && let Ok(version) = state.store.version(&name)
        {
            let _ = state.events.send((name, version));
        }
        Ok(response)
    })
    .await
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, HttpError> + Send + 'static,
) -> Result<T, HttpError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| internal())?
}

async fn read_body(request: Request<Incoming>) -> Result<Bytes, HttpError> {
    Ok(tokio::time::timeout(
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
    .to_bytes())
}

fn asset(path: &str) -> Option<(&'static str, &'static str, &'static [u8])> {
    Some(match path {
        "/" => (
            "text/html; charset=utf-8",
            "no-cache",
            include_bytes!("dashboard/index.html"),
        ),
        "/app.css" => (
            "text/css; charset=utf-8",
            "no-cache",
            include_bytes!("dashboard/app.css"),
        ),
        "/app.js" => (
            "text/javascript; charset=utf-8",
            "no-cache",
            include_bytes!("dashboard/app.js"),
        ),
        "/admin" => (
            "text/html; charset=utf-8",
            "no-cache",
            include_bytes!("dashboard/admin.html"),
        ),
        "/admin.css" => (
            "text/css; charset=utf-8",
            "no-cache",
            include_bytes!("dashboard/admin.css"),
        ),
        "/admin.js" => (
            "text/javascript; charset=utf-8",
            "no-cache",
            include_bytes!("dashboard/admin.js"),
        ),
        "/fonts/barlow-condensed-700.woff2" => (
            "font/woff2",
            "public, max-age=604800",
            include_bytes!("dashboard/fonts/barlow-condensed-700.woff2"),
        ),
        _ => return None,
    })
}

async fn login(
    state: Arc<ServerState>,
    request: Request<Incoming>,
) -> Result<HttpResponse, HttpError> {
    state.admit(None)?;
    require_json(&request)?;
    state.admit_join()?;
    let login: Login = parse(&read_body(request).await?)?;
    let Credential { session, token } = match login {
        Login::Credential(credential) => credential,
        Login::Ticket(login) => {
            if !token_format(&login.ticket) {
                return Err(StoreError::Unauthorized.into());
            }
            let redeemed = state.tickets.lock().map_err(|_| internal())?.redeem(
                &login.ticket,
                Kind::Session,
                Instant::now(),
            );
            let (session, token) = redeemed.ok_or(StoreError::Unauthorized)?;
            Credential { session, token }
        }
    };
    if !session_format(&session) || !token_format(&token) {
        return Err(StoreError::Unauthorized.into());
    }
    let cookie = format!("{COOKIE_NAME}={session}:{token}; {COOKIE_ATTRIBUTES}; Max-Age=43200");
    blocking(move || {
        state.store.dashboard(&session, &token)?;
        Ok(())
    })
    .await?;
    let mut response = empty();
    response
        .headers_mut()
        .insert(SET_COOKIE, cookie.parse().map_err(|_| internal())?);
    Ok(response)
}

/// Requiring JSON blocks form-based cross-site requests.
fn require_json(request: &Request<Incoming>) -> Result<(), HttpError> {
    let content_types = request.headers().get_all(CONTENT_TYPE);
    let mut content_types = content_types.iter();
    let is_json = content_types
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"));
    if !is_json || content_types.next().is_some() {
        return Err(HttpError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "requires application/json",
        ));
    }
    Ok(())
}

async fn mint(
    state: Arc<ServerState>,
    request: Request<Incoming>,
) -> Result<HttpResponse, HttpError> {
    let token = bearer(&request)?.to_owned();
    state.admit(Some(&token))?;
    let body: Mint = parse(&read_body(request).await?)?;
    if !session_format(&body.session) {
        return Err(StoreError::Unauthorized.into());
    }
    blocking(move || {
        state.store.dashboard(&body.session, &token)?;
        let ticket = state.tickets.lock().map_err(|_| internal())?.mint(
            Kind::Session,
            &body.session,
            &token,
            Instant::now(),
            TICKET_TTL,
        )?;
        json(StatusCode::OK, &serde_json::json!({ "ticket": ticket }))
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AdminTicketLogin {
    ticket: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteConfirm {
    confirm: String,
}

fn random_hex() -> Result<String, HttpError> {
    let mut random = [0_u8; 32];
    getrandom::fill(&mut random).map_err(|_| internal())?;
    Ok(random.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Reads the digest of the `hc_admin` id from exactly one `Cookie` header holding exactly one such cookie.
fn admin_cookie(request: &Request<Incoming>) -> Result<[u8; 32], HttpError> {
    let headers = request.headers().get_all(COOKIE);
    let mut headers = headers.iter();
    let header = headers.next().and_then(|value| value.to_str().ok());
    let (Some(header), None) = (header, headers.next()) else {
        return Err(StoreError::Unauthorized.into());
    };
    let prefix = format!("{ADMIN_COOKIE_NAME}=");
    let mut values = header
        .split(';')
        .filter_map(|pair| pair.trim().strip_prefix(prefix.as_str()));
    match (values.next(), values.next()) {
        (Some(id), None) if token_format(id) => Ok(Sha256::digest(id).into()),
        _ => Err(StoreError::Unauthorized.into()),
    }
}

/// Returns the CSRF token of the signed-in admin session.
fn admin_session(state: &ServerState, request: &Request<Incoming>) -> Result<String, HttpError> {
    let id = admin_cookie(request)?;
    admin_lookup(
        &mut *state.admin_sessions.lock().map_err(|_| internal())?,
        &id,
        Instant::now(),
    )
    .ok_or_else(|| StoreError::Unauthorized.into())
}

fn single_header<'a>(request: &'a Request<Incoming>, name: &str) -> Option<&'a str> {
    let values = request.headers().get_all(name);
    let mut values = values.iter();
    match (values.next(), values.next()) {
        (Some(value), None) => value.to_str().ok(),
        _ => None,
    }
}

async fn admin(
    state: Arc<ServerState>,
    request: Request<Incoming>,
) -> Result<HttpResponse, HttpError> {
    let path = request.uri().path().to_owned();
    let parts: Vec<_> = path.split('/').collect();
    match (request.method(), parts.as_slice()) {
        (&Method::POST, ["", "api", "v1", "admin", "ticket"]) => {
            let token = bearer(&request)?.to_owned();
            state.admit(Some(&token))?;
            // Wrong secrets burn join quota too.
            state.admit_join()?;
            let provided: [u8; 32] = Sha256::digest(&token).into();
            if !bool::from(state.admin_digest.ct_eq(&provided)) {
                return Err(StoreError::Unauthorized.into());
            }
            let ticket = state.tickets.lock().map_err(|_| internal())?.mint(
                Kind::Admin,
                "",
                &token,
                Instant::now(),
                TICKET_TTL,
            )?;
            json(StatusCode::OK, &serde_json::json!({ "ticket": ticket }))
        }
        (&Method::POST, ["", "api", "v1", "admin", "login"]) => {
            state.admit(None)?;
            require_json(&request)?;
            state.admit_join()?;
            let login: AdminTicketLogin = parse(&read_body(request).await?)?;
            if !token_format(&login.ticket) {
                return Err(StoreError::Unauthorized.into());
            }
            state
                .tickets
                .lock()
                .map_err(|_| internal())?
                .redeem(&login.ticket, Kind::Admin, Instant::now())
                .ok_or(StoreError::Unauthorized)?;
            let (id, csrf) = (random_hex()?, random_hex()?);
            admin_login(
                &mut *state.admin_sessions.lock().map_err(|_| internal())?,
                &id,
                &csrf,
                Instant::now(),
                ADMIN_SESSION_TTL,
            );
            let mut response = json(StatusCode::OK, &serde_json::json!({ "csrf": csrf }))?;
            response.headers_mut().insert(
                SET_COOKIE,
                format!(
                    "{ADMIN_COOKIE_NAME}={id}; {ADMIN_COOKIE_ATTRIBUTES}; Max-Age={}",
                    ADMIN_SESSION_TTL.as_secs()
                )
                .parse()
                .map_err(|_| internal())?,
            );
            Ok(response)
        }
        (&Method::POST, ["", "api", "v1", "admin", "logout"]) => {
            state.admit(None)?;
            admin_session(&state, &request)?;
            let id = admin_cookie(&request)?;
            state
                .admin_sessions
                .lock()
                .map_err(|_| internal())?
                .retain(|login| login.digest != id);
            let mut response = empty();
            response.headers_mut().insert(
                SET_COOKIE,
                format!("{ADMIN_COOKIE_NAME}=; {ADMIN_COOKIE_ATTRIBUTES}; Max-Age=0")
                    .parse()
                    .map_err(|_| internal())?,
            );
            Ok(response)
        }
        (&Method::GET, ["", "api", "v1", "admin", "sessions"]) => {
            state.admit(None)?;
            admin_session(&state, &request)?;
            let overview = blocking(move || Ok(state.store.list_sessions()?)).await?;
            json(StatusCode::OK, &overview)
        }
        (&Method::POST, ["", "api", "v1", "admin", "sessions", name, "delete"]) => {
            state.admit(None)?;
            let csrf = admin_session(&state, &request)?;
            require_json(&request)?;
            let sent = single_header(&request, "x-hc-csrf").unwrap_or_default();
            if !bool::from(sent.as_bytes().ct_eq(csrf.as_bytes())) {
                return Err(HttpError::new(StatusCode::FORBIDDEN, "invalid CSRF token"));
            }
            // The origin must be present and name the host the request was sent to.
            let same_origin = single_header(&request, "origin")
                .and_then(|origin| {
                    origin
                        .strip_prefix("https://")
                        .or_else(|| origin.strip_prefix("http://"))
                })
                .zip(single_header(&request, "host"))
                .is_some_and(|(origin, host)| {
                    !host.is_empty() && origin.eq_ignore_ascii_case(host)
                });
            if !same_origin {
                return Err(HttpError::new(StatusCode::FORBIDDEN, "origin not allowed"));
            }
            let name = (*name).to_owned();
            let body: DeleteConfirm = parse(&read_body(request).await?)?;
            if !session_format(&name) || body.confirm != name {
                return Err(HttpError::new(
                    StatusCode::BAD_REQUEST,
                    "confirmation does not match the session name",
                ));
            }
            blocking(move || {
                state.store.delete_session(&name)?;
                state.tickets.lock().map_err(|_| internal())?.purge(&name);
                // Open streams revalidate, find nothing, and end.
                let _ = state.events.send((name.clone(), 0));
                let at = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |elapsed| elapsed.as_secs());
                eprintln!("admin deleted session {name} at unix time {at}");
                Ok(empty())
            })
            .await
        }
        _ => Err(HttpError::new(StatusCode::NOT_FOUND, "unknown endpoint")),
    }
}

async fn events(
    state: Arc<ServerState>,
    permit: &ConnectionPermit,
    extend: &watch::Sender<bool>,
    request: &Request<Incoming>,
) -> Result<HttpResponse, HttpError> {
    let (name, token) = dashboard_cookie(request)?;
    state.admit(Some(&token))?;
    // Subscribe before validating so no write between the two is missed.
    let mut updates = state.events.subscribe();
    let version = {
        let (state, name, token) = (state.clone(), name.clone(), token.clone());
        blocking(move || Ok(state.store.dashboard(&name, &token)?.version)).await?
    };
    let slot = state.sse_slot(&token)?;
    permit.lock().map_err(|_| internal())?.take();
    extend.send_replace(true);
    let (key, id, tracker) = (slot.key, slot.id, state.clone());
    let (mut sender, body) = Channel::<Bytes, Infallible>::new(4);
    let task = tokio::spawn(async move {
        let _slot = slot;
        let end = tokio::time::Instant::now() + SSE_LIFETIME;
        let mut beat = tokio::time::Instant::now() + SSE_HEARTBEAT;
        let first = format!("retry: 3000\n\nevent: version\ndata: {version}\n\n");
        if sender.send_data(first.into()).await.is_err() {
            return;
        }
        loop {
            let wake = beat.min(end);
            let changed = match tokio::time::timeout_at(wake, updates.recv()).await {
                Err(_) if wake >= end => break,
                Err(_) => {
                    beat += SSE_HEARTBEAT;
                    false
                }
                Ok(Ok((session, _))) if session != name => continue,
                // A lagged receiver may have missed this session's version, so the client refetches.
                Ok(Ok(_)) | Ok(Err(RecvError::Lagged(_))) => true,
                Ok(Err(RecvError::Closed)) => break,
            };
            let current = {
                let (state, name, token) = (state.clone(), name.clone(), token.clone());
                blocking(move || Ok(state.store.dashboard(&name, &token)?.version)).await
            };
            let Ok(current) = current else { break };
            let frame = if changed {
                format!("event: version\ndata: {current}\n\n")
            } else {
                ": heartbeat\n\n".to_owned()
            };
            if sender.send_data(frame.into()).await.is_err() {
                break;
            }
        }
    });
    tracker.sse_track(key, id, task.abort_handle());
    let mut response = respond(
        StatusCode::OK,
        Some("text/event-stream"),
        "no-cache",
        body.boxed(),
    );
    response
        .headers_mut()
        .insert("x-accel-buffering", "no".parse().expect("valid header"));
    Ok(response)
}

/// Reads the dashboard credential from exactly one `Cookie` header holding exactly one `hc_dash`.
fn dashboard_cookie(request: &Request<Incoming>) -> Result<(String, String), HttpError> {
    let headers = request.headers().get_all(COOKIE);
    let mut headers = headers.iter();
    let header = headers.next().and_then(|value| value.to_str().ok());
    let (Some(header), None) = (header, headers.next()) else {
        return Err(StoreError::Unauthorized.into());
    };
    let mut values = header
        .split(';')
        .filter_map(|pair| pair.trim().strip_prefix("hc_dash="));
    let credential = match (values.next(), values.next()) {
        (Some(value), None) => value.split_once(':'),
        _ => None,
    };
    match credential {
        Some((name, token)) if session_format(name) && token_format(token) => {
            Ok((name.to_owned(), token.to_owned()))
        }
        _ => Err(StoreError::Unauthorized.into()),
    }
}

fn session_format(name: &str) -> bool {
    (1..=48).contains(&name.len())
        && name
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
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

fn respond(
    status: StatusCode,
    content_type: Option<&str>,
    cache: &str,
    body: BoxBody<Bytes, Infallible>,
) -> HttpResponse {
    let mut builder = Response::builder()
        .status(status)
        .header(CACHE_CONTROL, cache)
        .header(CONTENT_SECURITY_POLICY, CSP)
        .header(X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(REFERRER_POLICY, "no-referrer");
    if let Some(content_type) = content_type {
        builder = builder.header(CONTENT_TYPE, content_type);
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        builder = builder.header(RETRY_AFTER, "60");
    }
    builder.body(body).expect("valid response")
}

fn response(status: StatusCode, body: Bytes) -> HttpResponse {
    respond(
        status,
        Some("application/json"),
        "no-store",
        Full::new(body).boxed(),
    )
}

fn empty() -> HttpResponse {
    respond(
        StatusCode::NO_CONTENT,
        None,
        "no-store",
        Full::new(Bytes::new()).boxed(),
    )
}

fn json(status: StatusCode, payload: &impl Serialize) -> Result<HttpResponse, HttpError> {
    let body = serde_json::to_vec(payload).map_err(|_| internal())?;
    Ok(response(status, body.into()))
}

fn internal() -> HttpError {
    HttpError::new(StatusCode::INTERNAL_SERVER_ERROR, "server error")
}

#[derive(Debug)]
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
mod ticket_tests {
    use super::*;

    #[test]
    fn tickets_are_single_use_expire_and_cap_per_credential() {
        let mut tickets = Tickets::default();
        let (a, b) = ("a".repeat(64), "b".repeat(64));
        let now = Instant::now();
        let ttl = Duration::from_secs(60);
        let first = tickets.mint(Kind::Session, "s", &a, now, ttl).unwrap();
        assert!(token_format(&first));
        assert_eq!(
            tickets.redeem(&first, Kind::Session, now),
            Some(("s".into(), a.clone()))
        );
        assert_eq!(tickets.redeem(&first, Kind::Session, now), None);
        let stale = tickets.mint(Kind::Session, "s", &a, now, ttl).unwrap();
        assert_eq!(tickets.redeem(&stale, Kind::Session, now + ttl), None);
        let other = tickets.mint(Kind::Session, "s", &b, now, ttl).unwrap();
        let minted: Vec<_> = (0..5)
            .map(|_| tickets.mint(Kind::Session, "s", &a, now, ttl).unwrap())
            .collect();
        assert_eq!(tickets.redeem(&minted[0], Kind::Session, now), None);
        assert!(tickets.redeem(&minted[1], Kind::Session, now).is_some());
        assert!(tickets.redeem(&other, Kind::Session, now).is_some());
    }
}

#[cfg(test)]
mod admin_tests {
    use super::*;

    #[test]
    fn ticket_kinds_are_separate_and_purge_follows_the_session() {
        let mut tickets = Tickets::default();
        let (a, admin) = ("a".repeat(64), "c".repeat(64));
        let (now, ttl) = (Instant::now(), Duration::from_secs(60));
        let session = tickets.mint(Kind::Session, "s", &a, now, ttl).unwrap();
        let owner = tickets.mint(Kind::Admin, "", &admin, now, ttl).unwrap();
        assert_eq!(tickets.redeem(&session, Kind::Admin, now), None);
        assert_eq!(tickets.redeem(&owner, Kind::Session, now), None);
        let owner = tickets.mint(Kind::Admin, "", &admin, now, ttl).unwrap();
        let (keep, drop) = (
            tickets.mint(Kind::Session, "t", &a, now, ttl).unwrap(),
            tickets.mint(Kind::Session, "s", &a, now, ttl).unwrap(),
        );
        tickets.purge("s");
        assert_eq!(tickets.redeem(&drop, Kind::Session, now), None);
        assert!(tickets.redeem(&keep, Kind::Session, now).is_some());
        assert!(tickets.redeem(&owner, Kind::Admin, now).is_some());
    }

    #[test]
    fn session_ticket_flood_leaves_admin_mint_open() {
        let mut tickets = Tickets::default();
        let (now, ttl) = (Instant::now(), Duration::from_secs(60));
        for i in 0..TICKETS_TOTAL {
            tickets
                .mint(Kind::Session, "s", &format!("{i:064x}"), now, ttl)
                .unwrap();
        }
        assert!(
            tickets
                .mint(Kind::Session, "s", &"f".repeat(64), now, ttl)
                .is_err()
        );
        assert!(
            tickets
                .mint(Kind::Admin, "", &"c".repeat(64), now, ttl)
                .is_ok()
        );
    }

    #[test]
    fn admin_sessions_cap_evict_oldest_and_expire() {
        let mut logins = Vec::new();
        let (now, ttl) = (Instant::now(), Duration::from_secs(3600));
        let id = |i: usize| format!("{i:064x}");
        for i in 0..=ADMIN_SESSIONS_MAX {
            admin_login(&mut logins, &id(i), "csrf", now, ttl);
        }
        assert_eq!(logins.len(), ADMIN_SESSIONS_MAX);
        let digest = |i: usize| -> [u8; 32] { Sha256::digest(id(i)).into() };
        assert_eq!(admin_lookup(&mut logins, &digest(0), now), None);
        assert!(admin_lookup(&mut logins, &digest(1), now).is_some());
        assert_eq!(admin_lookup(&mut logins, &digest(1), now + ttl), None);
        assert!(logins.is_empty());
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
