//! Explicit, loopback-only project dashboard.

use std::{
    collections::BTreeMap,
    convert::Infallible,
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use http_body_util::Full;
use hyper::{
    Method, Request, Response, StatusCode,
    body::Bytes,
    header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};

use crate::{
    config::{self, WorkflowMode},
    contracts,
    graph::{EdgeKind, TaskGraph},
    session_store::{DashboardCriterion, DashboardEdge, DashboardLane, DashboardTask, SessionRole},
    specs::{TaskClass, tasks_conflict_for_class},
    state::{self, TaskState},
};

type Reply = Response<Full<Bytes>>;

const CSP: &str = "default-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";
const EVIDENCE_LIMIT: usize = 64 * 1024;
const EVIDENCE_ITEM_LIMIT: usize = 16 * 1024;
static SERVERS: OnceLock<Mutex<BTreeMap<PathBuf, String>>> = OnceLock::new();

pub fn bind() -> Result<(TcpListener, String), String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|error| error.to_string())?;
    let address = listener.local_addr().map_err(|error| error.to_string())?;
    Ok((listener, format!("http://{address}")))
}

pub fn open_in_background(root: &Path) -> Result<String, String> {
    let root = root.canonicalize().map_err(|error| error.to_string())?;
    let servers = SERVERS.get_or_init(|| Mutex::new(BTreeMap::new()));
    let mut servers = servers
        .lock()
        .map_err(|_| "local dashboard state is unavailable")?;
    if let Some(url) = servers.get(&root) {
        if url
            .strip_prefix("http://")
            .and_then(|address| address.parse().ok())
            .is_some_and(|address| {
                TcpStream::connect_timeout(&address, Duration::from_millis(50)).is_ok()
            })
        {
            return Ok(url.clone());
        }
        servers.remove(&root);
    }
    let (listener, url) = bind()?;
    let server_root = root.clone();
    std::thread::Builder::new()
        .name("hypercoop-local-dashboard".into())
        .spawn(move || run(listener, server_root))
        .map_err(|error| error.to_string())?;
    servers.insert(root, url.clone());
    Ok(url)
}

pub fn serve_foreground(root: &Path, open_browser: bool) -> Result<(), String> {
    let root = root.canonicalize().map_err(|error| error.to_string())?;
    let (listener, url) = bind()?;
    println!("Local dashboard: {url}");
    if open_browser {
        crate::session_client::open_or_print(&url);
    }
    run(listener, root)
}

fn run(listener: TcpListener, root: PathBuf) -> ! {
    let expected_host = format!(
        "127.0.0.1:{}",
        listener.local_addr().expect("bound listener").port()
    );
    listener
        .set_nonblocking(true)
        .expect("loopback listener is valid");
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("dashboard runtime starts")
        .block_on(async move {
            let listener =
                tokio::net::TcpListener::from_std(listener).expect("listener is nonblocking");
            let root = Arc::new(root);
            let expected_host = Arc::new(expected_host);
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    continue;
                };
                let root = root.clone();
                let expected_host = expected_host.clone();
                tokio::spawn(async move {
                    let service = service_fn(move |request| {
                        handle(request, root.clone(), expected_host.clone())
                    });
                    let _ = http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                });
            }
        })
}

async fn handle(
    request: Request<hyper::body::Incoming>,
    root: Arc<PathBuf>,
    expected_host: Arc<String>,
) -> Result<Reply, Infallible> {
    let path = request.uri().path();
    let host_ok = request
        .headers()
        .get("host")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|host| host.eq_ignore_ascii_case(expected_host.as_str()));
    if !host_ok || request.uri().query().is_some() {
        return Ok(reply(
            StatusCode::BAD_REQUEST,
            "text/plain; charset=utf-8",
            "request not allowed",
        ));
    }
    if request.method() != Method::GET {
        return Ok(reply(
            StatusCode::METHOD_NOT_ALLOWED,
            "text/plain; charset=utf-8",
            "method not allowed",
        ));
    }
    if path == "/api/v1/dashboard/state" {
        return Ok(match local_state(root.as_path()) {
            Ok(value) => reply(StatusCode::OK, "application/json; charset=utf-8", value.to_string()),
            Err(message) => reply(StatusCode::OK, "application/json; charset=utf-8", json!({"name":"Local project", "repository":root.display().to_string(), "version":0, "member_id":"local", "role":"participant", "tasks":[], "edges":[], "lanes":[], "members":[], "revoked":[], "plan_revision":0, "plan_history":[], "member_limit":0, "member_limit_max":0, "local":true, "notice":message}).to_string()),
        });
    }
    let asset = match path {
        "/" => Some((
            "text/html; charset=utf-8",
            include_bytes!("dashboard/index.html").as_slice(),
        )),
        "/app.css" => Some((
            "text/css; charset=utf-8",
            include_bytes!("dashboard/app.css").as_slice(),
        )),
        "/app.js" => Some((
            "text/javascript; charset=utf-8",
            include_bytes!("dashboard/app.js").as_slice(),
        )),
        "/fonts/barlow-condensed-700.woff2" => Some((
            "font/woff2",
            include_bytes!("dashboard/fonts/barlow-condensed-700.woff2").as_slice(),
        )),
        _ => None,
    };
    Ok(match asset {
        Some((kind, body)) => reply(StatusCode::OK, kind, body),
        None => reply(
            StatusCode::NOT_FOUND,
            "text/plain; charset=utf-8",
            "not found",
        ),
    })
}

fn reply(status: StatusCode, kind: &str, body: impl Into<Bytes>) -> Reply {
    let mut response = Response::new(Full::new(body.into()));
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(CONTENT_TYPE, kind.parse().expect("valid content type"));
    response
        .headers_mut()
        .insert(CACHE_CONTROL, "no-store".parse().unwrap());
    response
        .headers_mut()
        .insert(CONTENT_SECURITY_POLICY, CSP.parse().unwrap());
    response
        .headers_mut()
        .insert("x-content-type-options", "nosniff".parse().unwrap());
    response
        .headers_mut()
        .insert("referrer-policy", "no-referrer".parse().unwrap());
    response
}

fn local_state(root: &Path) -> Result<Value, String> {
    let inspection = contracts::inspect_project(root);
    if inspection.absent {
        return Err("No Hypercoop task plan yet. Add docs/PRD.md, docs/ARCHITECTURE.md and docs/TASKS.md to see project work here.".into());
    }
    if !inspection.errors.is_empty() {
        return Err(inspection
            .errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; "));
    }
    let records = state::load_all(root)?;
    let config = config::load(root)?;
    let graph = TaskGraph::build(&inspection.tasks, &records)?;
    let waves: BTreeMap<_, _> = graph
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), node.wave))
        .collect();
    let criteria = contracts::load_criteria(root)?;
    let research: std::collections::BTreeSet<_> = inspection
        .tasks
        .iter()
        .filter(|task| task.class == TaskClass::Research)
        .map(|task| task.id.as_str())
        .collect();
    let done: std::collections::BTreeSet<_> = inspection
        .tasks
        .iter()
        .filter(|task| {
            task.completed
                || records
                    .get(&task.id)
                    .is_some_and(|record| record.status == TaskState::Completed)
        })
        .map(|task| task.id.as_str())
        .collect();
    let approval_note = if config.mode == WorkflowMode::Strict {
        match inspection
            .hashes
            .as_ref()
            .and_then(|hashes| contracts::approval_state(root, hashes).ok())
        {
            Some(contracts::ApprovalState::Approved) => None,
            Some(contracts::ApprovalState::Missing) | None => {
                Some("Waiting for human approval of the current plan")
            }
            Some(contracts::ApprovalState::Stale) => {
                Some("Waiting for human approval because the plan changed")
            }
            Some(contracts::ApprovalState::Invalid) => {
                Some("Waiting for a valid human plan approval")
            }
        }
    } else {
        None
    };
    let tasks: Vec<_> = inspection
        .tasks
        .iter()
        .map(|task| {
            let record = records.get(&task.id);
            let integrated =
                task.completed || record.is_some_and(|r| r.status == TaskState::Completed);
            let active_conflict =
                if integrated || record.is_some_and(|record| record.status.is_active()) {
                    None
                } else {
                    records
                        .values()
                        .filter(|active| active.status.is_active() && active.task_id != task.id)
                        .filter_map(|active| {
                            inspection
                                .tasks
                                .iter()
                                .find(|other| other.id == active.task_id)
                                .map(|other| (active, other))
                        })
                        .find(|(_, other)| tasks_conflict_for_class(task, other))
                        .map(|(active, _)| {
                            format!(
                                "Waiting for active task {} to finish overlapping work",
                                active.task_id
                            )
                        })
                };
            let unmet: Vec<_> = task
                .dependencies
                .iter()
                .filter(|id| !done.contains(id.as_str()))
                .cloned()
                .collect();
            let status = if integrated {
                "integrated"
            } else if record.is_some_and(|r| r.status.is_active()) {
                "claimed"
            } else if record.is_some_and(|r| {
                matches!(r.status, TaskState::Escalated | TaskState::MergeConflict)
            }) {
                "blocked"
            } else if approval_note.is_none() && unmet.is_empty() && active_conflict.is_none() {
                "ready"
            } else {
                "blocked"
            };
            let lane = task
                .milestone
                .clone()
                .unwrap_or_else(|| task.class.as_str().to_owned());
            let evidence = read_research(root, &task.id, &task.dependencies, &research);
            let phase = record.and_then(|r| match r.status {
                TaskState::NeedsFix => Some("needs_fix"),
                TaskState::QaPassed => Some("review"),
                TaskState::MergeConflict => Some("merge_conflict"),
                TaskState::Escalated => Some("escalated"),
                TaskState::InProgress => None,
                TaskState::Completed => None,
            });
            let mut value = serde_json::to_value(DashboardTask {
                id: task.id.clone(),
                description: task.description.clone(),
                class: task.class,
                dependencies: task.dependencies.clone(),
                acceptance: task.acceptance.clone(),
                files: task.files.clone(),
                status,
                holder: record.and_then(|r| r.owner.clone()),
                owner: record.and_then(|r| r.owner.clone()),
                client: None,
                claimed_at: record.map(|r| r.claimed_at),
                commit: None,
                integrated_at: record
                    .filter(|r| r.status == TaskState::Completed)
                    .map(|r| r.updated_at),
                integrated_by: record
                    .filter(|r| r.status == TaskState::Completed)
                    .and_then(|r| r.owner.clone()),
                changed_in_revision: None,
                subtasks: task.subtasks.clone(),
                progress_percent: None,
                progress_kind: None,
                progress_note: None,
                subtasks_done: Vec::new(),
                progress_updated_at: None,
                criteria: task
                    .acceptance
                    .iter()
                    .map(|id| DashboardCriterion {
                        id: id.clone(),
                        text: criteria.get(id).cloned(),
                    })
                    .collect(),
                milestone: task.milestone.clone(),
                boost: task.boost,
                lane,
                lane_kind: if task.milestone.is_some() {
                    "milestone"
                } else {
                    "class"
                },
                wave: waves.get(task.id.as_str()).copied().unwrap_or(0),
                qa_attempts: record.map(|r| r.qa_reports.len() as u32),
                escalated: record.map(|r| r.status == TaskState::Escalated),
                usage_cost: None,
            })
            .expect("dashboard task serializes");
            value["branch"] = json!(record.and_then(|r| r.branch.clone()));
            value["worktree"] = json!(record.and_then(|r| r.worktree.clone()));
            value["phase"] = json!(phase);
            value["state_note"] = json!(
                record
                    .and_then(|r| r.escalation_reason.clone())
                    .or_else(|| record
                        .filter(|r| r.status == TaskState::MergeConflict)
                        .map(|_| "Merge conflict needs resolution".to_owned()))
                    .or_else(|| record
                        .filter(|r| r.status == TaskState::Escalated)
                        .map(|_| "Task is escalated and needs a decision".to_owned()))
                    .or_else(|| approval_note.map(str::to_owned))
                    .or(active_conflict)
                    .or_else(
                        || (!unmet.is_empty()).then(|| format!("Waiting for {}", unmet.join(", ")))
                    )
            );
            value["evidence"] = json!(evidence);
            value
        })
        .collect();
    let members: Vec<_> = records.values().filter_map(|record| record.owner.as_ref().map(|owner| json!({"id":owner,"owner":owner,"role":"participant","claims":records.values().filter(|other| other.owner.as_ref()==Some(owner) && other.status.is_active()).map(|other| other.task_id.clone()).collect::<Vec<_>>(),"integrated":[]}))).collect::<Vec<_>>();
    let members = unique_members(members);
    let edges: Vec<_> = graph
        .edges
        .iter()
        .filter(|edge| edge.kind != EdgeKind::State)
        .map(|edge| DashboardEdge {
            from: edge.from.clone(),
            to: edge.to.clone(),
            kind: edge.kind.as_str(),
            label: edge.label.clone(),
        })
        .collect();
    let lanes: Vec<_> = graph
        .lanes
        .iter()
        .map(|lane| DashboardLane {
            kind: lane.kind.clone(),
            label: lane.label.clone(),
            first_wave: lane.first_wave,
            tasks: lane.nodes.clone(),
        })
        .collect();
    let mut result = serde_json::to_value(crate::session_store::DashboardView {
        name: root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Local project")
            .to_owned(),
        repository: root.display().to_string(),
        version: 0,
        member_id: "local".into(),
        role: SessionRole::Participant,
        tasks: Vec::new(),
        edges,
        lanes,
        members: Vec::new(),
        revoked: Vec::new(),
        plan_revision: 0,
        plan_history: Vec::new(),
        member_limit: 0,
        member_limit_max: 0,
    })
    .expect("dashboard view serializes");
    result["tasks"] = json!(tasks);
    result["members"] = json!(members);
    result["local"] = json!(true);
    Ok(result)
}

fn unique_members(members: Vec<Value>) -> Vec<Value> {
    let mut seen = std::collections::BTreeSet::new();
    members
        .into_iter()
        .filter(|member| seen.insert(member["id"].as_str().unwrap_or_default().to_owned()))
        .collect()
}

fn read_research(
    root: &Path,
    task_id: &str,
    dependencies: &[String],
    research: &std::collections::BTreeSet<&str>,
) -> Vec<Value> {
    let mut ids = Vec::new();
    if research.contains(task_id) {
        ids.push(task_id);
    }
    ids.extend(
        dependencies
            .iter()
            .filter(|dependency| research.contains(dependency.as_str()))
            .map(String::as_str),
    );
    let mut seen = std::collections::BTreeSet::new();
    ids.retain(|id| seen.insert(*id));
    let mut remaining = EVIDENCE_LIMIT;
    let mut evidence = Vec::new();
    for id in ids.into_iter().take(4) {
        let Some(text) = read_artifact(root, id) else {
            continue;
        };
        let limit = EVIDENCE_ITEM_LIMIT.min(remaining);
        if limit == 0 {
            break;
        }
        let clipped = if text.len() <= limit {
            text
        } else {
            let mut end = limit.saturating_sub('…'.len_utf8());
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            format!("{}…", &text[..end])
        };
        remaining = remaining.saturating_sub(clipped.len());
        evidence.push(json!({
            "id": id,
            "path": format!(".hypercoop/artifacts/{id}.md"),
            "text": clipped
        }));
    }
    evidence
}

fn read_artifact(root: &Path, task_id: &str) -> Option<String> {
    let relative = PathBuf::from(".hypercoop/artifacts").join(format!("{task_id}.md"));
    for directory in [root.join(".hypercoop"), root.join(".hypercoop/artifacts")] {
        let Ok(metadata) = std::fs::symlink_metadata(directory) else {
            return None;
        };
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return None;
        }
    }
    let path = root.join(&relative);
    let Ok(metadata) = std::fs::symlink_metadata(&path) else {
        return None;
    };
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || metadata.len() > EVIDENCE_LIMIT as u64
    {
        return None;
    }
    let Ok(canonical) = path.canonicalize() else {
        return None;
    };
    if !canonical.starts_with(root) {
        return None;
    }
    std::fs::read_to_string(canonical).ok()
}
