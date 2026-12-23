//! Adaptive DAG dispatch planning separating implementation and research waves.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::{
    config::{self, Config, DispatchPriority},
    contracts,
    machine::{self, Machine, MachineReport},
    specs::{Task, TaskClass, compute_waves, critical_path_len, tasks_conflict_for_class},
};

pub const ARTIFACTS_DIR: &str = ".hypercoop/artifacts";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientKind {
    Codex,
    Claude,
    Opencode,
    Agy,
}

impl ClientKind {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "codex" => Some(Self::Codex),
            "claude" => Some(Self::Claude),
            "opencode" => Some(Self::Opencode),
            "agy" => Some(Self::Agy),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Opencode => "opencode",
            Self::Agy => "agy",
        }
    }
}

impl std::fmt::Display for ClientKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct DispatchOptions {
    pub client: Option<ClientKind>,
    pub client_limit: Option<usize>,
    pub priority: Option<DispatchPriority>,
    pub impl_max: Option<usize>,
    pub research_max: Option<usize>,
    /// What the machine can take; `dispatch_plan` measures it when absent.
    #[serde(default)]
    pub machine: Option<Machine>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImplStrategy {
    SPlusV,
    ParallelWaves,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionOrder {
    Sequential,
    ProducerToConsumer,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct DispatchWave {
    pub wave: usize,
    pub task_ids: Vec<String>,
    pub impl_task_ids: Vec<String>,
    pub research_task_ids: Vec<String>,
    pub disjoint_impl_groups: Vec<Vec<String>>,
    pub coupled_impl_task_ids: Vec<String>,
    pub hub_task_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ImplDispatchPlan {
    pub strategy: ImplStrategy,
    pub execution_order: ExecutionOrder,
    pub effective_cap: usize,
    pub task_count: usize,
    pub critical_path_len: usize,
    pub critical_path_gain: usize,
    pub max_disjoint_width: usize,
    pub hub_tasks: Vec<String>,
    pub coupled_empty_files_tasks: Vec<String>,
    pub worker_model_tier: String,
    pub qa_auditor_model_tier: String,
    pub escalation_model_tier: String,
    pub worker_effort: String,
    pub qa_effort: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<MachineReport>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ResearchTaskRoute {
    pub task_id: String,
    pub artifact_path: String,
}

/// Advice for auditing a research artifact: cheap, sampled, delta on retry (AC-035).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ResearchQaPlan {
    pub mode: String,
    pub sample_size: usize,
    pub model_tier: String,
    pub effort: String,
    pub retry_mode: String,
    pub escalate_tier: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ResearchDispatchPlan {
    pub effective_cap: usize,
    pub task_count: usize,
    pub model_tier: String,
    pub effort: String,
    pub qa: ResearchQaPlan,
    pub context_mode: String,
    pub no_heavy_fork: bool,
    pub return_contract: String,
    pub strong_model_reserved_for: Vec<String>,
    pub tasks: Vec<ResearchTaskRoute>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct BoostChallenger {
    pub tier: String,
    pub effort: String,
    pub context: String,
    pub evidence: String,
}

/// Challenge-round loop for a task with `boost: N` (AC-040).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct BoostPlan {
    pub rounds: u8,
    pub challenger: BoostChallenger,
    pub stop: String,
    pub strong_tier: String,
}

impl BoostPlan {
    pub fn new(rounds: u8) -> Self {
        Self {
            rounds,
            challenger: BoostChallenger {
                tier: "standard".into(),
                effort: "low".into(),
                context: "clean".into(),
                evidence: "executable repro".into(),
            },
            stop: "no new failing evidence or N rounds".into(),
            strong_tier: "only after a disputed verdict".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct BoostTaskRoute {
    pub task_id: String,
    pub boost: BoostPlan,
}

/// The tiers in the plan are starting points: the lead chooses per spawn and goes above them only
/// for one of these reasons (AC-067, AC-068).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct DelegationPolicy {
    pub selection: String,
    pub max_step: u8,
    pub step_up_reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct DispatchPlan {
    pub client: Option<ClientKind>,
    pub priority: DispatchPriority,
    pub client_concurrency_limit: Option<usize>,
    pub total_tasks: usize,
    pub pending_tasks: usize,
    pub critical_path_len: usize,
    pub waves: Vec<DispatchWave>,
    pub impl_plan: ImplDispatchPlan,
    pub research_plan: ResearchDispatchPlan,
    pub delegation: DelegationPolicy,
    /// Pending tasks carrying `boost: N`; omitted when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub boost_tasks: Vec<BoostTaskRoute>,
    /// Role id -> client -> model/effort exactly as written in config. Shown as configured, not
    /// verified against what the client can run; omitted when no role is configured.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub configured_role_selection: BTreeMap<String, BTreeMap<String, config::RoleSetting>>,
}

pub fn dispatch_plan(root: &Path, opts: &DispatchOptions) -> Result<DispatchPlan, String> {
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
    let mut opts = opts.clone();
    if opts.machine.is_none() {
        opts.machine = Some(machine::measure(root, &config));
    }
    analyze_dag(&inspection.tasks, &config, &opts)
}

pub fn analyze_dag(
    tasks: &[Task],
    config: &Config,
    opts: &DispatchOptions,
) -> Result<DispatchPlan, String> {
    validate_options(opts)?;

    if let Err(cycle) = compute_waves(tasks) {
        return Err(format!(
            "task DAG contains a cycle involving: {}",
            cycle.join(", ")
        ));
    }

    let priority = opts.priority.unwrap_or(config.dispatch_priority);
    let client_limit = opts.client_limit.or(config.client_concurrency_limit);
    let machine_report = opts
        .machine
        .as_ref()
        .map(|m| m.report(opts.impl_max, config.impl_max_parallel, client_limit));
    // Workers that memory and disk allow, when that is less than the configured limit.
    let machine_max = opts
        .machine
        .as_ref()
        .and_then(Machine::workers)
        .map(|n| n.max(1))
        .filter(|n| opts.impl_max.is_none() && *n < config.impl_max_parallel);
    let impl_max = opts
        .impl_max
        .or(machine_max)
        .unwrap_or(config.impl_max_parallel);
    let research_max = opts.research_max.unwrap_or(config.research_max_parallel);

    let pending: Vec<Task> = tasks.iter().filter(|t| !t.completed).cloned().collect();
    let pending_waves = compute_waves(&pending).map_err(|cycle| {
        format!(
            "pending task DAG contains a cycle involving: {}",
            cycle.join(", ")
        )
    })?;
    let critical_path = critical_path_len(&pending).unwrap_or(0);

    let pending_impl_ids: HashSet<&str> = pending
        .iter()
        .filter(|t| t.class == TaskClass::Impl)
        .map(|t| t.id.as_str())
        .collect();
    let impl_count = pending_impl_ids.len();

    // Count direct pending Impl dependents for each pending Impl task to detect hubs (> 40%).
    let mut direct_impl_dependents: HashMap<&str, usize> = HashMap::new();
    for task in &pending {
        if task.class != TaskClass::Impl {
            continue;
        }
        let mut seen = HashSet::new();
        for dep in &task.dependencies {
            if pending_impl_ids.contains(dep.as_str()) && seen.insert(dep.as_str()) {
                *direct_impl_dependents.entry(dep.as_str()).or_insert(0) += 1;
            }
        }
    }

    let mut hub_tasks = Vec::new();
    let mut hub_set = HashSet::new();
    for task in &pending {
        if task.class == TaskClass::Impl {
            let count = direct_impl_dependents
                .get(task.id.as_str())
                .copied()
                .unwrap_or(0);
            if impl_count > 0 && count * 100 > impl_count * 40 {
                hub_tasks.push(task.id.clone());
                hub_set.insert(task.id.as_str());
            }
        }
    }

    let impl_critical_path_len = compute_impl_critical_path(&pending, &pending_waves);
    let critical_path_gain = impl_count.saturating_sub(impl_critical_path_len);

    let mut coupled_empty_files_tasks = Vec::new();
    for task in &pending {
        if task.class == TaskClass::Impl && task.files.is_empty() {
            coupled_empty_files_tasks.push(task.id.clone());
        }
    }

    let mut max_disjoint_width = 0usize;
    let mut waves = Vec::with_capacity(pending_waves.len());
    let mut research_routes = Vec::new();

    for (wave_idx, wave_tasks) in pending_waves.iter().enumerate() {
        let mut task_ids = Vec::with_capacity(wave_tasks.len());
        let mut impl_task_ids = Vec::new();
        let mut research_task_ids = Vec::new();
        let mut explicit_impl_tasks: Vec<&Task> = Vec::new();
        let mut coupled_impl_task_ids = Vec::new();
        let mut wave_hubs = Vec::new();

        for &task in wave_tasks {
            task_ids.push(task.id.clone());
            match task.class {
                TaskClass::Impl => {
                    impl_task_ids.push(task.id.clone());
                    if hub_set.contains(task.id.as_str()) {
                        wave_hubs.push(task.id.clone());
                    }
                    if task.files.is_empty() {
                        coupled_impl_task_ids.push(task.id.clone());
                    } else {
                        explicit_impl_tasks.push(task);
                    }
                }
                TaskClass::Research => {
                    research_task_ids.push(task.id.clone());
                    research_routes.push(ResearchTaskRoute {
                        task_id: task.id.clone(),
                        artifact_path: format!("{ARTIFACTS_DIR}/{}.md", task.id),
                    });
                }
            }
        }

        let disjoint_groups = partition_disjoint_impl_groups(&explicit_impl_tasks);
        let wave_max_width = maximum_disjoint_width(&explicit_impl_tasks);
        if wave_hubs.is_empty() {
            max_disjoint_width = max_disjoint_width.max(wave_max_width);
        } else {
            // A wave containing a >40% hub producer must complete the hub sequentially before consumers.
            let non_hub_explicit: Vec<&Task> = explicit_impl_tasks
                .iter()
                .copied()
                .filter(|t| !hub_set.contains(t.id.as_str()))
                .collect();
            let non_hub_width = maximum_disjoint_width(&non_hub_explicit);
            max_disjoint_width = max_disjoint_width.max(non_hub_width.max(1));
        }

        waves.push(DispatchWave {
            wave: wave_idx,
            task_ids,
            impl_task_ids,
            research_task_ids,
            disjoint_impl_groups: disjoint_groups,
            coupled_impl_task_ids,
            hub_task_ids: wave_hubs,
        });
    }

    let (impl_strategy, execution_order, impl_cap, impl_reason) = if priority
        == DispatchPriority::Quota
    {
        (
            ImplStrategy::SPlusV,
            ExecutionOrder::Sequential,
            1,
            "dispatch_priority=quota forces S+V sequential execution for impl tasks".to_owned(),
        )
    } else if impl_count <= 1 {
        (
            ImplStrategy::SPlusV,
            ExecutionOrder::Sequential,
            1,
            "1 or fewer pending impl tasks; routing to S+V fast path".to_owned(),
        )
    } else if impl_max < 2 {
        (
            ImplStrategy::SPlusV,
            ExecutionOrder::Sequential,
            1,
            if machine_max.is_some() {
                "this machine has room for 1 implementation worker; routing to S+V fast path"
            } else {
                "impl_max_parallel < 2; routing to S+V fast path"
            }
            .to_owned(),
        )
    } else if client_limit == Some(1) {
        (
            ImplStrategy::SPlusV,
            ExecutionOrder::Sequential,
            1,
            "client_concurrency_limit=1 forces S+V sequential execution".to_owned(),
        )
    } else if max_disjoint_width < 2 {
        (
            ImplStrategy::SPlusV,
            ExecutionOrder::Sequential,
            1,
            "no wave has 2+ mutually-disjoint explicit-files impl tasks; routing to S+V fast path"
                .to_owned(),
        )
    } else if critical_path_gain == 0 {
        (
            ImplStrategy::SPlusV,
            ExecutionOrder::Sequential,
            1,
            "critical_path_gain is 0; routing to S+V fast path".to_owned(),
        )
    } else {
        let cap = impl_max.clamp(2, 4).min(client_limit.unwrap_or(4)).min(4);
        (
            ImplStrategy::ParallelWaves,
            ExecutionOrder::ProducerToConsumer,
            cap,
            format!(
                "disjoint explicit-files impl waves (width={max_disjoint_width}, gain={critical_path_gain}); producer-to-consumer cap={cap}"
            ),
        )
    };

    let mut research_cap = research_max
        .clamp(1, 16)
        .min(client_limit.unwrap_or(16))
        .min(16);
    if priority == DispatchPriority::Quota {
        research_cap = research_cap.min(4);
    }

    Ok(DispatchPlan {
        client: opts.client,
        priority,
        client_concurrency_limit: client_limit,
        total_tasks: tasks.len(),
        pending_tasks: pending.len(),
        critical_path_len: critical_path,
        waves,
        impl_plan: ImplDispatchPlan {
            strategy: impl_strategy,
            execution_order,
            effective_cap: impl_cap,
            task_count: impl_count,
            critical_path_len: impl_critical_path_len,
            critical_path_gain,
            max_disjoint_width,
            hub_tasks,
            coupled_empty_files_tasks,
            worker_model_tier: "standard".into(),
            qa_auditor_model_tier: "standard".into(),
            escalation_model_tier: "strong".into(),
            worker_effort: "medium".into(),
            qa_effort: "medium".into(),
            reason: impl_reason,
            machine: machine_report,
        },
        research_plan: ResearchDispatchPlan {
            effective_cap: research_cap,
            task_count: research_routes.len(),
            model_tier: "cheapest_viable".into(),
            effort: "medium".into(),
            qa: ResearchQaPlan {
                mode: "sampled".into(),
                sample_size: 8,
                model_tier: "cheapest_viable".into(),
                effort: "medium".into(),
                retry_mode: "delta".into(),
                escalate_tier: "standard".into(),
            },
            context_mode: "fresh_clean".into(),
            no_heavy_fork: true,
            return_contract: "compact_summary_and_pointer".into(),
            strong_model_reserved_for: vec!["synthesis".into()],
            tasks: research_routes,
        },
        delegation: DelegationPolicy {
            selection: "lead_chooses".into(),
            max_step: 1,
            step_up_reasons: ["qa_step_up", "disputed_verdict", "named_risk"]
                .map(String::from)
                .to_vec(),
        },
        boost_tasks: pending
            .iter()
            .filter_map(|t| {
                t.boost.map(|n| BoostTaskRoute {
                    task_id: t.id.clone(),
                    boost: BoostPlan::new(n),
                })
            })
            .collect(),
        configured_role_selection: config
            .roles
            .iter()
            .map(|(id, clients)| {
                let per_client = [
                    ("claude", &clients.claude),
                    ("codex", &clients.codex),
                    ("opencode", &clients.opencode),
                ]
                .into_iter()
                .filter_map(|(name, setting)| Some((name.to_owned(), setting.clone()?)))
                .collect();
                (id.clone(), per_client)
            })
            .collect(),
    })
}

fn validate_options(opts: &DispatchOptions) -> Result<(), String> {
    if opts.client_limit == Some(0) {
        return Err("client_limit must be at least 1".into());
    }
    if let Some(n) = opts.impl_max
        && !(1..=4).contains(&n)
    {
        return Err(format!("impl_max must be between 1 and 4, got {n}"));
    }
    if let Some(n) = opts.research_max
        && !(1..=16).contains(&n)
    {
        return Err(format!("research_max must be between 1 and 16, got {n}"));
    }
    Ok(())
}

fn compute_impl_critical_path(pending: &[Task], waves: &[Vec<&Task>]) -> usize {
    let index_by_id: HashMap<&str, usize> = pending
        .iter()
        .enumerate()
        .map(|(idx, task)| (task.id.as_str(), idx))
        .collect();
    let mut depth = vec![0usize; pending.len()];
    let mut max_impl = 0usize;
    for wave in waves {
        for task in wave {
            let Some(&idx) = index_by_id.get(task.id.as_str()) else {
                continue;
            };
            let best_dep = task
                .dependencies
                .iter()
                .filter_map(|dep| index_by_id.get(dep.as_str()))
                .map(|&dep_idx| depth[dep_idx])
                .max()
                .unwrap_or(0);
            let add = usize::from(task.class == TaskClass::Impl);
            depth[idx] = best_dep + add;
            if task.class == TaskClass::Impl {
                max_impl = max_impl.max(depth[idx]);
            }
        }
    }
    max_impl
}

fn partition_disjoint_impl_groups(tasks: &[&Task]) -> Vec<Vec<String>> {
    let mut groups: Vec<Vec<&Task>> = Vec::new();
    for &task in tasks {
        if let Some(group) = groups
            .iter_mut()
            .find(|g| !g.iter().any(|other| tasks_conflict_for_class(task, other)))
        {
            group.push(task);
        } else {
            groups.push(vec![task]);
        }
    }
    groups
        .into_iter()
        .map(|group| group.into_iter().map(|t| t.id.clone()).collect())
        .collect()
}

fn maximum_disjoint_width(tasks: &[&Task]) -> usize {
    let n = tasks.len();
    if n <= 1 {
        return n;
    }
    let mut conflict = vec![vec![false; n]; n];
    for i in 0..n {
        for j in (i + 1)..n {
            let conflicts = tasks_conflict_for_class(tasks[i], tasks[j]);
            conflict[i][j] = conflicts;
            conflict[j][i] = conflicts;
        }
    }

    if n <= 22 {
        let mut chosen = Vec::with_capacity(n);
        let mut best = 0usize;
        search_max_independent_set(0, &conflict, &mut chosen, &mut best);
        return best;
    }

    // Min-degree greedy fallback for very wide waves.
    let mut remaining: Vec<usize> = (0..n).collect();
    let mut count = 0usize;
    while !remaining.is_empty() {
        let &pick = remaining
            .iter()
            .min_by_key(|&&u| remaining.iter().filter(|&&v| conflict[u][v]).count())
            .unwrap();
        count += 1;
        remaining.retain(|&v| v != pick && !conflict[pick][v]);
    }
    count
}

fn search_max_independent_set(
    idx: usize,
    conflict: &[Vec<bool>],
    chosen: &mut Vec<usize>,
    best: &mut usize,
) {
    let n = conflict.len();
    if chosen.len() + (n - idx) <= *best {
        return;
    }
    if idx == n {
        *best = (*best).max(chosen.len());
        return;
    }
    if !chosen.iter().any(|&c| conflict[idx][c]) {
        chosen.push(idx);
        search_max_independent_set(idx + 1, conflict, chosen, best);
        chosen.pop();
    }
    search_max_independent_set(idx + 1, conflict, chosen, best);
}
