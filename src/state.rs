use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, Metadata, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{
    config::{self, Config, WorkflowMode},
    contracts::{self, ApprovalState, CriterionSpec},
    dispatch::{self, ARTIFACTS_DIR, DispatchOptions, ExecutionOrder, ImplStrategy},
    machine::{self, Machine, MachineReport},
    specs::{
        Task, TaskClass, compute_waves, numbered_id, ready_tasks as eligible_ready_tasks,
        tasks_conflict_for_class,
    },
    worktree::{self, MergeResult},
};

pub const TASKS_DIR: &str = ".hypercoop/tasks";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    InProgress,
    NeedsFix,
    QaPassed,
    Completed,
    Escalated,
    MergeConflict,
}

impl TaskState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::InProgress => "in_progress",
            Self::NeedsFix => "needs_fix",
            Self::QaPassed => "qa_passed",
            Self::Completed => "completed",
            Self::Escalated => "escalated",
            Self::MergeConflict => "merge_conflict",
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(self, Self::InProgress | Self::NeedsFix | Self::QaPassed)
    }
}

impl std::fmt::Display for TaskState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QaResult {
    Pass,
    Fail,
}

impl QaResult {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pass" => Some(Self::Pass),
            "fail" => Some(Self::Fail),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HypercompactEvidenceRef {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct QaReport {
    pub attempt: u32,
    pub result: QaResult,
    pub summary: String,
    pub tests: Option<String>,
    pub findings: Option<String>,
    pub timestamp_secs: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_refs: Vec<HypercompactEvidenceRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct TaskRecord {
    pub schema_version: u32,
    pub task_id: String,
    pub status: TaskState,
    pub owner: Option<String>,
    pub branch: Option<String>,
    pub worktree: Option<String>,
    pub base_commit: Option<String>,
    pub attempts: u32,
    pub claimed_at: u64,
    pub updated_at: u64,
    pub qa_reports: Vec<QaReport>,
    pub escalation_reason: Option<String>,
    /// Working tree snapshot (outside `.hypercoop/`) taken at claim of a research task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree_snapshot: Option<BTreeMap<String, TreeEntry>>,
}

/// One path from `git status` with its status code and content SHA-256.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct TreeEntry {
    pub status: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskSnapshot {
    pub id: String,
    pub description: String,
    pub depends_on: Vec<String>,
    pub accepts: Vec<String>,
    pub files: Vec<String>,
    pub class: TaskClass,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boost: Option<crate::dispatch::BoostPlan>,
}

impl From<&Task> for TaskSnapshot {
    fn from(task: &Task) -> Self {
        Self {
            id: task.id.clone(),
            description: task.description.clone(),
            depends_on: task.dependencies.clone(),
            accepts: task.acceptance.clone(),
            files: task.files.clone(),
            class: task.class,
            boost: task.boost.map(crate::dispatch::BoostPlan::new),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClaimOutcome {
    pub task_id: String,
    pub status: TaskState,
    pub branch: Option<String>,
    pub worktree: Option<String>,
    pub attempts: u32,
    pub resumed: bool,
    pub task: TaskSnapshot,
    pub research_artifacts: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QaOutcome {
    pub task_id: String,
    pub status: TaskState,
    pub attempts: u32,
    pub max_qa_retries: u32,
    pub escalate: bool,
    /// The next attempt should use a fresh worker one model or effort step up.
    pub step_up: bool,
    pub escalation_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompleteOutcome {
    pub task_id: String,
    pub merged: bool,
    pub merge_commit: Option<String>,
    pub merge_conflict: bool,
    pub conflict_details: Option<String>,
    pub newly_ready: Vec<TaskSnapshot>,
    pub completed: usize,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReleaseOutcome {
    pub task_id: String,
    pub released: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeferredConflict {
    pub task_id: String,
    pub conflicts_with: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DispatchSummary {
    pub impl_strategy: ImplStrategy,
    pub impl_execution_order: ExecutionOrder,
    pub impl_effective_cap: usize,
    pub research_effective_cap: usize,
    pub research_model_tier: String,
    pub client_concurrency_limit: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<MachineReport>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReadyOverview {
    pub mode: WorkflowMode,
    pub can_proceed: bool,
    pub ready_tasks: Vec<TaskSnapshot>,
    pub deferred_conflicts: Vec<DeferredConflict>,
    pub active_tasks: Vec<TaskRecord>,
    pub escalated_tasks: Vec<TaskRecord>,
    pub waves: Vec<Vec<String>>,
    pub completed: usize,
    pub total: usize,
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dispatch_summary: Option<DispatchSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QaAuditPacket {
    pub task_id: String,
    pub class: TaskClass,
    pub description: String,
    pub accepts: Vec<CriterionSpec>,
    pub files: Vec<String>,
    pub worktree: Option<String>,
    pub branch: Option<String>,
    pub base_commit: Option<String>,
    pub is_clean: bool,
    pub diff_stat: String,
    pub diff: String,
    pub artifact_path: Option<String>,
    pub artifact_exists: bool,
    pub research_artifacts: Vec<String>,
    pub test_hints: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boost: Option<crate::dispatch::BoostPlan>,
}

struct TaskLock {
    path: PathBuf,
}

struct ClaimsLock {
    _file: fs::File,
}

impl ClaimsLock {
    fn acquire(root: &Path) -> Result<Self, String> {
        let path = ensure_tasks_dir(root)?.join("claims.lock");
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|err| format!("{}: {err}", path.display()))?;
        file.lock()
            .map_err(|err| format!("{}: {err}", path.display()))?;
        Ok(Self { _file: file })
    }
}

impl TaskLock {
    fn acquire(root: &Path, task_id: &str) -> Result<Self, String> {
        let dir = ensure_tasks_dir(root)?;
        let path = dir.join(format!("{task_id}.lock"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let _ = writeln!(file, "pid={}", std::process::id());
                Ok(Self { path })
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Err(format!(
                "task {task_id} is currently locked by another concurrent claim"
            )),
            Err(err) => Err(format!("{}: {err}", path.display())),
        }
    }
}

impl Drop for TaskLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub fn load_all(root: &Path) -> Result<BTreeMap<String, TaskRecord>, String> {
    let dir = root.join(TASKS_DIR);
    match fs::symlink_metadata(&dir) {
        Ok(entry) => {
            if !entry.is_dir() || is_link(&entry) {
                return Err(format!("{TASKS_DIR}: tasks state path must be a directory"));
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(err) => return Err(format!("{TASKS_DIR}: {err}")),
    }

    let mut records = BTreeMap::new();
    let entries = fs::read_dir(&dir).map_err(|err| format!("{TASKS_DIR}: {err}"))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("{TASKS_DIR}: {err}"))?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let meta =
            fs::symlink_metadata(&path).map_err(|err| format!("{}: {err}", path.display()))?;
        if !meta.is_file() || is_link(&meta) {
            return Err(format!(
                "{}: task record must be a regular file",
                path.display()
            ));
        }
        let raw = fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
        let record: TaskRecord =
            serde_json::from_str(&raw).map_err(|err| format!("{}: {err}", path.display()))?;
        records.insert(record.task_id.clone(), record);
    }
    Ok(records)
}

pub fn load(root: &Path, task_id: &str) -> Result<Option<TaskRecord>, String> {
    validate_task_id(task_id)?;
    let path = record_path(root, task_id);
    match fs::symlink_metadata(&path) {
        Ok(entry) => {
            if !entry.is_file() || is_link(&entry) {
                return Err(format!(
                    "{}: task record must be a regular file",
                    path.display()
                ));
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("{}: {err}", path.display())),
    }
    let raw = fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
    let record: TaskRecord =
        serde_json::from_str(&raw).map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(Some(record))
}

pub fn ready_overview(root: &Path, max_override: Option<usize>) -> Result<ReadyOverview, String> {
    let machine = machine::measure(root, &config::load(root)?);
    ready_overview_on(root, max_override, Some(machine))
}

/// `ready_overview` for a given machine; `None` measures nothing and limits nothing by it.
pub fn ready_overview_on(
    root: &Path,
    max_override: Option<usize>,
    machine: Option<Machine>,
) -> Result<ReadyOverview, String> {
    let config = config::load(root)?;
    let inspection = contracts::inspect_project(root);
    let records = load_all(root)?;

    let active_tasks: Vec<TaskRecord> = records
        .values()
        .filter(|record| record.status.is_active())
        .cloned()
        .collect();
    let escalated_tasks: Vec<TaskRecord> = records
        .values()
        .filter(|record| record.status == TaskState::Escalated)
        .cloned()
        .collect();

    let completed = inspection.tasks.iter().filter(|t| t.completed).count();
    let total = inspection.tasks.len();

    let (can_proceed, reason) = if inspection.absent {
        (false, Some("contracts are missing".to_owned()))
    } else if !inspection.errors.is_empty() {
        let joined = inspection
            .errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        (false, Some(joined))
    } else if config.mode == WorkflowMode::Strict {
        let hashes = inspection
            .hashes
            .as_ref()
            .expect("valid inspection has hashes");
        match contracts::approval_state(root, hashes) {
            Ok(ApprovalState::Approved) => (true, None),
            Ok(ApprovalState::Missing) => (
                false,
                Some("strict mode requires human approval: approval is missing".to_owned()),
            ),
            Ok(ApprovalState::Stale) => (
                false,
                Some("strict mode requires human approval: approval is outdated".to_owned()),
            ),
            Ok(ApprovalState::Invalid) => (
                false,
                Some("strict mode requires human approval: approval record is invalid".to_owned()),
            ),
            Err(err) => return Err(err.to_string()),
        }
    } else {
        (true, None)
    };

    let waves = if inspection.errors.is_empty() {
        compute_waves(&inspection.tasks)
            .unwrap_or_default()
            .into_iter()
            .map(|wave| wave.into_iter().map(|t| t.id.clone()).collect())
            .collect()
    } else {
        Vec::new()
    };

    let ((ready_tasks, deferred_conflicts), dispatch_summary) =
        if can_proceed && inspection.errors.is_empty() {
            let options = DispatchOptions {
                impl_max: max_override.map(|n| n.clamp(1, 4)),
                machine,
                ..DispatchOptions::default()
            };
            let plan = dispatch::analyze_dag(&inspection.tasks, &config, &options)?;
            let summary = DispatchSummary {
                impl_strategy: plan.impl_plan.strategy,
                impl_execution_order: plan.impl_plan.execution_order,
                impl_effective_cap: plan.impl_plan.effective_cap,
                research_effective_cap: plan.research_plan.effective_cap,
                research_model_tier: plan.research_plan.model_tier,
                client_concurrency_limit: plan.client_concurrency_limit,
                machine: plan.impl_plan.machine,
            };
            let batch = if let Some(max_parallel) = max_override {
                let limit = plan.client_concurrency_limit.unwrap_or(usize::MAX);
                select_ready_batch(&inspection.tasks, &records, max_parallel.min(limit))
            } else {
                select_ready_batch_adaptive(
                    &inspection.tasks,
                    &records,
                    plan.impl_plan.effective_cap,
                    plan.research_plan.effective_cap,
                    plan.client_concurrency_limit,
                )
            };
            (batch, Some(summary))
        } else {
            ((Vec::new(), Vec::new()), None)
        };

    Ok(ReadyOverview {
        mode: config.mode,
        can_proceed,
        ready_tasks,
        deferred_conflicts,
        active_tasks,
        escalated_tasks,
        waves,
        completed,
        total,
        reason,
        dispatch_summary,
    })
}

pub fn claim_task(
    root: &Path,
    task_id: &str,
    owner: Option<&str>,
    use_worktree: bool,
    allow_overlap: bool,
) -> Result<ClaimOutcome, String> {
    validate_task_id(task_id)?;
    // Measured before the locks, and only when a second worktree could be opened.
    let machine = if use_worktree && other_worktree_open(root, task_id)? {
        machine::measure(root, &config::load(root)?)
    } else {
        Machine::default()
    };
    claim_task_on(root, task_id, owner, use_worktree, allow_overlap, &machine)
}

fn other_worktree_open(root: &Path, task_id: &str) -> Result<bool, String> {
    Ok(load_all(root)?.values().any(|record| {
        record.task_id != task_id
            && record
                .worktree
                .as_deref()
                .is_some_and(|rel| worktree::resolve_worktree_path(root, rel).is_dir())
    }))
}

/// `claim_task` for a given machine.
pub fn claim_task_on(
    root: &Path,
    task_id: &str,
    owner: Option<&str>,
    use_worktree: bool,
    allow_overlap: bool,
    machine: &Machine,
) -> Result<ClaimOutcome, String> {
    validate_task_id(task_id)?;
    let _lock = TaskLock::acquire(root, task_id)?;
    let _claims_lock = ClaimsLock::acquire(root)?;

    let config = config::load(root)?;
    let inspection = contracts::inspect_project(root);
    if inspection.absent {
        return Err("contracts are missing".into());
    }
    if !inspection.errors.is_empty() {
        let joined = inspection
            .errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        return Err(format!("contracts are invalid: {joined}"));
    }
    let hashes = inspection
        .hashes
        .as_ref()
        .ok_or_else(|| "contracts are incomplete".to_owned())?;
    if config.mode == WorkflowMode::Strict {
        match contracts::approval_state(root, hashes).map_err(|err| err.to_string())? {
            ApprovalState::Approved => {}
            ApprovalState::Missing => {
                return Err("strict mode requires human approval (approval is missing)".into());
            }
            ApprovalState::Stale => {
                return Err("strict mode requires human approval (approval is outdated)".into());
            }
            ApprovalState::Invalid => {
                return Err(
                    "strict mode requires human approval (approval record is invalid)".into(),
                );
            }
        }
    }

    let task = inspection
        .tasks
        .iter()
        .find(|task| task.id == task_id)
        .ok_or_else(|| format!("task {task_id} not found in docs/TASKS.md"))?;
    if task.completed {
        return Err(format!("task {task_id} is already completed"));
    }

    let completed_ids: HashSet<&str> = inspection
        .tasks
        .iter()
        .filter(|t| t.completed)
        .map(|t| t.id.as_str())
        .collect();
    let unmet: Vec<&str> = task
        .dependencies
        .iter()
        .filter(|dep| !completed_ids.contains(dep.as_str()))
        .map(String::as_str)
        .collect();
    if !unmet.is_empty() {
        return Err(format!(
            "task {task_id} has incomplete dependencies: {}",
            unmet.join(", ")
        ));
    }

    let records = load_all(root)?;
    let now = now_secs();
    let (mut record, resumed) = match records.get(task_id) {
        Some(existing) if existing.status == TaskState::NeedsFix => {
            let mut resumed_record = existing.clone();
            resumed_record.status = TaskState::InProgress;
            if let Some(new_owner) = owner {
                resumed_record.owner = Some(new_owner.to_owned());
            }
            resumed_record.updated_at = now;
            resumed_record.escalation_reason = None;
            (resumed_record, true)
        }
        Some(existing) => {
            return Err(format!(
                "task {task_id} cannot be claimed because its status is '{}' (use release {task_id} if stuck)",
                existing.status.as_str()
            ));
        }
        None => (
            TaskRecord {
                schema_version: 1,
                task_id: task_id.to_owned(),
                status: TaskState::InProgress,
                owner: owner.map(str::to_owned),
                branch: None,
                worktree: None,
                base_commit: None,
                attempts: 1,
                claimed_at: now,
                updated_at: now,
                qa_reports: Vec::new(),
                escalation_reason: None,
                tree_snapshot: None,
            },
            false,
        ),
    };

    if !allow_overlap {
        for other_record in records.values() {
            if other_record.task_id == task_id || !other_record.status.is_active() {
                continue;
            }
            if let Some(other_task) = inspection
                .tasks
                .iter()
                .find(|candidate| candidate.id == other_record.task_id)
                && tasks_conflict_for_class(task, other_task)
            {
                return Err(format!(
                    "task {task_id} overlaps files with active task {}",
                    other_record.task_id
                ));
            }
        }
    }

    let mut warning = None;
    if !resumed
        && task.class != TaskClass::Research
        && use_worktree
        && worktree::has_head_commit(root)?
    {
        let info = worktree::create(root, &config, task_id)?;
        record.branch = Some(info.branch);
        record.worktree = Some(info.path);
        record.base_commit = Some(info.base_commit);
        if !machine.has_room_for_one_more() && other_worktree_open(root, task_id)? {
            warning = Some(format!(
                "another task worktree is open and this machine has no room for one more \
                 (4 GB of memory and one more copy of the build folders with 10 GB left free): {}",
                machine.describe()
            ));
        }
    }

    let mut snapshot_note = None;
    if task.class == TaskClass::Research && record.tree_snapshot.is_none() {
        record.tree_snapshot = tree_snapshot(root)?;
        if record.tree_snapshot.is_none() {
            snapshot_note = Some(
                "no working tree snapshot recorded (not a git repository or git unavailable)"
                    .to_owned(),
            );
        }
    }
    save_record(root, &record)?;

    Ok(ClaimOutcome {
        task_id: record.task_id.clone(),
        status: record.status,
        branch: record.branch.clone(),
        worktree: record.worktree.clone(),
        attempts: record.attempts,
        resumed,
        task: TaskSnapshot::from(task),
        research_artifacts: research_artifacts(root, task, &inspection.tasks),
        snapshot_note,
        warning,
    })
}

pub fn record_qa(
    root: &Path,
    task_id: &str,
    result: QaResult,
    summary: &str,
    tests: Option<&str>,
    findings: Option<&str>,
) -> Result<QaOutcome, String> {
    record_qa_with_evidence(root, task_id, result, summary, tests, findings, &[])
}

pub fn record_qa_with_evidence(
    root: &Path,
    task_id: &str,
    result: QaResult,
    summary: &str,
    tests: Option<&str>,
    findings: Option<&str>,
    evidence_refs: &[HypercompactEvidenceRef],
) -> Result<QaOutcome, String> {
    validate_task_id(task_id)?;
    let trimmed_summary = summary.trim();
    if trimmed_summary.is_empty() {
        return Err("QA summary must not be empty".into());
    }
    for hc_ref in evidence_refs {
        validate_hc_ref(hc_ref)?;
    }

    let config = config::load(root)?;
    let mut record =
        load(root, task_id)?.ok_or_else(|| format!("task {task_id} has not been claimed yet"))?;
    if !matches!(
        record.status,
        TaskState::InProgress | TaskState::NeedsFix | TaskState::MergeConflict
    ) {
        return Err(format!(
            "cannot record QA for task {task_id} in status '{}'",
            record.status.as_str()
        ));
    }
    if result == QaResult::Pass
        && let Some(rel) = record.worktree.as_deref()
    {
        let worktree = worktree::resolve_worktree_path(root, rel);
        if worktree.is_dir() && !worktree::is_clean(&worktree)? {
            return Err(format!(
                "cannot record a pass for task {task_id}: its worktree has uncommitted changes; commit them and review the result"
            ));
        }
    }

    let now = now_secs();
    record.qa_reports.push(QaReport {
        attempt: record.attempts,
        result,
        summary: trimmed_summary.to_owned(),
        tests: tests.map(str::to_owned),
        findings: findings.map(str::to_owned),
        timestamp_secs: now,
        evidence_refs: evidence_refs.to_vec(),
    });
    record.updated_at = now;

    let mut step_up = false;
    let escalate = match result {
        QaResult::Pass => {
            record.status = TaskState::QaPassed;
            record.escalation_reason = None;
            false
        }
        QaResult::Fail => {
            if record.attempts >= config.max_qa_retries {
                record.status = TaskState::Escalated;
                record.escalation_reason = Some(format!(
                    "QA failed {} times (limit: {}): {}",
                    record.attempts, config.max_qa_retries, trimmed_summary
                ));
                true
            } else {
                // From the second failure on, or when only one attempt is left before the human.
                step_up = record.attempts >= 2 || record.attempts + 1 == config.max_qa_retries;
                record.attempts += 1;
                record.status = TaskState::NeedsFix;
                record.escalation_reason = None;
                false
            }
        }
    };

    save_record(root, &record)?;

    Ok(QaOutcome {
        task_id: record.task_id,
        status: record.status,
        attempts: record.attempts,
        max_qa_retries: config.max_qa_retries,
        escalate,
        step_up,
        escalation_reason: record.escalation_reason,
    })
}

pub fn qa_packet(root: &Path, task_id: &str) -> Result<QaAuditPacket, String> {
    validate_task_id(task_id)?;
    let config = config::load(root)?;
    let inspection = contracts::inspect_project(root);
    if inspection.absent {
        return Err("contracts are missing".into());
    }
    if !inspection.errors.is_empty() {
        let joined = inspection
            .errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        return Err(format!("contracts are invalid: {joined}"));
    }

    let task = inspection
        .tasks
        .iter()
        .find(|task| task.id == task_id)
        .ok_or_else(|| format!("task {task_id} not found in docs/TASKS.md"))?;
    let record =
        load(root, task_id)?.ok_or_else(|| format!("task {task_id} has not been claimed yet"))?;
    let accepts = contracts::resolve_criteria(root, &task.acceptance)?;

    let (worktree, branch, base_commit, is_clean, diff_stat, diff) = if task.class
        != TaskClass::Research
        && let (Some(wt_rel), Some(base)) = (record.worktree.as_ref(), record.base_commit.as_ref())
    {
        let wt_abs = worktree::resolve_worktree_path(root, wt_rel);
        let is_clean = worktree::is_clean(&wt_abs)?;
        let base = worktree::review_base(root, &wt_abs, base)?;
        let (diff_stat, diff) = worktree::diff_from_base(&wt_abs, &base)?;
        (
            Some(wt_rel.clone()),
            record.branch.clone(),
            Some(base),
            is_clean,
            diff_stat,
            diff,
        )
    } else {
        (None, None, None, true, String::new(), String::new())
    };

    let (artifact_path, artifact_exists) = if task.class == TaskClass::Research {
        let rel = format!("{ARTIFACTS_DIR}/{task_id}.md");
        let exists = is_non_empty_regular_file(&root.join(&rel));
        (Some(rel), exists)
    } else {
        (None, false)
    };

    let research_artifacts = research_artifacts(root, task, &inspection.tasks);

    let test_hints = derive_test_hints(root, &config);

    Ok(QaAuditPacket {
        task_id: task.id.clone(),
        class: task.class,
        description: task.description.clone(),
        accepts,
        files: task.files.clone(),
        worktree,
        branch,
        base_commit,
        is_clean,
        diff_stat,
        diff,
        artifact_path,
        artifact_exists,
        research_artifacts,
        test_hints,
        boost: task.boost.map(crate::dispatch::BoostPlan::new),
    })
}

fn research_artifacts(root: &Path, task: &Task, tasks: &[Task]) -> Vec<String> {
    task.dependencies
        .iter()
        .filter_map(|dependency| {
            tasks
                .iter()
                .find(|candidate| {
                    candidate.id == *dependency && candidate.class == TaskClass::Research
                })
                .map(|candidate| format!("{ARTIFACTS_DIR}/{}.md", candidate.id))
        })
        .filter(|path| is_non_empty_regular_file(&root.join(path)))
        .collect()
}

pub fn complete_task(
    root: &Path,
    task_id: &str,
    merge: bool,
    skip_qa: bool,
) -> Result<CompleteOutcome, String> {
    complete_task_with_gate(root, task_id, merge, skip_qa, None)
}

pub fn complete_task_with_gate(
    root: &Path,
    task_id: &str,
    merge: bool,
    skip_qa: bool,
    test_cmd: Option<&str>,
) -> Result<CompleteOutcome, String> {
    // Measured before the integration lock is taken.
    let machine = machine::measure(root, &config::load(root)?);
    complete_task_on(root, task_id, merge, skip_qa, test_cmd, machine)
}

/// `complete_task_with_gate` for a given machine, which limits the batch it offers.
pub fn complete_task_on(
    root: &Path,
    task_id: &str,
    merge: bool,
    skip_qa: bool,
    test_cmd: Option<&str>,
    machine: Machine,
) -> Result<CompleteOutcome, String> {
    validate_task_id(task_id)?;
    if let Some(cmd) = test_cmd
        && cmd.trim().is_empty()
    {
        return Err("integration test command must not be empty".into());
    }

    let config = config::load(root)?;
    let _integration_lock = worktree::IntegrationLock::acquire(root)?;

    let inspection = contracts::inspect_project(root);
    if !inspection.errors.is_empty() {
        let joined = inspection
            .errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        return Err(format!("contracts are invalid: {joined}"));
    }

    let task = inspection
        .tasks
        .iter()
        .find(|task| task.id == task_id)
        .ok_or_else(|| format!("task {task_id} not found in docs/TASKS.md"))?;
    if task.completed {
        return Err(format!("task {task_id} is already completed"));
    }

    let mut record_opt = load(root, task_id)?;
    if !skip_qa {
        let Some(record) = record_opt.as_ref() else {
            return Err(format!(
                "task {task_id} has no claim record; run claim and record-qa first"
            ));
        };
        if record.status != TaskState::QaPassed {
            return Err(format!(
                "task {task_id} must have status 'qa_passed' before completion (current: '{}')",
                record.status.as_str()
            ));
        }
    }

    let mut merged = false;
    let mut merge_commit = None;
    if task.class == TaskClass::Research {
        if let Some(before) = record_opt.as_ref().and_then(|r| r.tree_snapshot.as_ref()) {
            verify_tree_unchanged(root, task_id, before)?;
        }
        if !skip_qa {
            verify_research_artifact(root, task_id)?;
        }
    } else if merge
        && let Some(record) = record_opt.as_mut()
        && let (Some(branch), Some(wt_rel)) = (record.branch.clone(), record.worktree.clone())
    {
        let effective_test_cmd = test_cmd
            .map(str::trim)
            .or(config.integration_test_cmd.as_deref().map(str::trim));
        match worktree::merge_task_branch_gated_locked(
            root,
            &config.worktree_dir,
            &branch,
            &wt_rel,
            task_id,
            &task.description,
            effective_test_cmd,
            &_integration_lock,
        )? {
            MergeResult::Merged(sha) => {
                merged = true;
                merge_commit = Some(sha);
            }
            MergeResult::Conflict(details) => {
                let details = format!(
                    "{details}; merge the main branch in {wt_rel}, resolve and commit, then record a new QA audit"
                );
                record.status = TaskState::MergeConflict;
                record.escalation_reason = Some(details.clone());
                record.updated_at = now_secs();
                save_record(root, record)?;

                let completed = inspection.tasks.iter().filter(|t| t.completed).count();
                let total = inspection.tasks.len();
                return Ok(CompleteOutcome {
                    task_id: task_id.to_owned(),
                    merged: false,
                    merge_commit: None,
                    merge_conflict: true,
                    conflict_details: Some(details),
                    newly_ready: Vec::new(),
                    completed,
                    total,
                });
            }
        }
    }

    let tasks_md_path = root.join(contracts::PATHS[2]);
    let tasks_md_source = fs::read_to_string(&tasks_md_path)
        .map_err(|err| format!("{}: {err}", contracts::PATHS[2]))?;
    let updated_tasks_md = contracts::mark_task_completed_in_source(&tasks_md_source, task_id)?;
    atomic_write_file(&tasks_md_path, updated_tasks_md.as_bytes())?;

    let now = now_secs();
    let final_record = match record_opt {
        Some(mut record) => {
            record.status = TaskState::Completed;
            record.worktree = None;
            record.branch = None;
            record.updated_at = now;
            record
        }
        None => TaskRecord {
            schema_version: 1,
            task_id: task_id.to_owned(),
            status: TaskState::Completed,
            owner: None,
            branch: None,
            worktree: None,
            base_commit: None,
            attempts: 0,
            claimed_at: now,
            updated_at: now,
            qa_reports: Vec::new(),
            escalation_reason: None,
            tree_snapshot: None,
        },
    };
    save_record(root, &final_record)?;

    let after = contracts::inspect_project(root);
    let records = load_all(root)?;
    let options = DispatchOptions {
        machine: Some(machine),
        ..DispatchOptions::default()
    };
    let newly_ready = match dispatch::analyze_dag(&after.tasks, &config, &options) {
        Ok(plan) => {
            select_ready_batch_adaptive(
                &after.tasks,
                &records,
                plan.impl_plan.effective_cap,
                plan.research_plan.effective_cap,
                plan.client_concurrency_limit,
            )
            .0
        }
        Err(_) => select_ready_batch(&after.tasks, &records, config.max_parallel).0,
    };
    let completed = after.tasks.iter().filter(|t| t.completed).count();
    let total = after.tasks.len();

    Ok(CompleteOutcome {
        task_id: task_id.to_owned(),
        merged,
        merge_commit,
        merge_conflict: false,
        conflict_details: None,
        newly_ready,
        completed,
        total,
    })
}

pub fn release_task(root: &Path, task_id: &str, force: bool) -> Result<ReleaseOutcome, String> {
    validate_task_id(task_id)?;
    let Some(record) = load(root, task_id)? else {
        return Ok(ReleaseOutcome {
            task_id: task_id.to_owned(),
            released: false,
        });
    };
    if record.status == TaskState::Completed {
        return Err(format!("cannot release completed task {task_id}"));
    }

    worktree::remove(
        root,
        record.branch.as_deref(),
        record.worktree.as_deref(),
        force,
    )?;

    let path = record_path(root, task_id);
    fs::remove_file(&path).map_err(|err| format!("{}: {err}", path.display()))?;

    Ok(ReleaseOutcome {
        task_id: task_id.to_owned(),
        released: true,
    })
}

pub fn parse_hc_ref_spec(spec: &str) -> Result<HypercompactEvidenceRef, String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err("hypercompact evidence ref spec must not be empty".into());
    }
    let parsed = if trimmed.starts_with('{') {
        serde_json::from_str::<HypercompactEvidenceRef>(trimmed)
            .map_err(|err| format!("invalid hypercompact evidence ref JSON: {err}"))?
    } else {
        let parts: Vec<&str> = trimmed.split(':').collect();
        match parts.as_slice() {
            [id] => HypercompactEvidenceRef {
                id: (*id).to_owned(),
                session: None,
                agent: None,
                first: None,
                last: None,
            },
            [id, first_raw, last_raw] => {
                let first = first_raw.parse::<usize>().map_err(|_| {
                    format!("invalid line range start '{first_raw}' in hc-ref '{spec}'")
                })?;
                let last = last_raw.parse::<usize>().map_err(|_| {
                    format!("invalid line range end '{last_raw}' in hc-ref '{spec}'")
                })?;
                HypercompactEvidenceRef {
                    id: (*id).to_owned(),
                    session: None,
                    agent: None,
                    first: Some(first),
                    last: Some(last),
                }
            }
            _ => {
                return Err(format!(
                    "invalid hc-ref '{spec}': expected <id>, <id>:<first>:<last>, or JSON object"
                ));
            }
        }
    };
    validate_hc_ref(&parsed)?;
    Ok(parsed)
}

pub fn validate_hc_ref(hc_ref: &HypercompactEvidenceRef) -> Result<(), String> {
    if !(8..=32).contains(&hc_ref.id.len()) || !is_lower_hex(&hc_ref.id) {
        return Err(format!(
            "invalid hypercompact evidence id '{}': expected 8..=32 lowercase hex characters",
            hc_ref.id
        ));
    }
    if let Some(session) = &hc_ref.session
        && (session.len() != 32 || !is_lower_hex(session))
    {
        return Err(format!(
            "invalid hypercompact session '{}': expected 32 lowercase hex characters",
            session
        ));
    }
    if let Some(agent) = &hc_ref.agent
        && !matches!(agent.as_str(), "claude" | "codex" | "opencode" | "agy")
    {
        return Err(format!(
            "invalid hypercompact agent '{}': expected claude, codex, opencode, or agy",
            agent
        ));
    }
    match (hc_ref.first, hc_ref.last) {
        (None, None) => {}
        (Some(first), Some(last)) => {
            if first == 0 || first > last {
                return Err(format!(
                    "invalid hypercompact line range {first}:{last}: expected 1 <= first <= last"
                ));
            }
        }
        _ => {
            return Err("hypercompact line range requires both first and last to be set".into());
        }
    }
    Ok(())
}

pub fn verify_hc_ref(
    root: &Path,
    hc_ref: &HypercompactEvidenceRef,
) -> Result<Option<String>, String> {
    verify_hc_ref_with_path(root, hc_ref, None)
}

pub fn verify_hc_ref_with_path(
    root: &Path,
    hc_ref: &HypercompactEvidenceRef,
    path_override: Option<&std::ffi::OsStr>,
) -> Result<Option<String>, String> {
    validate_hc_ref(hc_ref)?;
    let mut cmd = Command::new("hypercomp");
    if let Some(path) = path_override {
        cmd.env("PATH", path);
    }
    cmd.arg("show").arg(&hc_ref.id).arg("--dir").arg(root);
    if let Some(session) = &hc_ref.session {
        cmd.arg("--session").arg(session);
    }
    if let Some(agent) = &hc_ref.agent {
        cmd.arg("--agent").arg(agent);
    }
    if let (Some(first), Some(last)) = (hc_ref.first, hc_ref.last) {
        cmd.arg("--lines").arg(format!("{first}:{last}"));
    }
    let output = match cmd.output() {
        Ok(out) => out,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("failed to execute hypercomp show: {err}")),
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        let detail = if stderr.is_empty() { stdout } else { stderr };
        return Err(format!(
            "hypercomp show failed for '{}': {}",
            hc_ref.id,
            if detail.is_empty() {
                "unknown error"
            } else {
                &detail
            }
        ));
    }
    Ok(Some(String::from_utf8_lossy(&output.stdout).into_owned()))
}

fn is_lower_hex(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

fn adjust_halted_tasks(
    tasks: &[Task],
    records: &BTreeMap<String, TaskRecord>,
) -> Option<Vec<Task>> {
    let halted_ids: HashSet<&str> = records
        .values()
        .filter(|r| matches!(r.status, TaskState::Escalated | TaskState::MergeConflict))
        .map(|r| r.task_id.as_str())
        .collect();
    if halted_ids.is_empty() {
        return None;
    }
    Some(
        tasks
            .iter()
            .map(|t| {
                let mut copy = t.clone();
                if halted_ids.contains(copy.id.as_str()) && !copy.dependencies.contains(&copy.id) {
                    copy.dependencies.push(copy.id.clone());
                }
                copy
            })
            .collect(),
    )
}

fn collect_active_and_candidates<'a>(
    tasks: &'a [Task],
    records: &BTreeMap<String, TaskRecord>,
) -> (Vec<&'a Task>, Vec<&'a Task>) {
    let active_ids: HashSet<&str> = records
        .values()
        .filter(|r| r.status.is_active())
        .map(|r| r.task_id.as_str())
        .collect();
    let active_refs: Vec<&Task> = tasks
        .iter()
        .filter(|t| active_ids.contains(t.id.as_str()))
        .collect();
    let candidates = eligible_ready_tasks(tasks, &active_ids);
    (active_refs, candidates)
}

fn select_ready_batch(
    tasks: &[Task],
    records: &BTreeMap<String, TaskRecord>,
    max_parallel: usize,
) -> (Vec<TaskSnapshot>, Vec<DeferredConflict>) {
    let adjusted = adjust_halted_tasks(tasks, records);
    let task_slice: &[Task] = adjusted.as_deref().unwrap_or(tasks);
    let (active_refs, candidates) = collect_active_and_candidates(task_slice, records);

    let mut ready: Vec<&Task> = Vec::new();
    let mut deferred = Vec::new();
    for task in candidates {
        if ready.len() >= max_parallel {
            break;
        }
        if let Some(conflict) = active_refs
            .iter()
            .copied()
            .chain(ready.iter().copied())
            .find(|other| tasks_conflict_for_class(task, other))
        {
            deferred.push(DeferredConflict {
                task_id: task.id.clone(),
                conflicts_with: conflict.id.clone(),
            });
        } else {
            ready.push(task);
        }
    }

    (
        ready.into_iter().map(TaskSnapshot::from).collect(),
        deferred,
    )
}

fn select_ready_batch_adaptive(
    tasks: &[Task],
    records: &BTreeMap<String, TaskRecord>,
    impl_cap: usize,
    research_cap: usize,
    client_limit: Option<usize>,
) -> (Vec<TaskSnapshot>, Vec<DeferredConflict>) {
    let adjusted = adjust_halted_tasks(tasks, records);
    let task_slice: &[Task] = adjusted.as_deref().unwrap_or(tasks);
    let (active_refs, candidates) = collect_active_and_candidates(task_slice, records);

    let impl_slots = client_limit.map_or(impl_cap, |limit| impl_cap.min(limit));
    let mut selected_impl: Vec<&Task> = Vec::new();
    let mut deferred = Vec::new();

    for task in candidates
        .iter()
        .copied()
        .filter(|t| t.class == TaskClass::Impl)
    {
        if selected_impl.len() >= impl_slots {
            break;
        }
        if let Some(conflict) = active_refs
            .iter()
            .copied()
            .chain(selected_impl.iter().copied())
            .find(|other| tasks_conflict_for_class(task, other))
        {
            deferred.push(DeferredConflict {
                task_id: task.id.clone(),
                conflicts_with: conflict.id.clone(),
            });
        } else {
            selected_impl.push(task);
        }
    }

    let remaining_slots = client_limit.map_or(research_cap, |limit| {
        research_cap.min(limit.saturating_sub(selected_impl.len()))
    });
    let mut chosen_ids: HashSet<&str> = selected_impl.iter().map(|t| t.id.as_str()).collect();
    for task in candidates
        .iter()
        .copied()
        .filter(|t| t.class == TaskClass::Research)
        .take(remaining_slots)
    {
        chosen_ids.insert(task.id.as_str());
    }

    let ready = candidates
        .into_iter()
        .filter(|t| chosen_ids.contains(t.id.as_str()))
        .map(TaskSnapshot::from)
        .collect();
    (ready, deferred)
}

/// Strips a `\\?\` prefix that is followed by a drive letter (`\\?\C:\...`).
/// Other paths, including `\\?\UNC\...`, are returned unchanged.
fn strip_verbatim_drive(path: &Path) -> PathBuf {
    if let Some(rest) = path.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        let b = rest.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}

/// The lead saves corrections here at any time, so research snapshots leave it out.
const LESSONS_PATH: &str = "docs/LESSONS.md";
/// The lead saves confirmed terms here at any time, so research snapshots leave it out too.
const GLOSSARY_PATH: &str = "docs/glossary/";

/// Snapshot key of a project path: git reports paths from the top of the repository.
fn snapshot_key(root: &Path, path: &str) -> String {
    let prefix = Command::new("git")
        .current_dir(root)
        .args(["rev-parse", "--show-prefix"])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim_end().to_owned())
        .unwrap_or_default();
    format!("{prefix}{path}")
}

/// Snapshot of paths reported by `git status` outside `.hypercoop/`.
/// Returns `Ok(None)` when git is unavailable or `root` is not in a git repo.
/// Ignored paths and commits are not covered.
fn tree_snapshot(root: &Path) -> Result<Option<BTreeMap<String, TreeEntry>>, String> {
    let git = |args: &[&str]| Command::new("git").current_dir(root).args(args).output();
    let Ok(top) = git(&["rev-parse", "--show-toplevel"]) else {
        return Ok(None);
    };
    if !top.status.success() {
        return Ok(None);
    }
    let out = top.stdout.strip_suffix(b"\n").unwrap_or(&top.stdout);
    let top = path_from_bytes(out);
    let Ok(status) = git(&["status", "--porcelain=v1", "-z", "--untracked-files=all"]) else {
        return Ok(None);
    };
    if !status.status.success() {
        return Ok(None);
    }
    let mut canon = root
        .canonicalize()
        .map_err(|err| format!("{}: {err}", root.display()))?;
    if cfg!(windows) {
        // Git reports `C:/...`, while canonicalize returns `\\?\C:\...`.
        canon = strip_verbatim_drive(&canon);
    }
    let own = canon.join(".hypercoop");
    let tasks_md = canon.join("docs/TASKS.md");
    let lessons_md = canon.join(LESSONS_PATH);
    let glossary = canon.join(GLOSSARY_PATH);
    let mut parts = status.stdout.split(|b| *b == 0).filter(|p| !p.is_empty());
    let mut out = BTreeMap::new();
    while let Some(part) = parts.next() {
        if part.len() < 4 {
            return Err("unexpected git status output".into());
        }
        let code = String::from_utf8_lossy(&part[..2]).into_owned();
        let mut paths = vec![(&part[3..], code.clone())];
        if code.contains('R') || code.contains('C') {
            // Rename/copy entries are followed by the original path.
            let orig = parts.next().ok_or("unexpected git status output")?;
            paths.push((orig, "orig".to_owned()));
        }
        for (raw, status) in paths {
            let abs = top.join(path_from_bytes(raw));
            // A file or link named like the glossary folder is not the folder.
            let in_glossary = abs != glossary && abs.starts_with(&glossary);
            if abs.starts_with(&own) || abs == tasks_md || abs == lessons_md || in_glossary {
                continue;
            }
            let key = tree_key(raw);
            let sha256 = hash_path(&abs, &key, false)?;
            out.insert(key, TreeEntry { status, sha256 });
        }
    }
    // docs/TASKS.md is always tracked, with task checkboxes normalized, because
    // Hypercoop checks off other tasks while research tasks are in flight.
    let sha256 = hash_path(&tasks_md, "docs/TASKS.md", true)?;
    out.insert(
        "docs/TASKS.md".to_owned(),
        TreeEntry {
            status: "tasks".to_owned(),
            sha256,
        },
    );
    Ok(Some(out))
}

#[cfg(unix)]
fn path_from_bytes(raw: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(raw))
}

#[cfg(not(unix))]
fn path_from_bytes(raw: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(raw).into_owned())
}

/// Lossless, injective map key: UTF-8 paths as is, others as NUL plus hex of the raw bytes
/// (NUL cannot occur in a path, so keys never collide).
fn tree_key(raw: &[u8]) -> String {
    match std::str::from_utf8(raw) {
        Ok(text) => text.to_owned(),
        Err(_) => format!("\0{}", hex(raw)),
    }
}

/// Readable form of a map key for messages.
fn display_key(key: &str) -> String {
    match key.strip_prefix('\0') {
        Some(hexed) => format!("<non-utf8:{hexed}>"),
        None => key.to_owned(),
    }
}

fn link_target_bytes(target: &Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        target.as_os_str().as_bytes().to_vec()
    }
    #[cfg(not(unix))]
    target.to_string_lossy().into_owned().into_bytes()
}

/// SHA-256 of a path without following symlinks (link target text is hashed).
/// Missing paths give "absent"; unreadable paths are errors. Never reports contents.
fn hash_path(abs: &Path, key: &str, normalize: bool) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let shown = display_key(key);
    match fs::symlink_metadata(abs) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok("absent".to_owned()),
        Err(err) => Err(format!("snapshot: cannot stat {shown}: {err}")),
        Ok(meta) if is_link(&meta) => {
            let target = fs::read_link(abs)
                .map_err(|err| format!("snapshot: cannot read link {shown}: {err}"))?;
            Ok(hex(&Sha256::digest(link_target_bytes(&target))))
        }
        Ok(meta) if meta.is_file() => {
            let mut file = fs::File::open(abs)
                .map_err(|err| format!("snapshot: cannot read {shown}: {err}"))?;
            if normalize {
                let mut bytes = Vec::new();
                io::Read::read_to_end(&mut file, &mut bytes)
                    .map_err(|err| format!("snapshot: cannot read {shown}: {err}"))?;
                return Ok(hex(&Sha256::digest(normalize_checkboxes(&bytes))));
            }
            let mut hasher = Sha256::new();
            let mut buf = [0u8; 8192];
            loop {
                let n = io::Read::read(&mut file, &mut buf)
                    .map_err(|err| format!("snapshot: cannot read {shown}: {err}"))?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            Ok(hex(&hasher.finalize()))
        }
        Ok(_) => Ok("non-regular".to_owned()),
    }
}

/// Reads `- [x]` and `- [X]` as `- [ ]`, only at the start of a line.
fn normalize_checkboxes(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for line in bytes.split_inclusive(|b| *b == b'\n') {
        if line.starts_with(b"- [x]") || line.starts_with(b"- [X]") {
            out.extend_from_slice(b"- [ ]");
            out.extend_from_slice(&line[5..]);
        } else {
            out.extend_from_slice(line);
        }
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn verify_tree_unchanged(
    root: &Path,
    task_id: &str,
    before: &BTreeMap<String, TreeEntry>,
) -> Result<(), String> {
    let after = tree_snapshot(root)?.ok_or_else(|| {
        format!("research task {task_id}: cannot recompute working tree snapshot (git unavailable)")
    })?;
    // Snapshots taken by earlier versions may still list the lessons file or the glossary.
    let lessons = snapshot_key(root, LESSONS_PATH);
    let glossary = snapshot_key(root, GLOSSARY_PATH);
    let differing: Vec<&String> = before
        .keys()
        .chain(after.keys().filter(|k| !before.contains_key(*k)))
        .filter(|k| **k != lessons && !k.starts_with(&glossary))
        .filter(|k| before.get(*k) != after.get(*k))
        .collect();
    if differing.is_empty() {
        return Ok(());
    }
    let listed = differing
        .iter()
        .take(20)
        .map(|p| display_key(p))
        .collect::<Vec<_>>()
        .join(", ");
    let more = differing.len().saturating_sub(20);
    let tail = if more > 0 {
        format!(" (and {more} more)")
    } else {
        String::new()
    };
    Err(format!(
        "research task {task_id} changed the working tree outside .hypercoop/: {listed}{tail}"
    ))
}

fn verify_research_artifact(root: &Path, task_id: &str) -> Result<(), String> {
    let rel = format!("{ARTIFACTS_DIR}/{task_id}.md");
    ensure_real_parent_dirs(root, Path::new(&rel))?;
    let path = root.join(&rel);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(format!(
                "research task {task_id} requires a non-empty artifact file at {rel}"
            ));
        }
        Err(err) => return Err(format!("{rel}: {err}")),
    };
    if !meta.is_file() || is_link(&meta) {
        return Err(format!("{rel}: artifact must be a regular file"));
    }
    let bytes = fs::read(&path).map_err(|err| format!("{rel}: {err}"))?;
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return Err(format!(
            "research task {task_id} artifact at {rel} must not be empty"
        ));
    }
    Ok(())
}

fn is_non_empty_regular_file(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_file() || is_link(&meta) || meta.len() == 0 {
        return false;
    }
    fs::read(path).is_ok_and(|bytes| !bytes.iter().all(|b| b.is_ascii_whitespace()))
}

fn ensure_real_parent_dirs(root: &Path, relative: &Path) -> Result<(), String> {
    let Some(parent) = relative.parent() else {
        return Ok(());
    };
    let mut current = root.to_path_buf();
    for component in parent.components() {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(entry) if !entry.is_dir() || is_link(&entry) => {
                return Err(format!(
                    "{}: parent path must be a real directory",
                    current.display()
                ));
            }
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => break,
            Err(err) => return Err(format!("{}: {err}", current.display())),
        }
    }
    Ok(())
}

fn derive_test_hints(root: &Path, config: &Config) -> Vec<String> {
    let mut hints = Vec::new();
    let mut push_unique = |hint: &str| {
        if !hints.iter().any(|existing: &String| existing == hint) {
            hints.push(hint.to_owned());
        }
    };
    if let Some(cmd) = config
        .integration_test_cmd
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        push_unique(cmd);
    }
    if root.join("Cargo.toml").is_file() {
        push_unique("cargo test");
    }
    if root.join("go.mod").is_file() {
        push_unique("go test ./...");
    }
    if root.join("package.json").is_file() {
        if root.join("pnpm-lock.yaml").is_file() {
            push_unique("pnpm test");
        } else {
            push_unique("npm test");
        }
    }
    if root.join("pyproject.toml").is_file() || root.join("pytest.ini").is_file() {
        push_unique("pytest");
    }
    hints
}

fn validate_task_id(task_id: &str) -> Result<(), String> {
    if !numbered_id(task_id, "T") {
        return Err(format!("invalid task ID '{task_id}'; expected T001"));
    }
    Ok(())
}

fn record_path(root: &Path, task_id: &str) -> PathBuf {
    root.join(TASKS_DIR).join(format!("{task_id}.json"))
}

fn save_record(root: &Path, record: &TaskRecord) -> Result<(), String> {
    let dir = ensure_tasks_dir(root)?;
    let path = dir.join(format!("{}.json", record.task_id));
    let json =
        serde_json::to_string_pretty(record).map_err(|err| format!("{}: {err}", path.display()))?;
    atomic_write_file(&path, json.as_bytes())
}

fn ensure_tasks_dir(root: &Path) -> Result<PathBuf, String> {
    let rel = Path::new(TASKS_DIR);
    let mut current = root.to_path_buf();
    for component in rel.components() {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(entry) if !entry.is_dir() || is_link(&entry) => {
                return Err(format!(
                    "{}: parent path must be a real directory",
                    current.display()
                ));
            }
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(format!("{}: {err}", current.display())),
        }
    }
    let dir = root.join(rel);
    fs::create_dir_all(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    Ok(dir)
}

fn atomic_write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(entry) if !entry.is_file() || is_link(&entry) => {
            return Err(format!(
                "{}: destination must be a regular file",
                path.display()
            ));
        }
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(format!("{}: {err}", path.display())),
    }
    let parent = path.parent().expect("destination path has parent");
    let mut temp = tempfile::NamedTempFile::new_in(parent)
        .map_err(|err| format!("{}: {err}", path.display()))?;
    temp.write_all(bytes)
        .map_err(|err| format!("{}: {err}", path.display()))?;
    temp.persist(path)
        .map_err(|err| format!("{}: {}", path.display(), err.error))?;
    Ok(())
}

fn is_link(entry: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        entry.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    entry.file_type().is_symlink()
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    #[test]
    fn verbatim_drive_prefix_is_stripped_only_for_drive_paths() {
        use std::path::Path;
        let strip = |s: &str| super::strip_verbatim_drive(Path::new(s));
        assert_eq!(strip(r"\\?\C:\Users\x"), Path::new(r"C:\Users\x"));
        assert_eq!(strip(r"\\?\d:"), Path::new("d:"));
        assert_eq!(strip(r"\\?\UNC\srv\share"), Path::new(r"\\?\UNC\srv\share"));
        assert_eq!(strip(r"C:\Users\x"), Path::new(r"C:\Users\x"));
        assert_eq!(strip("/home/x"), Path::new("/home/x"));
        assert_eq!(strip(r"\\?\"), Path::new(r"\\?\"));
    }

    #[test]
    fn checkbox_normalization_ignores_state_under_crlf_and_lf() {
        for eol in ["\n", "\r\n"] {
            let done = format!("- [x] T1: a{eol}- [X] T2: b{eol}text{eol}");
            let open = format!("- [ ] T1: a{eol}- [ ] T2: b{eol}text{eol}");
            assert_eq!(
                super::normalize_checkboxes(done.as_bytes()),
                open.as_bytes()
            );
        }
    }

    use std::process::Command;

    use crate::config::Config;

    use super::*;

    fn setup_contracts(root: &Path, tasks_body: &str) {
        fs::create_dir_all(root.join("docs")).unwrap();
        fs::write(
            root.join("docs/PRD.md"),
            "## Objective\nDeliver.\n## Scope\nCLI.\n## Out of Scope\nWeb.\n## User Stories\nAs a user.\n## Edge Cases\nNot applicable: fixed.\n## Acceptance Criteria\n- AC-001: Works.\n",
        )
        .unwrap();
        fs::write(
            root.join("docs/ARCHITECTURE.md"),
            "## Stack\nRust.\n## Directory Structure\nsrc/\n## Data Model\nNot applicable: stateless.\n## API/CLI Contracts\ncli\n",
        )
        .unwrap();
        fs::write(root.join("docs/TASKS.md"), tasks_body).unwrap();
    }

    fn init_git_project(tasks_body: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        setup_contracts(dir.path(), tasks_body);
        for args in [
            vec!["init"],
            vec!["config", "user.name", "Test User"],
            vec!["config", "user.email", "test@example.com"],
            vec!["add", "docs"],
            vec!["commit", "-m", "initial contracts"],
        ] {
            let output = Command::new("git")
                .current_dir(dir.path())
                .args(&args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{args:?} failed");
        }
        dir
    }

    #[test]
    fn concurrent_claim_rejected_by_lock_file() {
        let dir = tempfile::tempdir().unwrap();
        setup_contracts(
            dir.path(),
            "## Tasks\n- [ ] T001: First | depends: - | accepts: AC-001 | files: src/a.rs\n",
        );

        let _held = TaskLock::acquire(dir.path(), "T001").unwrap();
        let err = claim_task(dir.path(), "T001", Some("worker-1"), false, false).unwrap_err();
        assert!(err.contains("locked"), "{err}");
    }

    #[test]
    fn file_overlap_rejected_unless_allow_overlap() {
        let dir = tempfile::tempdir().unwrap();
        setup_contracts(
            dir.path(),
            concat!(
                "## Tasks\n",
                "- [ ] T001: First | depends: - | accepts: AC-001 | files: src/shared.rs\n",
                "- [ ] T002: Second | depends: - | accepts: AC-001 | files: src/shared.rs\n",
            ),
        );

        claim_task(dir.path(), "T001", Some("w1"), false, false).unwrap();
        let overlap_err = claim_task(dir.path(), "T002", Some("w2"), false, false).unwrap_err();
        assert!(
            overlap_err.contains("overlaps") && overlap_err.contains("T001"),
            "{overlap_err}"
        );

        let allowed = claim_task(dir.path(), "T002", Some("w2"), false, true).unwrap();
        assert_eq!(allowed.task_id, "T002");
    }

    #[test]
    fn simultaneous_claims_serialize_overlapping_and_allow_disjoint_scopes() {
        use std::sync::{Arc, Barrier};

        for (files_b, expected_claims) in [("src/shared.rs", 1), ("src/other.rs", 2)] {
            let dir = tempfile::tempdir().unwrap();
            setup_contracts(
                dir.path(),
                &format!(
                    "## Tasks\n- [ ] T001: First | depends: - | accepts: AC-001 | files: src/shared.rs\n- [ ] T002: Second | depends: - | accepts: AC-001 | files: {files_b}\n"
                ),
            );
            let root = dir.path().to_path_buf();
            let barrier = Arc::new(Barrier::new(3));
            let claims = ["T001", "T002"].map(|task_id| {
                let root = root.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    claim_task(&root, task_id, Some("worker"), false, false)
                })
            });
            barrier.wait();
            let results = claims.map(|claim| claim.join().unwrap());
            assert_eq!(
                results.iter().filter(|result| result.is_ok()).count(),
                expected_claims
            );
            if expected_claims == 1 {
                assert!(results.iter().any(|result| {
                    result
                        .as_ref()
                        .is_err_and(|error| error.contains("overlaps"))
                }));
            }
        }
    }

    #[test]
    fn project_claim_lock_is_reusable_after_release() {
        let dir = tempfile::tempdir().unwrap();
        let lock = ClaimsLock::acquire(dir.path()).unwrap();
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.path().join(TASKS_DIR).join("claims.lock"))
            .unwrap();
        assert!(file.try_lock().is_err());
        drop(lock);
        drop(ClaimsLock::acquire(dir.path()).unwrap());
    }

    #[test]
    fn qa_fail_needs_fix_resume_pass_and_complete_lifecycle() {
        let repo = init_git_project(concat!(
            "## Tasks\n",
            "- [ ] T001: Build feature | depends: - | accepts: AC-001 | files: src/a.rs\n",
            "- [ ] T002: Follow up | depends: T001 | accepts: AC-001 | files: src/b.rs\n",
        ));

        let overview = ready_overview(repo.path(), None).unwrap();
        assert!(overview.can_proceed);
        assert_eq!(overview.ready_tasks.len(), 1);
        assert_eq!(overview.ready_tasks[0].id, "T001");

        let claimed = claim_task(repo.path(), "T001", Some("w1"), true, false).unwrap();
        assert!(!claimed.resumed);
        assert_eq!(claimed.attempts, 1);
        assert_eq!(claimed.branch.as_deref(), Some("hc/t001"));
        let wt_rel = claimed.worktree.clone().unwrap();

        // Fail once -> NeedsFix, attempts increments to 2.
        let qa1 = record_qa(
            repo.path(),
            "T001",
            QaResult::Fail,
            "missing unit test",
            Some("cargo test"),
            Some("src/a.rs:10"),
        )
        .unwrap();
        assert_eq!(qa1.status, TaskState::NeedsFix);
        assert_eq!(qa1.attempts, 2);
        assert!(!qa1.escalate);

        // Cannot complete before QaPassed.
        assert!(complete_task(repo.path(), "T001", true, false).is_err());

        // Resume same task preserves worktree and attempts.
        let resumed = claim_task(repo.path(), "T001", Some("w2"), true, false).unwrap();
        assert!(resumed.resumed);
        assert_eq!(resumed.attempts, 2);
        assert_eq!(resumed.worktree.as_deref(), Some(wt_rel.as_str()));

        // Commit work in worktree.
        let wt_abs = repo.path().join(&wt_rel);
        fs::create_dir_all(wt_abs.join("src")).unwrap();
        fs::write(wt_abs.join("src/a.rs"), "pub fn a() {}\n").unwrap();
        for args in [
            vec!["add", "src/a.rs"],
            vec!["commit", "-m", "implement T001"],
        ] {
            let output = Command::new("git")
                .current_dir(&wt_abs)
                .args(&args)
                .output()
                .unwrap();
            assert!(output.status.success());
        }

        // QA Pass -> QaPassed.
        let qa2 = record_qa(
            repo.path(),
            "T001",
            QaResult::Pass,
            "all checks pass",
            Some("cargo test"),
            None,
        )
        .unwrap();
        assert_eq!(qa2.status, TaskState::QaPassed);
        assert!(!qa2.escalate);

        // Complete -> merges branch, cleans worktree, checks off T001, unlocks T002.
        let done = complete_task(repo.path(), "T001", true, false).unwrap();
        assert!(done.merged);
        assert!(done.merge_commit.is_some());
        assert!(!done.merge_conflict);
        assert_eq!(done.completed, 1);
        assert_eq!(done.total, 2);
        assert_eq!(done.newly_ready.len(), 1);
        assert_eq!(done.newly_ready[0].id, "T002");

        let final_rec = load(repo.path(), "T001").unwrap().unwrap();
        assert_eq!(final_rec.status, TaskState::Completed);
        assert_eq!(final_rec.qa_reports.len(), 2);
        assert!(final_rec.worktree.is_none());
        assert!(
            fs::read_to_string(repo.path().join("docs/TASKS.md"))
                .unwrap()
                .contains("- [x] T001:")
        );
    }

    #[test]
    fn qa_max_retries_escalates_and_blocks_claim() {
        let dir = tempfile::tempdir().unwrap();
        setup_contracts(
            dir.path(),
            "## Tasks\n- [ ] T001: Hard task | depends: - | accepts: AC-001\n",
        );
        let cfg = Config {
            max_qa_retries: 2,
            ..Config::default()
        };
        config::save(dir.path(), &cfg).unwrap();

        claim_task(dir.path(), "T001", None, false, false).unwrap();
        let first = record_qa(dir.path(), "T001", QaResult::Fail, "fail 1", None, None).unwrap();
        assert_eq!(first.status, TaskState::NeedsFix);
        assert!(!first.escalate);

        claim_task(dir.path(), "T001", None, false, false).unwrap();
        let second = record_qa(dir.path(), "T001", QaResult::Fail, "fail 2", None, None).unwrap();
        assert_eq!(second.status, TaskState::Escalated);
        assert!(second.escalate);
        assert!(
            second
                .escalation_reason
                .as_deref()
                .unwrap()
                .contains("QA failed 2 times (limit: 2)")
        );

        let overview = ready_overview(dir.path(), None).unwrap();
        assert!(overview.ready_tasks.is_empty());
        assert_eq!(overview.escalated_tasks.len(), 1);
        assert!(claim_task(dir.path(), "T001", None, false, false).is_err());
    }

    #[test]
    fn step_up_follows_failures_and_remaining_attempts() {
        for (limit, expected) in [
            (1, vec![false]),
            (2, vec![true, false]),
            (3, vec![false, true, false]),
            (5, vec![false, true, true, true, false]),
        ] {
            let dir = tempfile::tempdir().unwrap();
            setup_contracts(
                dir.path(),
                "## Tasks\n- [ ] T001: Hard task | depends: - | accepts: AC-001\n",
            );
            let cfg = Config {
                max_qa_retries: limit,
                ..Config::default()
            };
            config::save(dir.path(), &cfg).unwrap();
            for (index, step_up) in expected.iter().enumerate() {
                claim_task(dir.path(), "T001", None, false, false).unwrap();
                let outcome =
                    record_qa(dir.path(), "T001", QaResult::Fail, "fail", None, None).unwrap();
                assert_eq!(
                    outcome.step_up,
                    *step_up,
                    "limit {limit}, failure {}",
                    index + 1
                );
                assert_eq!(outcome.escalate, index + 1 == expected.len());
            }
        }

        // A pass never asks for a step up, even after enough failures.
        let dir = tempfile::tempdir().unwrap();
        setup_contracts(
            dir.path(),
            "## Tasks\n- [ ] T001: Hard task | depends: - | accepts: AC-001\n",
        );
        for result in [QaResult::Fail, QaResult::Fail, QaResult::Pass] {
            claim_task(dir.path(), "T001", None, false, false).unwrap();
            let outcome = record_qa(dir.path(), "T001", result, "audit", None, None).unwrap();
            if result == QaResult::Pass {
                assert!(!outcome.step_up);
            }
        }
    }

    #[test]
    fn release_force_cleans_dirty_worktree_and_strict_mode_gates_claims() {
        let repo =
            init_git_project("## Tasks\n- [ ] T001: Strict task | depends: - | accepts: AC-001\n");
        config::save(
            repo.path(),
            &Config {
                mode: WorkflowMode::Strict,
                ..Config::default()
            },
        )
        .unwrap();

        let overview = ready_overview(repo.path(), None).unwrap();
        assert!(!overview.can_proceed);
        assert!(overview.ready_tasks.is_empty());
        assert!(claim_task(repo.path(), "T001", None, true, false).is_err());

        // Switch back to Auto, claim with worktree, dirty it, and force-release.
        config::save(repo.path(), &Config::default()).unwrap();
        let claimed = claim_task(repo.path(), "T001", None, true, false).unwrap();
        let wt_abs = repo.path().join(claimed.worktree.as_deref().unwrap());
        fs::write(wt_abs.join("untracked.txt"), "wip\n").unwrap();

        assert!(release_task(repo.path(), "T001", false).is_err());
        for args in [vec!["add", "untracked.txt"], vec!["commit", "-m", "wip"]] {
            let output = Command::new("git")
                .current_dir(&wt_abs)
                .args(&args)
                .output()
                .unwrap();
            assert!(output.status.success());
        }
        let err = release_task(repo.path(), "T001", false).unwrap_err();
        assert!(err.contains("--force"), "{err}");
        assert!(wt_abs.join("untracked.txt").exists());
        assert!(load(repo.path(), "T001").unwrap().is_some());
        let rel = release_task(repo.path(), "T001", true).unwrap();
        assert!(rel.released);
        assert!(!wt_abs.exists());
        assert!(load(repo.path(), "T001").unwrap().is_none());

        // Releasing an absent task is a no-op; releasing a completed task errors.
        assert!(!release_task(repo.path(), "T001", false).unwrap().released);
        complete_task(repo.path(), "T001", false, true).unwrap();
        assert!(release_task(repo.path(), "T001", true).is_err());
    }

    #[test]
    fn complete_task_records_merge_conflict_without_checking_off_tasks_md() {
        let repo = init_git_project(
            "## Tasks\n- [ ] T001: Conflicting task | depends: - | accepts: AC-001 | files: README.md\n",
        );
        fs::write(repo.path().join("README.md"), "base\n").unwrap();
        for args in [vec!["add", "README.md"], vec!["commit", "-m", "add readme"]] {
            let output = Command::new("git")
                .current_dir(repo.path())
                .args(&args)
                .output()
                .unwrap();
            assert!(output.status.success());
        }

        let claimed = claim_task(repo.path(), "T001", Some("w1"), true, false).unwrap();
        let wt_abs = repo.path().join(claimed.worktree.as_deref().unwrap());

        fs::write(repo.path().join("README.md"), "main edit\n").unwrap();
        for args in [vec!["add", "README.md"], vec!["commit", "-m", "main edit"]] {
            let output = Command::new("git")
                .current_dir(repo.path())
                .args(&args)
                .output()
                .unwrap();
            assert!(output.status.success());
        }

        fs::write(wt_abs.join("README.md"), "branch edit\n").unwrap();
        for args in [
            vec!["add", "README.md"],
            vec!["commit", "-m", "branch edit"],
        ] {
            let output = Command::new("git")
                .current_dir(&wt_abs)
                .args(&args)
                .output()
                .unwrap();
            assert!(output.status.success());
        }

        record_qa(repo.path(), "T001", QaResult::Pass, "ok", None, None).unwrap();
        let outcome = complete_task(repo.path(), "T001", true, false).unwrap();
        assert!(!outcome.merged);
        assert!(outcome.merge_conflict);
        let details = outcome.conflict_details.unwrap();
        assert!(details.contains("record a new QA audit"), "{details}");
        assert_eq!(outcome.completed, 0);

        let rec = load(repo.path(), "T001").unwrap().unwrap();
        assert_eq!(rec.status, TaskState::MergeConflict);
        assert!(rec.escalation_reason.is_some());
        assert!(
            fs::read_to_string(repo.path().join("docs/TASKS.md"))
                .unwrap()
                .contains("- [ ] T001:")
        );

        // The conflict is still there: a new pass does not bypass the merge check.
        let git = |cwd: &Path, args: &[&str]| {
            Command::new("git")
                .current_dir(cwd)
                .args(args)
                .output()
                .unwrap()
        };
        record_qa(repo.path(), "T001", QaResult::Pass, "again", None, None).unwrap();
        assert!(
            complete_task(repo.path(), "T001", true, false)
                .unwrap()
                .merge_conflict
        );

        // A failed audit after a conflict is an ordinary failure.
        let failed = record_qa(
            repo.path(),
            "T001",
            QaResult::Fail,
            "unresolved",
            None,
            None,
        )
        .unwrap();
        assert_eq!(failed.status, TaskState::NeedsFix);
        assert!(failed.escalation_reason.is_none());

        // Another file lands on main, then the worktree merges main and resolves.
        fs::write(repo.path().join("other.txt"), "from main\n").unwrap();
        assert!(git(repo.path(), &["add", "other.txt"]).status.success());
        assert!(
            git(repo.path(), &["commit", "-m", "other"])
                .status
                .success()
        );
        let main_head = git(repo.path(), &["rev-parse", "HEAD"]).stdout;
        let main_head = String::from_utf8(main_head).unwrap();
        assert!(!git(&wt_abs, &["merge", main_head.trim()]).status.success());
        assert!(record_qa(repo.path(), "T001", QaResult::Pass, "mid-merge", None, None).is_err());
        fs::write(wt_abs.join("README.md"), "main and branch edit\n").unwrap();
        assert!(git(&wt_abs, &["add", "README.md"]).status.success());
        assert!(git(&wt_abs, &["commit", "-m", "resolve"]).status.success());

        let packet = qa_packet(repo.path(), "T001").unwrap();
        assert_eq!(packet.base_commit.as_deref(), Some(main_head.trim()));
        assert!(packet.diff.contains("main and branch edit"));
        assert!(!packet.diff.contains("other.txt"));

        record_qa(repo.path(), "T001", QaResult::Pass, "resolved", None, None).unwrap();
        assert!(
            complete_task(repo.path(), "T001", true, false)
                .unwrap()
                .merged
        );
    }

    #[test]
    fn hc_ref_agent_accepts_opencode_and_rejects_unknown() {
        let make = |agent: &str| HypercompactEvidenceRef {
            id: "abcdef12".into(),
            session: None,
            agent: Some(agent.into()),
            first: None,
            last: None,
        };
        for ok in ["claude", "codex", "opencode", "agy"] {
            validate_hc_ref(&make(ok)).unwrap();
        }
        let err = validate_hc_ref(&make("gemini")).unwrap_err();
        assert!(
            err.contains("expected claude, codex, opencode, or agy"),
            "{err}"
        );
    }
}
