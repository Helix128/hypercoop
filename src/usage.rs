//! Per-task and run-level usage and cost tracking.

use std::{
    collections::BTreeMap,
    fs::{self, Metadata, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::specs::numbered_id;

pub const USAGE_DIR: &str = ".hypercoop/usage";
const MAX_REASON_CHARS: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UsageEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Why this run went above the starting model or effort.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_creation_input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota: Option<f64>,
    #[serde(default)]
    pub timestamp_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct TaskUsageRecord {
    pub schema_version: u32,
    pub task_id: String,
    pub role: Option<String>,
    pub model: Option<String>,
    pub model_tier: Option<String>,
    pub effort: Option<String>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_input_tokens: Option<u64>,
    pub cache_creation_input_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
    pub usd: Option<f64>,
    pub quota: Option<f64>,
    pub unknown: Vec<String>,
    #[serde(default)]
    pub partial: BTreeMap<String, PartialUsage>,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub reasons: Vec<String>,
    pub entries_count: usize,
    pub entries: Vec<UsageEntry>,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct TaskUsageSummary {
    pub task_id: String,
    pub role: Option<String>,
    pub model: Option<String>,
    pub model_tier: Option<String>,
    pub effort: Option<String>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_input_tokens: Option<u64>,
    pub cache_creation_input_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
    pub usd: Option<f64>,
    pub quota: Option<f64>,
    pub unknown: Vec<String>,
    #[serde(default)]
    pub partial: BTreeMap<String, PartialUsage>,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub reasons: Vec<String>,
    pub entries_count: usize,
}

impl From<&TaskUsageRecord> for TaskUsageSummary {
    fn from(rec: &TaskUsageRecord) -> Self {
        Self {
            task_id: rec.task_id.clone(),
            role: rec.role.clone(),
            model: rec.model.clone(),
            model_tier: rec.model_tier.clone(),
            effort: rec.effort.clone(),
            input_tokens: rec.input_tokens,
            output_tokens: rec.output_tokens,
            cache_read_input_tokens: rec.cache_read_input_tokens,
            cache_creation_input_tokens: rec.cache_creation_input_tokens,
            total_tokens: rec.total_tokens,
            usd: rec.usd,
            quota: rec.quota,
            unknown: rec.unknown.clone(),
            partial: rec.partial.clone(),
            models: rec.models.clone(),
            reasons: rec.reasons.clone(),
            entries_count: rec.entries_count,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct UsageSummary {
    pub tasks: BTreeMap<String, TaskUsageSummary>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_input_tokens: Option<u64>,
    pub cache_creation_input_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
    pub usd: Option<f64>,
    pub quota: Option<f64>,
    pub unknown: Vec<String>,
    #[serde(default)]
    pub partial: BTreeMap<String, PartialUsage>,
    pub entries_count: usize,
}

/// Observed subtotal of a field that only some entries report.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct PartialUsage {
    pub subtotal: f64,
    pub reporting: usize,
    pub total: usize,
}

struct UsageLock {
    path: PathBuf,
}

impl UsageLock {
    fn acquire(root: &Path, task_id: &str) -> Result<Self, String> {
        let dir = ensure_usage_dir(root)?;
        let path = dir.join(format!("{task_id}.lock"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let _ = writeln!(file, "pid={}", std::process::id());
                Ok(Self { path })
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Err(format!(
                "usage ledger for {task_id} is currently locked by another concurrent update"
            )),
            Err(err) => Err(format!("{}: {err}", path.display())),
        }
    }
}

impl Drop for UsageLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub fn validate_entry(entry: &UsageEntry) -> Result<(), String> {
    for (name, val) in [
        ("role", entry.role.as_deref()),
        ("model", entry.model.as_deref()),
        ("model_tier", entry.model_tier.as_deref()),
        ("effort", entry.effort.as_deref()),
    ] {
        if let Some(s) = val
            && s.trim().is_empty()
        {
            return Err(format!("usage {name} must not be empty when provided"));
        }
    }
    if let Some(reason) = entry.reason.as_deref().map(str::trim)
        && (reason.is_empty()
            || reason.chars().count() > MAX_REASON_CHARS
            || reason.chars().any(char::is_control))
    {
        return Err(format!(
            "usage reason must be a single line of 1 to {MAX_REASON_CHARS} characters"
        ));
    }
    if let Some(usd) = entry.usd
        && (!usd.is_finite() || usd < 0.0)
    {
        return Err("usage usd must be a finite non-negative number".into());
    }
    if let Some(quota) = entry.quota
        && (!quota.is_finite() || quota < 0.0)
    {
        return Err("usage quota must be a finite non-negative number".into());
    }
    Ok(())
}

pub fn record_usage(
    root: &Path,
    task_id: &str,
    entry: UsageEntry,
) -> Result<TaskUsageSummary, String> {
    validate_task_id(task_id)?;
    validate_entry(&entry)?;

    let _lock = UsageLock::acquire(root, task_id)?;
    let mut record = load_task_usage_inner(root, task_id)?.unwrap_or_else(|| TaskUsageRecord {
        schema_version: 1,
        task_id: task_id.to_owned(),
        role: None,
        model: None,
        model_tier: None,
        effort: None,
        input_tokens: None,
        output_tokens: None,
        cache_read_input_tokens: None,
        cache_creation_input_tokens: None,
        total_tokens: None,
        usd: None,
        quota: None,
        unknown: Vec::new(),
        partial: BTreeMap::new(),
        models: Vec::new(),
        reasons: Vec::new(),
        entries_count: 0,
        entries: Vec::new(),
        updated_at: 0,
    });

    let mut normalized = entry;
    if normalized.timestamp_secs == 0 {
        normalized.timestamp_secs = now_secs();
    }
    normalized.role = normalized.role.map(|s| s.trim().to_owned());
    normalized.model = normalized.model.map(|s| s.trim().to_owned());
    normalized.model_tier = normalized.model_tier.map(|s| s.trim().to_owned());
    normalized.effort = normalized.effort.map(|s| s.trim().to_owned());
    normalized.reason = normalized.reason.map(|s| s.trim().to_owned());

    record.entries.push(normalized);
    recompute_task_record(&mut record);
    record.updated_at = now_secs();

    let path = root.join(USAGE_DIR).join(format!("{task_id}.json"));
    let json = serde_json::to_string_pretty(&record)
        .map_err(|err| format!("{}: {err}", path.display()))?;
    atomic_write_file(&path, json.as_bytes())?;

    Ok(TaskUsageSummary::from(&record))
}

pub fn load_task_usage(root: &Path, task_id: &str) -> Result<Option<TaskUsageRecord>, String> {
    validate_task_id(task_id)?;
    check_usage_dir_for_read(root)?;
    load_task_usage_inner(root, task_id)
}

pub fn summarize_usage(root: &Path) -> Result<UsageSummary, String> {
    check_usage_dir_for_read(root)?;
    let dir = root.join(USAGE_DIR);
    let mut tasks = BTreeMap::new();

    match fs::symlink_metadata(&dir) {
        Ok(entry) => {
            if !entry.is_dir() || is_link(&entry) {
                return Err(format!("{USAGE_DIR}: usage path must be a directory"));
            }
            let entries = fs::read_dir(&dir).map_err(|err| format!("{USAGE_DIR}: {err}"))?;
            for entry in entries {
                let entry = entry.map_err(|err| format!("{USAGE_DIR}: {err}"))?;
                let path = entry.path();
                if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                    continue;
                }
                let meta = fs::symlink_metadata(&path)
                    .map_err(|err| format!("{}: {err}", path.display()))?;
                if !meta.is_file() || is_link(&meta) {
                    return Err(format!(
                        "{}: usage record must be a regular file",
                        path.display()
                    ));
                }
                let raw = fs::read_to_string(&path)
                    .map_err(|err| format!("{}: {err}", path.display()))?;
                let rec: TaskUsageRecord = serde_json::from_str(&raw)
                    .map_err(|err| format!("{}: {err}", path.display()))?;
                tasks.insert(rec.task_id.clone(), TaskUsageSummary::from(&rec));
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(format!("{USAGE_DIR}: {err}")),
    }

    let entries_count = tasks.values().map(|t| t.entries_count).sum();
    let mut partial = BTreeMap::new();
    let t: Vec<&TaskUsageSummary> = tasks.values().collect();
    let input_tokens = agg_u64(
        "input_tokens",
        t.iter().map(|x| x.input_tokens),
        &mut partial,
    );
    let output_tokens = agg_u64(
        "output_tokens",
        t.iter().map(|x| x.output_tokens),
        &mut partial,
    );
    let cache_read = agg_u64(
        "cache_read_input_tokens",
        t.iter().map(|x| x.cache_read_input_tokens),
        &mut partial,
    );
    let cache_creation = agg_u64(
        "cache_creation_input_tokens",
        t.iter().map(|x| x.cache_creation_input_tokens),
        &mut partial,
    );
    let usd = agg_f64("usd", t.iter().map(|x| x.usd), &mut partial);
    let quota = agg_f64("quota", t.iter().map(|x| x.quota), &mut partial);
    let total_tokens =
        compute_total_tokens(input_tokens, output_tokens, cache_read, cache_creation);
    let mut unknown = Vec::new();
    for (name, none) in [
        ("input_tokens", input_tokens.is_none()),
        ("output_tokens", output_tokens.is_none()),
        ("cache_read_input_tokens", cache_read.is_none()),
        ("cache_creation_input_tokens", cache_creation.is_none()),
        ("total_tokens", total_tokens.is_none()),
        ("usd", usd.is_none()),
        ("quota", quota.is_none()),
    ] {
        if none {
            unknown.push(name.into());
        }
    }
    fold_task_partials(&t, &mut partial);

    Ok(UsageSummary {
        tasks,
        input_tokens,
        output_tokens,
        cache_read_input_tokens: cache_read,
        cache_creation_input_tokens: cache_creation,
        total_tokens,
        usd,
        quota,
        unknown,
        partial,
        entries_count,
    })
}

/// A task that is unknown for a field still contributes its observed subtotal to the run-level
/// subtotal. Run coverage counts tasks that fully report the field, so a run of partially
/// reporting tasks shows `reporting < total` instead of dropping the observed numbers.
fn fold_task_partials(tasks: &[&TaskUsageSummary], partial: &mut BTreeMap<String, PartialUsage>) {
    type Getter = fn(&TaskUsageSummary) -> Option<f64>;
    let fields: [(&str, Getter); 6] = [
        ("input_tokens", |t| t.input_tokens.map(|v| v as f64)),
        ("output_tokens", |t| t.output_tokens.map(|v| v as f64)),
        ("cache_read_input_tokens", |t| {
            t.cache_read_input_tokens.map(|v| v as f64)
        }),
        ("cache_creation_input_tokens", |t| {
            t.cache_creation_input_tokens.map(|v| v as f64)
        }),
        ("usd", |t| t.usd),
        ("quota", |t| t.quota),
    ];
    for (name, get) in fields {
        let (mut sum, mut full, mut any) = (0.0, 0usize, false);
        for t in tasks {
            if let Some(v) = get(t) {
                sum += v;
                full += 1;
                any = true;
            } else if let Some(p) = t.partial.get(name) {
                sum += p.subtotal;
                any = true;
            }
        }
        if any && full < tasks.len() {
            partial.insert(
                name.into(),
                PartialUsage {
                    subtotal: sum,
                    reporting: full,
                    total: tasks.len(),
                },
            );
        }
    }
}

fn recompute_task_record(record: &mut TaskUsageRecord) {
    let mut role = None;
    let mut model = None;
    let mut model_tier = None;
    let mut effort = None;
    let mut models: Vec<String> = Vec::new();
    let mut reasons: Vec<String> = Vec::new();

    for entry in &record.entries {
        if entry.role.is_some() {
            role = entry.role.clone();
        }
        if let Some(m) = entry.model.as_ref().filter(|m| !models.contains(m)) {
            models.push(m.clone());
        }
        if let Some(r) = entry.reason.as_ref().filter(|r| !reasons.contains(r)) {
            reasons.push(r.clone());
        }
        if entry.model_tier.is_some() {
            model_tier = entry.model_tier.clone();
        }
        if entry.effort.is_some() {
            effort = entry.effort.clone();
        }
    }
    // model is kept only when reporting entries agree on a single model.
    if models.len() == 1 {
        model = Some(models[0].clone());
    }
    let mut partial = BTreeMap::new();
    let e = &record.entries;
    let input_tokens = agg_u64(
        "input_tokens",
        e.iter().map(|x| x.input_tokens),
        &mut partial,
    );
    let output_tokens = agg_u64(
        "output_tokens",
        e.iter().map(|x| x.output_tokens),
        &mut partial,
    );
    let cache_read = agg_u64(
        "cache_read_input_tokens",
        e.iter().map(|x| x.cache_read_input_tokens),
        &mut partial,
    );
    let cache_creation = agg_u64(
        "cache_creation_input_tokens",
        e.iter().map(|x| x.cache_creation_input_tokens),
        &mut partial,
    );
    let usd = agg_f64("usd", e.iter().map(|x| x.usd), &mut partial);
    let quota = agg_f64("quota", e.iter().map(|x| x.quota), &mut partial);

    let total_tokens =
        compute_total_tokens(input_tokens, output_tokens, cache_read, cache_creation);
    let mut unknown = Vec::new();
    if role.is_none() {
        unknown.push("role".into());
    }
    if model.is_none() {
        unknown.push("model".into());
    }
    if model_tier.is_none() {
        unknown.push("model_tier".into());
    }
    if effort.is_none() {
        unknown.push("effort".into());
    }
    if input_tokens.is_none() {
        unknown.push("input_tokens".into());
    }
    if output_tokens.is_none() {
        unknown.push("output_tokens".into());
    }
    if cache_read.is_none() {
        unknown.push("cache_read_input_tokens".into());
    }
    if cache_creation.is_none() {
        unknown.push("cache_creation_input_tokens".into());
    }
    if total_tokens.is_none() {
        unknown.push("total_tokens".into());
    }
    if usd.is_none() {
        unknown.push("usd".into());
    }
    if quota.is_none() {
        unknown.push("quota".into());
    }

    record.role = role;
    record.model = model;
    record.model_tier = model_tier;
    record.effort = effort;
    record.input_tokens = input_tokens;
    record.output_tokens = output_tokens;
    record.cache_read_input_tokens = cache_read;
    record.cache_creation_input_tokens = cache_creation;
    record.total_tokens = total_tokens;
    record.usd = usd;
    record.quota = quota;
    record.unknown = unknown;
    record.partial = partial;
    record.models = models;
    record.reasons = reasons;
    record.entries_count = record.entries.len();
}

/// Sums a field only when every item reports it; otherwise returns None and
/// records the observed subtotal and coverage in `partial`.
fn agg_f64(
    name: &str,
    vals: impl Iterator<Item = Option<f64>>,
    partial: &mut BTreeMap<String, PartialUsage>,
) -> Option<f64> {
    let (mut sum, mut reporting, mut total) = (0.0, 0usize, 0usize);
    for v in vals {
        total += 1;
        if let Some(v) = v {
            sum += v;
            reporting += 1;
        }
    }
    if total > 0 && reporting == total {
        Some(sum)
    } else {
        if reporting > 0 {
            partial.insert(
                name.into(),
                PartialUsage {
                    subtotal: sum,
                    reporting,
                    total,
                },
            );
        }
        None
    }
}

fn agg_u64(
    name: &str,
    vals: impl Iterator<Item = Option<u64>>,
    partial: &mut BTreeMap<String, PartialUsage>,
) -> Option<u64> {
    let (mut sum, mut reporting, mut total) = (0u64, 0usize, 0usize);
    for v in vals {
        total += 1;
        if let Some(v) = v {
            sum = sum.saturating_add(v);
            reporting += 1;
        }
    }
    if total > 0 && reporting == total {
        Some(sum)
    } else {
        if reporting > 0 {
            partial.insert(
                name.into(),
                PartialUsage {
                    subtotal: sum as f64,
                    reporting,
                    total,
                },
            );
        }
        None
    }
}

fn compute_total_tokens(
    input: Option<u64>,
    output: Option<u64>,
    cache_read: Option<u64>,
    cache_creation: Option<u64>,
) -> Option<u64> {
    Some(
        input?
            .saturating_add(output?)
            .saturating_add(cache_read?)
            .saturating_add(cache_creation?),
    )
}

fn load_task_usage_inner(root: &Path, task_id: &str) -> Result<Option<TaskUsageRecord>, String> {
    let path = root.join(USAGE_DIR).join(format!("{task_id}.json"));
    match fs::symlink_metadata(&path) {
        Ok(entry) => {
            if !entry.is_file() || is_link(&entry) {
                return Err(format!(
                    "{}: usage record must be a regular file",
                    path.display()
                ));
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("{}: {err}", path.display())),
    }
    let raw = fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
    let record: TaskUsageRecord =
        serde_json::from_str(&raw).map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(Some(record))
}

fn validate_task_id(task_id: &str) -> Result<(), String> {
    if !numbered_id(task_id, "T") {
        return Err(format!("invalid task ID '{task_id}'; expected T001"));
    }
    Ok(())
}

fn check_usage_dir_for_read(root: &Path) -> Result<(), String> {
    let rel = Path::new(USAGE_DIR);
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
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(format!("{}: {err}", current.display())),
        }
    }
    Ok(())
}

fn ensure_usage_dir(root: &Path) -> Result<PathBuf, String> {
    let rel = Path::new(USAGE_DIR);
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
    use super::*;

    fn entry(model: Option<&str>, input: Option<u64>, usd: Option<f64>) -> UsageEntry {
        UsageEntry {
            model: model.map(Into::into),
            input_tokens: input,
            usd,
            ..UsageEntry::default()
        }
    }

    fn rec(entries: Vec<UsageEntry>) -> TaskUsageRecord {
        let mut r = TaskUsageRecord {
            schema_version: 1,
            task_id: "T1".into(),
            role: None,
            model: None,
            model_tier: None,
            effort: None,
            input_tokens: None,
            output_tokens: None,
            cache_read_input_tokens: None,
            cache_creation_input_tokens: None,
            total_tokens: None,
            usd: None,
            quota: None,
            unknown: vec![],
            partial: BTreeMap::new(),
            models: vec![],
            reasons: vec![],
            entries_count: 0,
            entries,
            updated_at: 0,
        };
        recompute_task_record(&mut r);
        r
    }

    #[test]
    fn full_coverage_sums() {
        let r = rec(vec![
            entry(Some("m"), Some(100), Some(1.0)),
            entry(Some("m"), Some(50), Some(0.5)),
        ]);
        assert_eq!(r.input_tokens, Some(150));
        assert_eq!(r.usd, Some(1.5));
        assert_eq!(r.model.as_deref(), Some("m"));
        assert!(!r.unknown.contains(&"input_tokens".to_string()));
        assert!(r.partial.is_empty());
    }

    #[test]
    fn partial_coverage_is_unknown_with_subtotal() {
        let r = rec(vec![
            entry(Some("m1"), Some(100), None),
            entry(Some("m2"), None, None),
        ]);
        assert_eq!(r.input_tokens, None);
        assert!(r.unknown.contains(&"input_tokens".to_string()));
        assert!(r.unknown.contains(&"total_tokens".to_string()));
        assert_eq!(r.total_tokens, None);
        let p = &r.partial["input_tokens"];
        assert_eq!((p.subtotal, p.reporting, p.total), (100.0, 1, 2));
    }

    #[test]
    fn absent_coverage_has_no_partial() {
        let r = rec(vec![entry(None, None, None), entry(None, None, None)]);
        assert_eq!(r.input_tokens, None);
        assert!(r.unknown.contains(&"usd".to_string()));
        assert!(r.partial.is_empty());
    }

    #[test]
    fn mixed_models_keep_all_distinct() {
        let r = rec(vec![
            entry(Some("m1"), None, None),
            entry(Some("m2"), None, None),
            entry(Some("m1"), None, None),
        ]);
        assert_eq!(r.models, vec!["m1", "m2"]);
        assert_eq!(r.model, None);
        assert!(r.unknown.contains(&"model".to_string()));
    }

    #[test]
    fn total_tokens_needs_all_components() {
        let all = UsageEntry {
            input_tokens: Some(1),
            output_tokens: Some(2),
            cache_read_input_tokens: Some(3),
            cache_creation_input_tokens: Some(4),
            ..UsageEntry::default()
        };
        assert_eq!(rec(vec![all]).total_tokens, Some(10));
        assert_eq!(rec(vec![entry(None, Some(1), None)]).total_tokens, None);
    }

    #[test]
    fn reasons_are_validated_trimmed_and_listed_once() {
        let with = |reason: &str| UsageEntry {
            reason: Some(reason.into()),
            ..UsageEntry::default()
        };
        assert!(validate_entry(&with(&"é".repeat(200))).is_ok());
        for bad in ["", "  ", "two\nlines", "tab\there", &"x".repeat(201)] {
            assert!(validate_entry(&with(bad)).is_err(), "{bad:?}");
        }

        let dir = tempfile::tempdir().unwrap();
        for reason in [" qa failed twice ", "qa failed twice", "data migration"] {
            record_usage(dir.path(), "T001", with(reason)).unwrap();
        }
        let summary = record_usage(dir.path(), "T001", UsageEntry::default()).unwrap();
        assert_eq!(summary.reasons, ["qa failed twice", "data migration"]);

        // Records written before the field existed still load.
        let path = dir.path().join(USAGE_DIR).join("T001.json");
        let mut old: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        old.as_object_mut().unwrap().remove("reasons");
        for entry in old["entries"].as_array_mut().unwrap() {
            entry.as_object_mut().unwrap().remove("reason");
        }
        fs::write(&path, old.to_string()).unwrap();
        let loaded = load_task_usage(dir.path(), "T001").unwrap().unwrap();
        assert!(loaded.reasons.is_empty());
    }

    #[test]
    fn run_partial_keeps_task_subtotals() {
        // Task A is fully known (100), task B is partial (50 from 1 of 2 entries), task C reports nothing.
        let a = TaskUsageSummary::from(&rec(vec![entry(Some("m"), Some(100), None)]));
        let b = TaskUsageSummary::from(&rec(vec![
            entry(Some("m"), Some(50), None),
            entry(Some("m"), None, None),
        ]));
        let c = TaskUsageSummary::from(&rec(vec![entry(Some("m"), None, None)]));
        let mut partial = BTreeMap::new();
        fold_task_partials(&[&a, &b, &c], &mut partial);
        let p = &partial["input_tokens"];
        assert_eq!((p.subtotal, p.reporting, p.total), (150.0, 1, 3));
        // all tasks fully known: no run-level partial
        let mut none = BTreeMap::new();
        fold_task_partials(&[&a], &mut none);
        assert!(none.is_empty());
    }
}
