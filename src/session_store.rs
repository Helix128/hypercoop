use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::contracts::Hashes;
use crate::graph::{EdgeKind, GraphNode, TaskGraph};
use crate::specs::{self, Task, TaskClass};

const INVITATION_TTL: u64 = 24 * 60 * 60;
const MAX_SESSION_MEMBERS: usize = 64;
const MAX_REVOKED_MEMBERS: usize = 64;
const MAX_PLAN_TASKS: usize = 200;
const MAX_PLAN_HISTORY: usize = 50;
const MAX_SUMMARY_IDS: usize = 50;
const MAX_NOTE_CHARS: usize = 140;

#[derive(Debug)]
pub enum StoreError {
    Invalid(&'static str),
    Unauthorized,
    Forbidden,
    NotFound,
    Conflict(String),
    Unavailable,
    Internal,
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => f.write_str(message),
            Self::Unauthorized => f.write_str("invalid or expired credentials"),
            Self::Forbidden => f.write_str("operation is not permitted"),
            Self::NotFound => f.write_str("unknown task or member"),
            Self::Conflict(message) => f.write_str(message),
            Self::Unavailable => f.write_str("session store is busy; retry later"),
            Self::Internal => f.write_str("session store error"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
                Self::Unavailable
            }
            _ => Self::Internal,
        }
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(_: serde_json::Error) -> Self {
        Self::Internal
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SessionTask {
    pub id: String,
    pub description: String,
    pub completed: bool,
    pub dependencies: Vec<String>,
    pub acceptance: Vec<String>,
    pub files: Vec<String>,
    pub class: TaskClass,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtasks: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boost: Option<u8>,
}

impl From<Task> for SessionTask {
    fn from(task: Task) -> Self {
        Self {
            id: task.id,
            description: task.description,
            completed: task.completed,
            dependencies: task.dependencies,
            acceptance: task.acceptance,
            files: task.files,
            class: task.class,
            subtasks: task.subtasks,
            milestone: task.milestone,
            boost: task.boost,
        }
    }
}

impl From<SessionTask> for Task {
    fn from(task: SessionTask) -> Self {
        Self {
            id: task.id,
            description: task.description,
            completed: task.completed,
            dependencies: task.dependencies,
            acceptance: task.acceptance,
            files: task.files,
            class: task.class,
            subtasks: task.subtasks,
            milestone: task.milestone,
            boost: task.boost,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SessionPlan {
    pub repository: String,
    pub hashes: Hashes,
    pub tasks: Vec<SessionTask>,
    /// Text of the accepted `AC-XXX` criteria, for the dashboard task card.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub criteria: BTreeMap<String, String>,
}

impl SessionPlan {
    fn validate(&self) -> Result<(), StoreError> {
        if self.tasks.len() > MAX_PLAN_TASKS {
            return Err(StoreError::Invalid("plan has more than 200 tasks"));
        }
        if !valid_text(&self.repository, 512) {
            return Err(StoreError::Invalid("invalid repository identity"));
        }
        if [
            &self.hashes.prd,
            &self.hashes.architecture,
            &self.hashes.tasks,
        ]
        .into_iter()
        .any(|hash| !hex_value(hash, 64))
        {
            return Err(StoreError::Invalid("invalid contract hashes"));
        }

        let mut ids = HashSet::new();
        for task in &self.tasks {
            if !valid_text(&task.description, 4096) || !ids.insert(task.id.as_str()) {
                return Err(StoreError::Invalid("invalid or duplicate task"));
            }
            let checkbox = if task.completed { 'x' } else { ' ' };
            let dependencies = join_task_field(&task.dependencies);
            let acceptance = task.acceptance.join(", ");
            let files = join_task_field(&task.files);
            let mut row = format!(
                "- [{checkbox}] {}: {} | depends: {dependencies} | accepts: {acceptance} | files: {files} | class: {}",
                task.id, task.description, task.class
            );
            if let Some(milestone) = &task.milestone {
                row.push_str(&format!(" | milestone: {milestone}"));
            }
            if let Some(boost) = task.boost {
                row.push_str(&format!(" | boost: {boost}"));
            }
            if !task.subtasks.is_empty() {
                row.push_str(&format!(" | subtasks: {}", task.subtasks.join("; ")));
            }
            let parsed = specs::parse_task("session.tasks", 1, &row)
                .map_err(|_| StoreError::Invalid("invalid task"))?;
            if &SessionTask::from(parsed) != task || task.files.iter().any(|p| !valid_text(p, 4096))
            {
                return Err(StoreError::Invalid("invalid task"));
            }
        }
        if self.tasks.iter().any(|task| {
            task.dependencies
                .iter()
                .any(|dep| !ids.contains(dep.as_str()))
        }) {
            return Err(StoreError::Invalid("unknown task dependency"));
        }
        if self.criteria.len() > 500
            || self
                .criteria
                .iter()
                .any(|(id, text)| !valid_text(id, 16) || !valid_text(text, 4096))
        {
            return Err(StoreError::Invalid("invalid criteria"));
        }
        let tasks: Vec<Task> = self.tasks.iter().cloned().map(Task::from).collect();
        specs::compute_waves(&tasks)
            .map_err(|_| StoreError::Invalid("cyclic task dependencies"))?;
        if tasks.iter().filter(|task| task.completed).any(|task| {
            task.dependencies.iter().any(|dependency| {
                tasks
                    .iter()
                    .any(|dep| dep.id == *dependency && !dep.completed)
            })
        }) {
            return Err(StoreError::Invalid(
                "completed task has incomplete dependencies",
            ));
        }
        Ok(())
    }
}

fn join_task_field(values: &[String]) -> String {
    if values.is_empty() {
        "-".into()
    } else {
        values.join(", ")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionRole {
    Host,
    Participant,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SessionMember {
    pub id: String,
    pub owner: String,
    pub role: SessionRole,
}

#[derive(Deserialize, Serialize)]
pub struct Invitation {
    pub key: String,
    pub expires_at: u64,
}

#[derive(Deserialize, Serialize)]
pub struct Credentials {
    pub member_id: String,
    pub token: String,
    pub invitation: Option<Invitation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Reservation {
    pub id: String,
    pub task_id: String,
    pub member_id: String,
    pub owner: String,
    #[serde(default)]
    pub client: String,
    #[serde(default)]
    pub claimed_at: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SessionView {
    pub repository: String,
    pub hashes: Hashes,
    pub member_id: String,
    pub role: SessionRole,
    pub members: Vec<SessionMember>,
    pub ready: Vec<SessionTask>,
    pub reservations: Vec<Reservation>,
    pub completed: BTreeMap<String, Option<String>>,
}

/// One applied plan revision; id lists are capped at 50 entries each.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct PlanRevisionSummary {
    pub revision: u64,
    /// Unix seconds.
    pub time: u64,
    /// Id of the member who pushed the revision; the JSON name stays `host`
    /// for old state and the dashboard.
    #[serde(alias = "member")]
    pub host: String,
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlanWarnings {
    pub critical_path_before: usize,
    pub critical_path_after: usize,
    pub tasks_without_files: Vec<String>,
}

/// Result of validating a candidate plan against a live session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlanDiff {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
    pub released: Vec<String>,
    pub warnings: PlanWarnings,
}

#[derive(Debug, Clone, Serialize)]
pub struct DashboardView {
    pub name: String,
    pub repository: String,
    pub version: u64,
    pub member_id: String,
    pub role: SessionRole,
    pub tasks: Vec<DashboardTask>,
    /// Typed edges from the `hypercoop graph` model: `depends`, `files` and `ac`.
    pub edges: Vec<DashboardEdge>,
    pub lanes: Vec<DashboardLane>,
    pub members: Vec<DashboardMember>,
    pub revoked: Vec<SessionMember>,
    pub plan_revision: u64,
    pub plan_history: Vec<PlanRevisionSummary>,
    pub member_limit: usize,
    pub member_limit_max: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct DashboardTask {
    pub id: String,
    pub description: String,
    pub class: TaskClass,
    pub dependencies: Vec<String>,
    pub acceptance: Vec<String>,
    pub files: Vec<String>,
    /// One of `blocked`, `ready`, `claimed` or `integrated`.
    pub status: &'static str,
    pub holder: Option<String>,
    pub owner: Option<String>,
    pub client: Option<String>,
    pub claimed_at: Option<u64>,
    pub commit: Option<String>,
    pub integrated_at: Option<u64>,
    pub integrated_by: Option<String>,
    /// Latest plan revision that added or changed this task, if any.
    pub changed_in_revision: Option<u64>,
    pub subtasks: Vec<String>,
    pub progress_percent: Option<u8>,
    /// One of `integrated`, `subtasks` or `reported`; `None` when there is no percent.
    pub progress_kind: Option<&'static str>,
    pub progress_note: Option<String>,
    pub subtasks_done: Vec<u32>,
    pub progress_updated_at: Option<u64>,
    /// Accepted criteria with their PRD text (`text` is `null` when the plan lacks it).
    pub criteria: Vec<DashboardCriterion>,
    pub milestone: Option<String>,
    pub boost: Option<u8>,
    /// Graph lane label: the milestone, else the class.
    pub lane: String,
    /// `milestone` or `class`.
    pub lane_kind: &'static str,
    pub wave: usize,
    /// `null` means not tracked: sessions do not record QA reviews.
    pub qa_attempts: Option<u32>,
    /// `null` means not tracked: sessions do not record escalation.
    pub escalated: Option<bool>,
    /// `null` means not tracked: sessions do not record usage cost.
    pub usage_cost: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DashboardCriterion {
    pub id: String,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DashboardEdge {
    pub from: String,
    pub to: String,
    /// `depends`, `files` or `ac`.
    pub kind: &'static str,
    /// Shared files or AC ids; `null` for `depends`.
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DashboardLane {
    pub kind: String,
    pub label: String,
    pub first_wave: usize,
    pub tasks: Vec<String>,
}

/// Self-reported progress of a claimed task; cleared when the claim ends or the subtasks change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Progress {
    #[serde(default)]
    pub subtasks_done: Vec<u32>,
    #[serde(default)]
    pub percent: Option<u8>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DashboardMember {
    pub id: String,
    pub owner: String,
    pub role: SessionRole,
    pub claims: Vec<String>,
    pub integrated: Vec<String>,
}

#[derive(Deserialize, Serialize)]
struct MemberRecord {
    member: SessionMember,
    token_hash: [u8; 32],
}

#[derive(Deserialize, Serialize)]
struct Session {
    plan: SessionPlan,
    invitation_hash: [u8; 32],
    invitation_expires_at: u64,
    members: Vec<MemberRecord>,
    reservations: BTreeMap<String, Reservation>,
    completed: BTreeMap<String, Option<String>>,
    #[serde(default)]
    version: u64,
    #[serde(default)]
    completed_by: BTreeMap<String, String>,
    #[serde(default)]
    integrated_at: BTreeMap<String, u64>,
    #[serde(default)]
    revoked: Vec<SessionMember>,
    #[serde(default = "first_revision")]
    plan_revision: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    plan_history: Vec<PlanRevisionSummary>,
    // Kept apart from plan_history so the answer survives history truncation.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    task_revisions: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    progress: BTreeMap<String, Progress>,
    #[serde(default)]
    last_activity_at: u64,
    #[serde(default = "legacy_member_limit")]
    member_limit: usize,
}

fn legacy_member_limit() -> usize {
    MAX_SESSION_MEMBERS
}

/// What the admin overview shows per session: names and counts only, never secrets or text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdminSession {
    pub name: String,
    pub repository: String,
    pub members: usize,
    pub tasks_total: usize,
    pub tasks_integrated: usize,
    pub plan_revision: u64,
    pub version: u64,
    /// `None` when unknown (state older than activity tracking and nothing to derive it from).
    pub last_activity_at: Option<u64>,
    /// One of `active`, `idle` or `dormant`.
    pub status: &'static str,
    pub state_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdminOverview {
    pub sessions: Vec<AdminSession>,
    pub session_count: usize,
    pub database_bytes: u64,
}

fn first_revision() -> u64 {
    1
}

impl Session {
    /// Recorded activity, or for older state the latest claim or integration; 0 is unknown.
    fn activity(&self) -> u64 {
        if self.last_activity_at > 0 {
            return self.last_activity_at;
        }
        let claimed = self.reservations.values().map(|r| r.claimed_at);
        let integrated = self.integrated_at.values().copied();
        claimed.chain(integrated).max().unwrap_or(0)
    }

    fn issue_member(&mut self, owner: &str, role: SessionRole) -> Result<Credentials, StoreError> {
        if self.members.len() >= self.member_limit {
            return Err(StoreError::Conflict("session member limit reached".into()));
        }
        let credentials = Credentials {
            member_id: random_hex::<16>()?,
            token: random_hex::<32>()?,
            invitation: None,
        };
        self.members.push(MemberRecord {
            member: SessionMember {
                id: credentials.member_id.clone(),
                owner: owner.into(),
                role,
            },
            token_hash: digest(&credentials.token),
        });
        Ok(credentials)
    }

    fn rotate_invitation(&mut self) -> Result<Invitation, StoreError> {
        let invitation = Invitation {
            key: random_hex::<32>()?,
            expires_at: now()? + INVITATION_TTL,
        };
        self.invitation_hash = digest(&invitation.key);
        self.invitation_expires_at = invitation.expires_at;
        Ok(invitation)
    }

    fn member(&self, token: &str) -> Result<&SessionMember, StoreError> {
        if !hex_value(token, 64) {
            return Err(StoreError::Unauthorized);
        }
        let hash = digest(token);
        self.members
            .iter()
            .find(|record| record.token_hash == hash)
            .map(|record| &record.member)
            .ok_or(StoreError::Unauthorized)
    }

    fn tasks(&self) -> Vec<Task> {
        self.plan
            .tasks
            .iter()
            .cloned()
            .map(|task| {
                let mut task = Task::from(task);
                task.completed = self.completed.contains_key(&task.id);
                task
            })
            .collect()
    }

    fn active_ids(&self) -> HashSet<&str> {
        self.reservations.keys().map(String::as_str).collect()
    }

    fn overlapping_task<'a>(&self, task: &Task, tasks: &'a [Task]) -> Option<&'a Task> {
        tasks.iter().find(|other| {
            self.reservations.contains_key(&other.id)
                && specs::tasks_conflict_for_class(task, other)
        })
    }
}

#[derive(Clone)]
pub struct SessionStore {
    path: PathBuf,
}

impl SessionStore {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        // SQLite derives journal permissions from the database file.
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)
            {
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(StoreError::Internal),
            }
        }
        let store = Self { path: path.into() };
        // shortcut: one JSON row per session, normalize if session snapshots outgrow whole-row updates.
        store.connect()?.execute_batch(
            "CREATE TABLE IF NOT EXISTS sessions (name TEXT PRIMARY KEY, state TEXT NOT NULL);",
        )?;
        Ok(store)
    }

    fn connect(&self) -> Result<Connection, StoreError> {
        let connection = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        connection.busy_timeout(Duration::from_secs(5))?;
        Ok(connection)
    }

    /// The HTTP boundary authenticates the server administrator before calling this method.
    pub fn create(
        &self,
        name: &str,
        owner: &str,
        plan: SessionPlan,
    ) -> Result<Credentials, StoreError> {
        if name.is_empty()
            || name.len() > 48
            || name.split('-').any(|part| {
                part.is_empty()
                    || !part
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            })
        {
            return Err(StoreError::Invalid(
                "use a lowercase name with letters, digits or hyphens",
            ));
        }
        validate_owner(owner)?;
        plan.validate()?;
        let completed = plan
            .tasks
            .iter()
            .filter(|task| task.completed)
            .map(|task| (task.id.clone(), None))
            .collect();
        let mut session = Session {
            plan,
            invitation_hash: [0; 32],
            invitation_expires_at: 0,
            members: Vec::new(),
            reservations: BTreeMap::new(),
            completed,
            version: 0,
            completed_by: BTreeMap::new(),
            integrated_at: BTreeMap::new(),
            revoked: Vec::new(),
            plan_revision: 1,
            plan_history: Vec::new(),
            task_revisions: BTreeMap::new(),
            progress: BTreeMap::new(),
            last_activity_at: now()?,
            member_limit: 5,
        };
        let mut credentials = session.issue_member(owner, SessionRole::Host)?;
        credentials.invitation = Some(session.rotate_invitation()?);
        let inserted = self.connect()?.execute(
            "INSERT INTO sessions (name, state) VALUES (?1, ?2) ON CONFLICT(name) DO NOTHING",
            params![name, serde_json::to_string(&session)?],
        )?;
        if inserted == 0 {
            return Err(StoreError::Conflict(
                "session name is already in use".into(),
            ));
        }
        Ok(credentials)
    }

    pub fn join(
        &self,
        name: &str,
        invitation: &str,
        owner: &str,
        repository: &str,
        hashes: &Hashes,
    ) -> Result<Credentials, StoreError> {
        validate_owner(owner)?;
        self.update(name, |session| {
            if !hex_value(invitation, 64)
                || digest(invitation) != session.invitation_hash
                || now()? >= session.invitation_expires_at
            {
                return Err(StoreError::Unauthorized);
            }
            if repository != session.plan.repository || *hashes != session.plan.hashes {
                return Err(StoreError::Conflict(
                    "repository or contract version differs".into(),
                ));
            }
            session.issue_member(owner, SessionRole::Participant)
        })
    }

    pub fn view(&self, name: &str, token: &str) -> Result<SessionView, StoreError> {
        let session = load(&self.connect()?, name)?;
        let member = session.member(token)?;
        let tasks = session.tasks();
        let ready = specs::ready_tasks(&tasks, &session.active_ids())
            .into_iter()
            .filter(|task| session.overlapping_task(task, &tasks).is_none())
            .map(|task| SessionTask::from(task.clone()))
            .collect();
        Ok(SessionView {
            repository: session.plan.repository.clone(),
            hashes: session.plan.hashes.clone(),
            member_id: member.id.clone(),
            role: member.role,
            members: session
                .members
                .into_iter()
                .map(|record| record.member)
                .collect(),
            ready,
            reservations: session.reservations.into_values().collect(),
            completed: session.completed,
        })
    }

    pub fn dashboard(&self, name: &str, token: &str) -> Result<DashboardView, StoreError> {
        let session = load(&self.connect()?, name)?;
        let viewer = session.member(token)?;
        let graph_tasks: Vec<Task> = session.plan.tasks.iter().cloned().map(Task::from).collect();
        let graph = TaskGraph::build(&graph_tasks, &BTreeMap::new()).ok();
        let nodes: BTreeMap<&str, &GraphNode> = graph
            .iter()
            .flat_map(|g| g.nodes.iter())
            .map(|node| (node.id.as_str(), node))
            .collect();
        let edges = graph
            .iter()
            .flat_map(|g| g.edges.iter())
            .filter_map(|edge| {
                let kind = match edge.kind {
                    EdgeKind::Depends => "depends",
                    EdgeKind::Files => "files",
                    EdgeKind::Ac => "ac",
                    EdgeKind::State => return None,
                };
                Some(DashboardEdge {
                    from: edge.from.clone(),
                    to: edge.to.clone(),
                    kind,
                    label: edge.label.clone(),
                })
            })
            .collect();
        let lanes = graph
            .iter()
            .flat_map(|g| g.lanes.iter())
            .map(|lane| DashboardLane {
                kind: lane.kind.clone(),
                label: lane.label.clone(),
                first_wave: lane.first_wave,
                tasks: lane.nodes.clone(),
            })
            .collect();
        let tasks = session
            .plan
            .tasks
            .iter()
            .map(|task| {
                let reservation = session.reservations.get(&task.id);
                let status = if session.completed.contains_key(&task.id) {
                    "integrated"
                } else if reservation.is_some() {
                    "claimed"
                } else if task
                    .dependencies
                    .iter()
                    .all(|dep| session.completed.contains_key(dep))
                {
                    "ready"
                } else {
                    "blocked"
                };
                let entry = session.progress.get(&task.id);
                let total = task.subtasks.len();
                let (progress_percent, progress_kind) = if status == "integrated" {
                    (Some(100), Some("integrated"))
                } else if let (true, Some(entry)) = (total > 0, entry) {
                    (
                        Some((entry.subtasks_done.len() * 100 / total) as u8),
                        Some("subtasks"),
                    )
                } else if let Some(percent) = entry.and_then(|e| e.percent).filter(|_| total == 0) {
                    (Some(percent), Some("reported"))
                } else {
                    (None, None)
                };
                DashboardTask {
                    id: task.id.clone(),
                    description: task.description.clone(),
                    class: task.class,
                    dependencies: task.dependencies.clone(),
                    acceptance: task.acceptance.clone(),
                    files: task.files.clone(),
                    status,
                    holder: reservation.map(|r| r.member_id.clone()),
                    owner: reservation.map(|r| r.owner.clone()),
                    client: reservation.map(|r| {
                        if r.client.is_empty() {
                            "unknown".into()
                        } else {
                            r.client.clone()
                        }
                    }),
                    claimed_at: reservation.map(|r| r.claimed_at),
                    commit: session.completed.get(&task.id).cloned().flatten(),
                    integrated_at: session.integrated_at.get(&task.id).copied(),
                    integrated_by: session.completed_by.get(&task.id).cloned(),
                    changed_in_revision: session.task_revisions.get(&task.id).copied(),
                    subtasks: task.subtasks.clone(),
                    progress_percent,
                    progress_kind,
                    progress_note: entry.and_then(|e| e.note.clone()),
                    subtasks_done: entry.map(|e| e.subtasks_done.clone()).unwrap_or_default(),
                    progress_updated_at: entry.map(|e| e.updated_at),
                    criteria: task
                        .acceptance
                        .iter()
                        .map(|id| DashboardCriterion {
                            id: id.clone(),
                            text: session.plan.criteria.get(id).cloned(),
                        })
                        .collect(),
                    milestone: task.milestone.clone(),
                    boost: task.boost,
                    lane: task
                        .milestone
                        .clone()
                        .unwrap_or_else(|| task.class.as_str().to_owned()),
                    lane_kind: if task.milestone.is_some() {
                        "milestone"
                    } else {
                        "class"
                    },
                    wave: nodes.get(task.id.as_str()).map_or(0, |n| n.wave),
                    qa_attempts: None,
                    escalated: None,
                    usage_cost: None,
                }
            })
            .collect();
        let members = session
            .members
            .iter()
            .map(|record| {
                let member = &record.member;
                DashboardMember {
                    id: member.id.clone(),
                    owner: member.owner.clone(),
                    role: member.role,
                    claims: session
                        .reservations
                        .values()
                        .filter(|r| r.member_id == member.id)
                        .map(|r| r.task_id.clone())
                        .collect(),
                    integrated: session
                        .completed_by
                        .iter()
                        .filter(|(_, by)| **by == member.id)
                        .map(|(task, _)| task.clone())
                        .collect(),
                }
            })
            .collect();
        Ok(DashboardView {
            name: name.into(),
            repository: session.plan.repository.clone(),
            version: session.version,
            member_id: viewer.id.clone(),
            role: viewer.role,
            tasks,
            edges,
            lanes,
            members,
            revoked: session.revoked.clone(),
            plan_revision: session.plan_revision,
            plan_history: session.plan_history.clone(),
            member_limit: session.member_limit,
            member_limit_max: MAX_SESSION_MEMBERS,
        })
    }

    pub fn set_member_limit(
        &self,
        name: &str,
        token: &str,
        limit: usize,
    ) -> Result<(), StoreError> {
        self.update(name, |session| {
            require_host(session, token)?;
            if limit < session.members.len() || limit > MAX_SESSION_MEMBERS {
                return Err(StoreError::Invalid(
                    "member limit must be between current membership and 64",
                ));
            }
            session.member_limit = limit;
            Ok(())
        })
    }

    /// Previews a plan revision. Any active member; `release_claims` is host only.
    /// Never writes and never bumps the version.
    pub fn check_plan(
        &self,
        name: &str,
        token: &str,
        candidate: &SessionPlan,
        release_claims: bool,
    ) -> Result<PlanDiff, StoreError> {
        let session = load(&self.connect()?, name)?;
        require_plan_member(&session, token, release_claims)?;
        plan_diff(&session, candidate, release_claims).map(|(diff, _)| diff)
    }

    /// Applies a plan revision in one transaction, or changes nothing.
    pub fn revise_plan(
        &self,
        name: &str,
        token: &str,
        candidate: &SessionPlan,
        release_claims: bool,
        base_revision: u64,
    ) -> Result<PlanDiff, StoreError> {
        self.update(name, |session| {
            let host = require_plan_member(session, token, release_claims)?
                .id
                .clone();
            if base_revision != session.plan_revision {
                return Err(StoreError::Conflict(format!(
                    "plan changed; live plan revision is {}",
                    session.plan_revision
                )));
            }
            let (diff, plan) = plan_diff(session, candidate, release_claims)?;
            let old_subtasks: BTreeMap<String, Vec<String>> = session
                .plan
                .tasks
                .iter()
                .map(|t| (t.id.clone(), t.subtasks.clone()))
                .collect();
            session.plan = plan;
            for id in &diff.released {
                session.reservations.remove(id);
            }
            // Keep progress only for live claims whose subtasks are unchanged.
            session.progress.retain(|id, _| {
                session.reservations.contains_key(id)
                    && session
                        .plan
                        .tasks
                        .iter()
                        .any(|t| t.id == *id && old_subtasks.get(id) == Some(&t.subtasks))
            });
            session.plan_revision += 1;
            let revision = session.plan_revision;
            for id in &diff.removed {
                session.task_revisions.remove(id);
            }
            for id in diff.added.iter().chain(&diff.changed) {
                session.task_revisions.insert(id.clone(), revision);
            }
            let cap = |ids: &[String]| ids.iter().take(MAX_SUMMARY_IDS).cloned().collect();
            session.plan_history.push(PlanRevisionSummary {
                revision,
                time: now()?,
                host,
                added: cap(&diff.added),
                changed: cap(&diff.changed),
                removed: cap(&diff.removed),
            });
            if session.plan_history.len() > MAX_PLAN_HISTORY {
                session.plan_history.remove(0);
            }
            Ok(diff)
        })
    }

    pub fn version(&self, name: &str) -> Result<u64, StoreError> {
        Ok(load(&self.connect()?, name)?.version)
    }

    pub fn claim(
        &self,
        name: &str,
        token: &str,
        task_id: &str,
        client: Option<&str>,
    ) -> Result<Reservation, StoreError> {
        let client = client.unwrap_or("unknown");
        if client.is_empty()
            || client.len() > 32
            || !client
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
        {
            return Err(StoreError::Invalid("invalid client name"));
        }
        self.update(name, |session| {
            let member = session.member(token)?;
            if let Some(reservation) = session.reservations.get(task_id) {
                return if reservation.member_id == member.id {
                    Ok(reservation.clone())
                } else {
                    Err(StoreError::Conflict(format!(
                        "task {task_id} is claimed by {}",
                        reservation.owner
                    )))
                };
            }
            let tasks = session.tasks();
            let task = find_task(&tasks, task_id)?;
            if !specs::ready_tasks(&tasks, &session.active_ids()).contains(&task) {
                return Err(StoreError::Conflict("task is not ready".into()));
            }
            if let Some(other) = session.overlapping_task(task, &tasks) {
                return Err(StoreError::Conflict(format!(
                    "task overlaps with {}",
                    other.id
                )));
            }
            let reservation = Reservation {
                id: random_hex::<16>()?,
                task_id: task_id.into(),
                member_id: member.id.clone(),
                owner: member.owner.clone(),
                client: client.into(),
                claimed_at: now()?,
            };
            session
                .reservations
                .insert(task_id.into(), reservation.clone());
            Ok(reservation)
        })
    }

    pub fn release(
        &self,
        name: &str,
        token: &str,
        task_id: &str,
        reservation_id: &str,
    ) -> Result<(), StoreError> {
        self.update(name, |session| {
            let member = session.member(token)?;
            let reservation = session
                .reservations
                .get(task_id)
                .ok_or(StoreError::NotFound)?;
            if member.role != SessionRole::Host && reservation.member_id != member.id {
                return Err(StoreError::Forbidden);
            }
            if reservation.id != reservation_id {
                return Err(StoreError::Conflict("reservation has changed".into()));
            }
            session.reservations.remove(task_id);
            session.progress.remove(task_id);
            Ok(())
        })
    }

    /// Releases the reservation visible at the supplied dashboard version atomically.
    pub fn dashboard_release(
        &self,
        name: &str,
        token: &str,
        task_id: &str,
        version: u64,
    ) -> Result<(), StoreError> {
        self.update(name, |session| {
            require_host(session, token)?;
            if session.version != version {
                return Err(StoreError::Conflict("dashboard state has changed".into()));
            }
            if !session.reservations.contains_key(task_id) {
                return Err(StoreError::Conflict("task is no longer claimed".into()));
            }
            session.reservations.remove(task_id);
            session.progress.remove(task_id);
            Ok(())
        })
    }

    /// Records self-reported progress. Only the current holder, with the live claim ID.
    #[allow(clippy::too_many_arguments)] // flat signature mirrors the progress API fields
    pub fn report_progress(
        &self,
        name: &str,
        token: &str,
        task_id: &str,
        reservation_id: &str,
        subtasks_done: Option<Vec<u32>>,
        percent: Option<u8>,
        note: Option<String>,
    ) -> Result<(), StoreError> {
        self.update(name, |session| {
            let member = session.member(token)?;
            let reservation = session
                .reservations
                .get(task_id)
                .ok_or(StoreError::NotFound)?;
            if reservation.member_id != member.id {
                return Err(StoreError::Forbidden);
            }
            if reservation.id != reservation_id {
                return Err(StoreError::Conflict("reservation has changed".into()));
            }
            if subtasks_done.is_none() && percent.is_none() && note.is_none() {
                return Err(StoreError::Invalid("nothing to report"));
            }
            let total = session
                .plan
                .tasks
                .iter()
                .find(|t| t.id == task_id)
                .ok_or(StoreError::NotFound)?
                .subtasks
                .len();
            let done = match subtasks_done {
                Some(mut done) => {
                    if total == 0 {
                        return Err(StoreError::Invalid("task has no subtasks"));
                    }
                    if done.iter().any(|&i| i as usize >= total) {
                        return Err(StoreError::Invalid("subtask index out of range"));
                    }
                    done.sort_unstable();
                    done.dedup();
                    Some(done)
                }
                None => None,
            };
            if let Some(percent) = percent {
                if total > 0 {
                    return Err(StoreError::Invalid("percent is not allowed with subtasks"));
                }
                if percent > 100 {
                    return Err(StoreError::Invalid("percent must be between 0 and 100"));
                }
            }
            let note = match note {
                Some(raw) => {
                    if raw.chars().any(char::is_control) {
                        return Err(StoreError::Invalid("invalid note"));
                    }
                    let trimmed = raw.trim();
                    if trimmed.chars().count() > MAX_NOTE_CHARS {
                        return Err(StoreError::Invalid("note is too long"));
                    }
                    Some(trimmed.to_string())
                }
                None => None,
            };
            let updated_at = now()?;
            let entry = session.progress.entry(task_id.into()).or_default();
            if let Some(done) = done {
                entry.subtasks_done = done;
            }
            if percent.is_some() {
                entry.percent = percent;
            }
            if let Some(note) = note {
                entry.note = Some(note).filter(|n| !n.is_empty());
            }
            entry.updated_at = updated_at;
            Ok(())
        })
    }

    pub fn complete(
        &self,
        name: &str,
        token: &str,
        task_id: &str,
        commit: &str,
    ) -> Result<(), StoreError> {
        self.update(name, |session| {
            let host_id = require_host(session, token)?.id.clone();
            if !hex_value(commit, 40) && !hex_value(commit, 64) {
                return Err(StoreError::Invalid("expected a full Git commit hash"));
            }
            if let Some(existing) = session.completed.get(task_id) {
                return if existing.as_deref() == Some(commit) {
                    Ok(())
                } else {
                    Err(StoreError::Conflict("task was already completed".into()))
                };
            }
            let tasks = session.tasks();
            let task = find_task(&tasks, task_id)?;
            if task
                .dependencies
                .iter()
                .any(|dep| !session.completed.contains_key(dep))
            {
                return Err(StoreError::Conflict(
                    "task has incomplete dependencies".into(),
                ));
            }
            session
                .completed
                .insert(task_id.into(), Some(commit.into()));
            let integrated_by = session
                .reservations
                .remove(task_id)
                .map_or(host_id, |reservation| reservation.member_id);
            session.progress.remove(task_id);
            session.completed_by.insert(task_id.into(), integrated_by);
            session.integrated_at.insert(task_id.into(), now()?);
            Ok(())
        })
    }

    pub fn rotate_invitation(&self, name: &str, token: &str) -> Result<Invitation, StoreError> {
        self.update(name, |session| {
            require_host(session, token)?;
            session.rotate_invitation()
        })
    }

    pub fn revoke(&self, name: &str, token: &str, member_id: &str) -> Result<(), StoreError> {
        self.update(name, |session| {
            let host = require_host(session, token)?;
            if host.id == member_id {
                return Err(StoreError::Forbidden);
            }
            let index = session
                .members
                .iter()
                .position(|record| record.member.id == member_id)
                .ok_or(StoreError::NotFound)?;
            let record = session.members.remove(index);
            session.revoked.push(record.member);
            if session.revoked.len() > MAX_REVOKED_MEMBERS {
                session.revoked.remove(0);
            }
            session
                .reservations
                .retain(|_, reservation| reservation.member_id != member_id);
            session
                .progress
                .retain(|id, _| session.reservations.contains_key(id));
            Ok(())
        })
    }

    fn update<T>(
        &self,
        name: &str,
        operation: impl FnOnce(&mut Session) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut session = load(&transaction, name)?;
        let result = operation(&mut session)?;
        session.version += 1;
        session.last_activity_at = now()?;
        transaction.execute(
            "UPDATE sessions SET state = ?2 WHERE name = ?1",
            params![name, serde_json::to_string(&session)?],
        )?;
        transaction.commit()?;
        Ok(result)
    }

    /// Names and counts for the admin overview. The server authorizes the caller.
    pub fn list_sessions(&self) -> Result<AdminOverview, StoreError> {
        self.list_sessions_at(now()?)
    }

    /// Same as `list_sessions` with an explicit clock, in seconds since the epoch.
    pub fn list_sessions_at(&self, now: u64) -> Result<AdminOverview, StoreError> {
        let connection = self.connect()?;
        let mut statement =
            connection.prepare("SELECT name, state, length(CAST(state AS BLOB)) FROM sessions")?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        let mut sessions = Vec::new();
        for row in rows {
            let (name, state, bytes) = row?;
            let session: Session = serde_json::from_str(&state)?;
            let activity = session.activity();
            let age = now.saturating_sub(activity);
            let status = match activity {
                0 => "dormant",
                _ if age <= 24 * 60 * 60 => "active",
                _ if age <= 7 * 24 * 60 * 60 => "idle",
                _ => "dormant",
            };
            sessions.push(AdminSession {
                name,
                repository: session.plan.repository.clone(),
                members: session.members.len(),
                tasks_total: session.plan.tasks.len(),
                tasks_integrated: session
                    .plan
                    .tasks
                    .iter()
                    .filter(|task| session.completed.contains_key(&task.id))
                    .count(),
                plan_revision: session.plan_revision,
                version: session.version,
                last_activity_at: (activity > 0).then_some(activity),
                status,
                state_bytes: bytes.max(0) as u64,
            });
        }
        sessions.sort_by(|a, b| {
            b.last_activity_at
                .cmp(&a.last_activity_at)
                .then_with(|| a.name.cmp(&b.name))
        });
        let database_bytes = ["", "-wal", "-shm", "-journal"]
            .iter()
            .map(|suffix| {
                let mut path = self.path.clone().into_os_string();
                path.push(suffix);
                std::fs::metadata(path).map_or(0, |meta| meta.len())
            })
            .sum();
        Ok(AdminOverview {
            session_count: sessions.len(),
            sessions,
            database_bytes,
        })
    }

    /// Removes the session row and with it every member and credential. The server authorizes.
    pub fn delete_session(&self, name: &str) -> Result<(), StoreError> {
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let deleted = transaction.execute("DELETE FROM sessions WHERE name = ?1", [name])?;
        if deleted == 0 {
            return Err(StoreError::NotFound);
        }
        transaction.commit()?;
        Ok(())
    }
}

fn id_list<'a>(ids: impl IntoIterator<Item = &'a str>) -> String {
    ids.into_iter().collect::<Vec<_>>().join(", ")
}

/// Pure validation of a candidate plan against the live session (AC-023).
/// Returns the diff and the normalized plan to store: persisted `completed`
/// marks follow the server's integration state, not the candidate.
fn plan_diff(
    live: &Session,
    candidate: &SessionPlan,
    release_claims: bool,
) -> Result<(PlanDiff, SessionPlan), StoreError> {
    if candidate.repository != live.plan.repository {
        return Err(StoreError::Invalid("repository differs from the session"));
    }
    // Only validated IDs may appear in error messages.
    if candidate
        .tasks
        .iter()
        .any(|task| !specs::numbered_id(&task.id, "T"))
    {
        return Err(StoreError::Invalid("invalid task"));
    }
    let mut normalized = candidate.clone();
    let mut unintegrated = Vec::new();
    for task in &mut normalized.tasks {
        let integrated = live.completed.contains_key(&task.id);
        if task.completed && !integrated {
            unintegrated.push(task.id.as_str());
        }
        task.completed = integrated;
    }
    if !unintegrated.is_empty() {
        return Err(StoreError::Conflict(format!(
            "tasks marked completed are not integrated on the server: {}",
            id_list(unintegrated)
        )));
    }

    let live_tasks: Vec<SessionTask> = live.tasks().into_iter().map(SessionTask::from).collect();
    let live_by_id: BTreeMap<&str, &SessionTask> =
        live_tasks.iter().map(|t| (t.id.as_str(), t)).collect();
    let cand_ids: HashSet<&str> = normalized.tasks.iter().map(|t| t.id.as_str()).collect();
    let removed: Vec<String> = live_tasks
        .iter()
        .filter(|t| !cand_ids.contains(t.id.as_str()))
        .map(|t| t.id.clone())
        .collect();
    let integrated_removed: Vec<&str> = removed
        .iter()
        .filter(|id| live.completed.contains_key(*id))
        .map(String::as_str)
        .collect();
    if !integrated_removed.is_empty() {
        return Err(StoreError::Conflict(format!(
            "integrated tasks cannot be removed: {}",
            id_list(integrated_removed)
        )));
    }
    let mut dependents: Vec<&str> = normalized
        .tasks
        .iter()
        .filter(|t| t.dependencies.iter().any(|d| removed.contains(d)))
        .map(|t| t.id.as_str())
        .collect();
    dependents.dedup();
    if !dependents.is_empty() {
        return Err(StoreError::Conflict(format!(
            "cannot remove {}; dependents: {}",
            id_list(removed.iter().map(String::as_str)),
            id_list(dependents)
        )));
    }

    let frozen: Vec<&str> = normalized
        .tasks
        .iter()
        .filter(|t| live_by_id.get(t.id.as_str()).is_some_and(|old| *old != *t))
        .filter(|t| live.completed.contains_key(&t.id))
        .map(|t| t.id.as_str())
        .collect();
    if !frozen.is_empty() {
        return Err(StoreError::Conflict(format!(
            "integrated tasks cannot be changed: {}",
            id_list(frozen)
        )));
    }

    normalized.validate()?;

    let mut added = Vec::new();
    let mut changed = Vec::new();
    let mut scope_changed: Vec<&SessionTask> = Vec::new();
    for task in &normalized.tasks {
        match live_by_id.get(task.id.as_str()) {
            None => {
                added.push(task.id.clone());
                scope_changed.push(task);
            }
            Some(old) if *old != task => {
                changed.push(task.id.clone());
                if old.files != task.files {
                    scope_changed.push(task);
                }
            }
            Some(_) => {}
        }
    }
    if added.is_empty()
        && changed.is_empty()
        && removed.is_empty()
        && normalized.tasks == live_tasks
        && normalized.hashes == live.plan.hashes
    {
        return Err(StoreError::Conflict(
            "candidate plan is identical to the live plan".into(),
        ));
    }

    let mut released: Vec<String> = removed
        .iter()
        .filter(|id| live.reservations.contains_key(*id))
        .cloned()
        .collect();
    for task in &normalized.tasks {
        let (Some(old), true) = (
            live_by_id.get(task.id.as_str()),
            live.reservations.contains_key(&task.id),
        ) else {
            continue;
        };
        if old.dependencies != task.dependencies
            || old.files != task.files
            || old.class != task.class
            || old.acceptance != task.acceptance
        {
            released.push(task.id.clone());
        }
    }
    if !released.is_empty() && !release_claims {
        return Err(StoreError::Conflict(format!(
            "claimed tasks need release_claims: {}",
            id_list(released.iter().map(String::as_str))
        )));
    }

    let overlapping: Vec<&str> = scope_changed
        .iter()
        .filter(|task| {
            live.reservations.keys().any(|held| {
                !released.contains(held)
                    && *held != task.id
                    && live_by_id.get(held.as_str()).is_some_and(|other| {
                        task.class != TaskClass::Research
                            && other.class != TaskClass::Research
                            && specs::files_overlap(&task.files, &other.files)
                    })
            })
        })
        .map(|task| task.id.as_str())
        .collect();
    if !overlapping.is_empty() {
        return Err(StoreError::Conflict(format!(
            "file scopes overlap active claims: {}",
            id_list(overlapping)
        )));
    }

    let path = |tasks: Vec<Task>| specs::critical_path_len(&tasks).unwrap_or(0);
    let warnings = PlanWarnings {
        critical_path_before: path(live.tasks()),
        critical_path_after: path(normalized.tasks.iter().cloned().map(Task::from).collect()),
        tasks_without_files: normalized
            .tasks
            .iter()
            .filter(|t| added.contains(&t.id) && t.files.is_empty())
            .map(|t| t.id.clone())
            .collect(),
    };
    Ok((
        PlanDiff {
            added,
            changed,
            removed,
            released,
            warnings,
        },
        normalized,
    ))
}

fn load(connection: &Connection, name: &str) -> Result<Session, StoreError> {
    let state: String = connection
        .query_row(
            "SELECT state FROM sessions WHERE name = ?1",
            [name],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(StoreError::Unauthorized)?;
    Ok(serde_json::from_str(&state)?)
}

fn require_host<'a>(session: &'a Session, token: &str) -> Result<&'a SessionMember, StoreError> {
    let member = session.member(token)?;
    if member.role == SessionRole::Host {
        Ok(member)
    } else {
        Err(StoreError::Forbidden)
    }
}

/// Any active member may revise the plan; only the host may release claims.
fn require_plan_member<'a>(
    session: &'a Session,
    token: &str,
    release_claims: bool,
) -> Result<&'a SessionMember, StoreError> {
    let member = session.member(token)?;
    if release_claims && member.role != SessionRole::Host {
        return Err(StoreError::Invalid(
            "only the host can release claims with a plan revision",
        ));
    }
    Ok(member)
}

fn find_task<'a>(tasks: &'a [Task], id: &str) -> Result<&'a Task, StoreError> {
    tasks
        .iter()
        .find(|task| task.id == id)
        .ok_or(StoreError::NotFound)
}

fn validate_owner(owner: &str) -> Result<(), StoreError> {
    if valid_text(owner, 64) {
        Ok(())
    } else {
        Err(StoreError::Invalid("invalid member name"))
    }
}

fn valid_text(value: &str, maximum: usize) -> bool {
    !value.is_empty()
        && value.len() <= maximum
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

fn now() -> Result<u64, StoreError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_secs())
        .map_err(|_| StoreError::Internal)
}

fn hex_value(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn digest(secret: &str) -> [u8; 32] {
    Sha256::digest(secret.as_bytes()).into()
}

fn random_hex<const N: usize>() -> Result<String, StoreError> {
    let mut random = [0_u8; N];
    getrandom::fill(&mut random).map_err(|_| StoreError::Internal)?;
    use std::fmt::Write;
    let mut output = String::with_capacity(N * 2);
    for byte in random {
        write!(&mut output, "{byte:02x}").map_err(|_| StoreError::Internal)?;
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# Tasks\n\n- [x] T001: first | depends: - | accepts: AC-001 | files: src/a.rs | class: impl\n- [ ] T002: second | depends: T001 | accepts: AC-001, AC-002 | files: - | class: research\n";

    fn plan(tasks: Vec<SessionTask>) -> SessionPlan {
        let h = "0".repeat(64);
        SessionPlan {
            repository: "repo".into(),
            hashes: Hashes {
                prd: h.clone(),
                architecture: h.clone(),
                tasks: h,
            },
            tasks,
            criteria: Default::default(),
        }
    }

    fn task(subtasks: &[&str]) -> SessionTask {
        SessionTask {
            id: "T001".into(),
            description: "d".into(),
            completed: false,
            dependencies: vec![],
            acceptance: vec!["AC-001".into()],
            files: vec!["src/a.rs".into()],
            class: TaskClass::Impl,
            subtasks: subtasks.iter().map(|s| s.to_string()).collect(),
            milestone: None,
            boost: None,
        }
    }

    #[test]
    fn rows_round_trip_with_and_without_subtasks() {
        assert!(plan(vec![task(&[])]).validate().is_ok());
        assert!(plan(vec![task(&["a", "b c"])]).validate().is_ok());
        let long = "x".repeat(201);
        assert!(plan(vec![task(&[long.as_str()])]).validate().is_err());
        assert!(plan(vec![task(&["a|b"])]).validate().is_err());
        assert!(plan(vec![task(&[" a"])]).validate().is_err());
    }

    #[test]
    fn subtasks_serde_default_and_skip() {
        let old = r#"{"id":"T001","description":"d","completed":false,"dependencies":[],"acceptance":["AC-001"],"files":[],"class":"impl"}"#;
        let t: SessionTask = serde_json::from_str(old).unwrap();
        assert!(t.subtasks.is_empty());
        assert_eq!(serde_json::to_string(&t).unwrap(), old);
        let with = serde_json::to_string(&task(&["a"])).unwrap();
        assert!(with.contains(r#""subtasks":["a"]"#));
    }

    #[test]
    fn hash_of_tasks_without_subtasks_is_unchanged() {
        assert_eq!(
            crate::contracts::hash_contract(SAMPLE, &[3, 4]),
            "efc94504ea4d2b09732bf8bc97ebeceab9ea775dd33ee33dee87a186a07f53ca"
        );
    }
}
