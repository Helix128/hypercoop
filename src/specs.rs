use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::Diagnostic;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskClass {
    #[default]
    Impl,
    Research,
}

impl TaskClass {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "impl" => Some(Self::Impl),
            "research" | "read-only" => Some(Self::Research),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Impl => "impl",
            Self::Research => "research",
        }
    }
}

impl std::fmt::Display for TaskClass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub description: String,
    pub completed: bool,
    pub dependencies: Vec<String>,
    pub acceptance: Vec<String>,
    pub files: Vec<String>,
    pub class: TaskClass,
    pub subtasks: Vec<String>,
    pub milestone: Option<String>,
    pub boost: Option<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct WaveSelection<'a> {
    pub ready: Vec<&'a Task>,
    pub deferred_conflicts: Vec<(&'a Task, String)>,
}

pub(crate) fn numbered_id(value: &str, prefix: &str) -> bool {
    value
        .strip_prefix(prefix)
        .is_some_and(|digits| digits.len() == 3 && digits.bytes().all(|byte| byte.is_ascii_digit()))
}

pub fn parse_task<'a>(file: &'a str, line: usize, source: &'a str) -> Result<Task, Diagnostic<'a>> {
    let error = |message: &str| Diagnostic {
        file,
        line,
        message: message.into(),
    };
    let source = source.trim();
    let (completed, fields) = if let Some(rest) = source.strip_prefix("- [ ] ") {
        (false, rest)
    } else {
        let rest = source
            .strip_prefix("- [x] ")
            .or_else(|| source.strip_prefix("- [X] "))
            .ok_or_else(|| error("expected a task checkbox"))?;
        (true, rest)
    };
    let (summary, fields) = fields
        .split_once('|')
        .ok_or_else(|| error("missing depends field"))?;
    let (id, summary) = summary
        .split_at_checked(4)
        .filter(|(id, _)| numbered_id(id, "T"))
        .ok_or_else(|| error("expected an ID such as T001"))?;
    let description = summary
        .trim_start()
        .strip_prefix([':', '-', '—'])
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| error("missing separator or description"))?;
    let (dependencies, rest) = fields
        .split_once('|')
        .ok_or_else(|| error("missing accepts field"))?;
    let dependencies = dependencies
        .trim()
        .strip_prefix("depends:")
        .map(str::trim)
        .ok_or_else(|| error("expected depends:"))?;
    let dependencies: Vec<_> = if dependencies == "-" {
        Vec::new()
    } else {
        dependencies.split(',').map(str::trim).collect()
    };
    if dependencies.iter().any(|id| !numbered_id(id, "T")) {
        return Err(error("invalid dependency, use IDs such as T001 or -"));
    }
    let mut parts = rest.split('|');
    let acceptance = parts.next().expect("split always yields first item");
    let acceptance: Vec<_> = acceptance
        .trim()
        .strip_prefix("accepts:")
        .ok_or_else(|| error("expected accepts:"))?
        .split(',')
        .map(str::trim)
        .collect();
    if acceptance.iter().any(|id| !numbered_id(id, "AC-")) {
        return Err(error("invalid criterion, use IDs such as AC-001"));
    }

    let mut files: Option<Vec<String>> = None;
    let mut class: Option<TaskClass> = None;
    let mut subtasks: Option<Vec<String>> = None;
    let mut milestone: Option<String> = None;
    let mut boost: Option<u8> = None;
    for field in parts {
        let trimmed = field.trim();
        if let Some(raw) = trimmed.strip_prefix("files:") {
            if files.is_some() {
                return Err(error("duplicate files field"));
            }
            let raw = raw.trim();
            let parsed = if raw == "-" {
                Vec::new()
            } else {
                raw.split(',')
                    .map(|entry| normalize_file_path(entry).map_err(error))
                    .collect::<Result<Vec<_>, _>>()?
            };
            files = Some(parsed);
        } else if let Some(raw) = trimmed.strip_prefix("class:") {
            if class.is_some() {
                return Err(error("duplicate class field"));
            }
            let parsed = TaskClass::parse(raw.trim())
                .ok_or_else(|| error("invalid class, expected impl, research, or read-only"))?;
            class = Some(parsed);
        } else if let Some(raw) = trimmed.strip_prefix("subtasks:") {
            if subtasks.is_some() {
                return Err(error("duplicate subtasks field"));
            }
            subtasks = Some(parse_subtasks(raw.trim()).map_err(error)?);
        } else if let Some(raw) = trimmed.strip_prefix("milestone:") {
            if milestone.is_some() {
                return Err(error("duplicate milestone field"));
            }
            let raw = raw.trim();
            if raw.is_empty() || raw.chars().any(char::is_control) {
                return Err(error("invalid milestone, expected a non-empty name"));
            }
            milestone = Some(raw.to_owned());
        } else if let Some(raw) = trimmed.strip_prefix("boost:") {
            if boost.is_some() {
                return Err(error("duplicate boost field"));
            }
            boost = Some(
                raw.trim()
                    .parse::<u8>()
                    .ok()
                    .filter(|n| (1..=3).contains(n))
                    .ok_or_else(|| error("invalid boost, expected an integer from 1 to 3"))?,
            );
        } else {
            return Err(error(
                "unexpected field; expected files:, class:, subtasks:, milestone:, or boost:",
            ));
        }
    }
    let class = class.unwrap_or_default();
    if boost.is_some() && class == TaskClass::Research {
        return Err(error(
            "boost is not allowed on research or read-only tasks",
        ));
    }

    Ok(Task {
        id: id.into(),
        description: description.into(),
        completed,
        dependencies: dependencies.into_iter().map(String::from).collect(),
        acceptance: acceptance.into_iter().map(String::from).collect(),
        files: files.unwrap_or_default(),
        class,
        subtasks: subtasks.unwrap_or_default(),
        milestone,
        boost,
    })
}

fn parse_subtasks(raw: &str) -> Result<Vec<String>, &'static str> {
    if raw == "-" {
        return Ok(Vec::new());
    }
    let entries: Vec<_> = raw.split(';').map(str::trim).collect();
    if entries.len() > 20 {
        return Err("too many subtasks, at most 20");
    }
    for entry in &entries {
        if entry.is_empty() {
            return Err("empty subtask entry");
        }
        if entry.chars().count() > 200 {
            return Err("subtask too long, at most 200 characters");
        }
        if entry.chars().any(char::is_control) {
            return Err("subtask contains a control character");
        }
    }
    Ok(entries.into_iter().map(String::from).collect())
}

fn normalize_file_path(raw: &str) -> Result<String, &'static str> {
    let replaced = raw.trim().replace('\\', "/");
    if is_absolute_path(&replaced) {
        return Err("invalid file path: absolute paths are not allowed");
    }
    let mut path = replaced.as_str();
    while let Some(rest) = path.strip_prefix("./") {
        path = rest;
    }
    let path = path.trim_end_matches('/');
    if path.is_empty() || path == "." {
        return Err("invalid file path: empty entry");
    }
    if is_absolute_path(path) {
        return Err("invalid file path: absolute paths are not allowed");
    }
    if path.split('/').any(|segment| segment == "..") {
        return Err("invalid file path: '..' components are not allowed");
    }
    Ok(path.to_owned())
}

fn is_absolute_path(path: &str) -> bool {
    if path.starts_with('/') {
        return true;
    }
    matches!(
        path.as_bytes().get(..2),
        Some([drive, b':']) if drive.is_ascii_alphabetic()
    )
}

pub fn files_overlap(a: &[String], b: &[String]) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    a.iter().any(|p| {
        b.iter().any(|q| {
            p == q
                || (p.starts_with(q.as_str()) && p.as_bytes().get(q.len()) == Some(&b'/'))
                || (q.starts_with(p.as_str()) && q.as_bytes().get(p.len()) == Some(&b'/'))
        })
    })
}

pub fn tasks_conflict_for_class(a: &Task, b: &Task) -> bool {
    if a.class == TaskClass::Research || b.class == TaskClass::Research {
        return false;
    }
    if a.files.is_empty() || b.files.is_empty() {
        return true;
    }
    files_overlap(&a.files, &b.files)
}

pub fn critical_path_len(tasks: &[Task]) -> Result<usize, Vec<String>> {
    let waves = compute_waves(tasks)?;
    let index_by_id: HashMap<&str, usize> = tasks
        .iter()
        .enumerate()
        .map(|(index, task)| (task.id.as_str(), index))
        .collect();
    let mut depth = vec![0usize; tasks.len()];
    let mut max_depth = 0usize;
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
            depth[idx] = best_dep + 1;
            max_depth = max_depth.max(depth[idx]);
        }
    }
    Ok(max_depth)
}

pub fn next_eligible_task(tasks: &[Task]) -> Option<&Task> {
    let completed = completed_task_ids(tasks);
    tasks.iter().find(|task| {
        !task.completed
            && task
                .dependencies
                .iter()
                .all(|id| completed.contains(id.as_str()))
    })
}

pub fn ready_tasks<'a>(tasks: &'a [Task], active_ids: &HashSet<&str>) -> Vec<&'a Task> {
    let completed = completed_task_ids(tasks);
    tasks
        .iter()
        .filter(|task| {
            !task.completed
                && !active_ids.contains(task.id.as_str())
                && task
                    .dependencies
                    .iter()
                    .all(|id| completed.contains(id.as_str()))
        })
        .collect()
}

pub fn select_parallel_batch<'a>(
    tasks: &'a [Task],
    active_tasks: &[&Task],
    max_parallel: usize,
) -> WaveSelection<'a> {
    let active_ids: HashSet<&str> = active_tasks.iter().map(|task| task.id.as_str()).collect();
    let candidates = ready_tasks(tasks, &active_ids);
    let mut ready: Vec<&'a Task> = Vec::new();
    let mut deferred_conflicts = Vec::new();
    for task in candidates {
        if ready.len() >= max_parallel {
            break;
        }
        if let Some(conflict) = active_tasks
            .iter()
            .copied()
            .chain(ready.iter().copied())
            .find(|other| files_overlap(&task.files, &other.files))
        {
            deferred_conflicts.push((task, conflict.id.clone()));
        } else {
            ready.push(task);
        }
    }
    WaveSelection {
        ready,
        deferred_conflicts,
    }
}

pub fn compute_waves(tasks: &[Task]) -> Result<Vec<Vec<&Task>>, Vec<String>> {
    let n = tasks.len();
    let mut index_by_id = HashMap::with_capacity(n);
    for (index, task) in tasks.iter().enumerate() {
        index_by_id.entry(task.id.as_str()).or_insert(index);
    }

    let mut in_degree = vec![0usize; n];
    let mut dependents = vec![Vec::new(); n];
    for (index, task) in tasks.iter().enumerate() {
        let mut seen_deps = HashSet::new();
        for dep in &task.dependencies {
            if let Some(&dep_index) = index_by_id.get(dep.as_str())
                && seen_deps.insert(dep_index)
            {
                in_degree[index] += 1;
                dependents[dep_index].push(index);
            }
        }
    }

    let mut placed = vec![false; n];
    let mut placed_count = 0usize;
    let mut waves = Vec::new();
    loop {
        let wave_indices: Vec<usize> = (0..n)
            .filter(|&index| !placed[index] && in_degree[index] == 0)
            .collect();
        if wave_indices.is_empty() {
            if placed_count == n {
                return Ok(waves);
            }
            let cycle_ids = (0..n)
                .filter(|&index| !placed[index])
                .map(|index| tasks[index].id.clone())
                .collect();
            return Err(cycle_ids);
        }
        for &index in &wave_indices {
            placed[index] = true;
            for &dependent in &dependents[index] {
                in_degree[dependent] -= 1;
            }
        }
        placed_count += wave_indices.len();
        waves.push(
            wave_indices
                .into_iter()
                .map(|index| &tasks[index])
                .collect(),
        );
    }
}

fn completed_task_ids(tasks: &[Task]) -> HashSet<&str> {
    tasks
        .iter()
        .filter(|task| task.completed)
        .map(|task| task.id.as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_task(id: &str, completed: bool, dependencies: &[&str], files: &[&str]) -> Task {
        Task {
            id: id.into(),
            description: format!("Task {id}"),
            completed,
            dependencies: dependencies.iter().map(|&s| s.into()).collect(),
            acceptance: vec!["AC-001".into()],
            files: files.iter().map(|&s| s.into()).collect(),
            class: TaskClass::Impl,
            subtasks: Vec::new(),
            milestone: None,
            boost: None,
        }
    }

    #[test]
    fn accepts_all_separators_and_windows_line_endings() {
        for separator in [":", "-", "—"] {
            let line =
                format!("- [x] T002 {separator} description | depends: T001 | accepts: AC-001\r\n");
            let task = parse_task("docs/TASKS.md", 7, &line).unwrap();
            assert_eq!(
                task,
                Task {
                    id: "T002".into(),
                    description: "description".into(),
                    completed: true,
                    dependencies: vec!["T001".into()],
                    acceptance: vec!["AC-001".into()],
                    files: Vec::new(),
                    class: TaskClass::Impl,
                    subtasks: Vec::new(),
                    milestone: None,
                    boost: None,
                }
            );
        }
        let task = parse_task(
            "docs/TASKS.md",
            7,
            "- [ ] T001: description | depends: - | accepts: AC-001",
        )
        .unwrap();
        assert!(!task.completed);
        assert!(task.dependencies.is_empty());
        assert!(task.files.is_empty());
    }

    #[test]
    fn parses_and_normalizes_optional_files_field() {
        let task = parse_task(
            "docs/TASKS.md",
            3,
            "- [ ] T001: Build | depends: - | accepts: AC-001 | files: ./src\\config.rs, ./src/specs/, tests/cli.rs",
        )
        .unwrap();
        assert_eq!(
            task.files,
            vec!["src/config.rs", "src/specs", "tests/cli.rs"]
        );

        let dash = parse_task(
            "docs/TASKS.md",
            4,
            "- [ ] T002: Docs | depends: T001 | accepts: AC-001 | files: -",
        )
        .unwrap();
        assert!(dash.files.is_empty());
    }

    #[test]
    fn rejects_invalid_files_and_extra_fields() {
        for invalid in [
            "- [ ] T001: x | depends: - | accepts: AC-001 | files: ",
            "- [ ] T001: x | depends: - | accepts: AC-001 | files: a.rs, ",
            "- [ ] T001: x | depends: - | accepts: AC-001 | files: /etc/passwd",
            "- [ ] T001: x | depends: - | accepts: AC-001 | files: C:\\repo\\a.rs",
            "- [ ] T001: x | depends: - | accepts: AC-001 | files: ../secret.rs",
            "- [ ] T001: x | depends: - | accepts: AC-001 | files: src/../secret.rs",
            "- [ ] T001: x | depends: - | accepts: AC-001 | files: ./",
            "- [ ] T001: x | depends: - | accepts: AC-001 | scope: src/a.rs",
            "- [ ] T001: x | depends: - | accepts: AC-001 | files: a.rs | extra: bar",
        ] {
            assert!(
                parse_task("docs/TASKS.md", 5, invalid).is_err(),
                "expected error for: {invalid}"
            );
        }
    }

    #[test]
    fn reports_the_exact_file_and_line() {
        for invalid in [
            "- [ ] T001: x | depends: - | accepts: AC-",
            "- [ ] T001 x | depends: - | accepts: AC-001",
            "- [ ] T001: x | depends: Tbroken | accepts: AC-001",
            "- [ ] T🦀: x | depends: - | accepts: AC-001",
        ] {
            let error = parse_task("docs/TASKS.md", 9, invalid).unwrap_err();
            assert!(error.to_string().starts_with("docs/TASKS.md:9: "));
        }
    }

    #[test]
    fn files_overlap_checks_exact_and_directory_prefixes() {
        let empty: Vec<String> = Vec::new();
        let src_a = vec!["src/a.rs".to_owned()];
        let src_ab = vec!["src/a.rs.bak".to_owned()];
        let src_dir = vec!["src".to_owned()];
        let src_sub = vec!["src/sub/mod.rs".to_owned()];
        let docs = vec!["docs/PRD.md".to_owned()];

        assert!(!files_overlap(&empty, &src_a));
        assert!(!files_overlap(&src_a, &empty));
        assert!(files_overlap(&src_a, &src_a));
        assert!(files_overlap(&src_dir, &src_sub));
        assert!(files_overlap(&src_sub, &src_dir));
        assert!(!files_overlap(&src_a, &src_ab));
        assert!(!files_overlap(&src_a, &docs));
    }

    #[test]
    fn next_eligible_task_supports_forward_dependencies() {
        let tasks = vec![
            make_task("T001", false, &["T002"], &[]),
            make_task("T002", true, &[], &[]),
        ];
        assert_eq!(next_eligible_task(&tasks).unwrap().id, "T001");

        let blocked = vec![
            make_task("T001", false, &["T002"], &[]),
            make_task("T002", false, &[], &[]),
        ];
        assert_eq!(next_eligible_task(&blocked).unwrap().id, "T002");
    }

    #[test]
    fn ready_tasks_and_select_parallel_batch_respect_active_and_file_conflicts() {
        let t1 = make_task("T001", false, &[], &["src/a.rs"]);
        let t2 = make_task("T002", false, &[], &["src/b.rs"]);
        let t3 = make_task("T003", false, &[], &["src/a.rs"]);
        let t4 = make_task("T004", false, &["T005"], &["src/c.rs"]);
        let t5 = make_task("T005", true, &[], &["src/d.rs"]);
        let t6 = make_task("T006", false, &["T001"], &["src/e.rs"]);
        let tasks = vec![t1, t2, t3, t4, t5, t6];

        let mut active_ids = HashSet::new();
        active_ids.insert("T002");
        let ready = ready_tasks(&tasks, &active_ids);
        let ready_ids: Vec<_> = ready.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ready_ids, vec!["T001", "T003", "T004"]);

        let active_refs = vec![&tasks[1]]; // T002 on src/b.rs
        let batch = select_parallel_batch(&tasks, &active_refs, 2);
        let selected_ids: Vec<_> = batch.ready.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(selected_ids, vec!["T001", "T004"]);
        assert_eq!(batch.deferred_conflicts.len(), 1);
        assert_eq!(batch.deferred_conflicts[0].0.id, "T003");
        assert_eq!(batch.deferred_conflicts[0].1, "T001");
    }

    #[test]
    fn select_parallel_batch_conflicts_against_active_tasks_and_allows_empty_files() {
        let t1 = make_task("T001", false, &[], &["src"]);
        let t2 = make_task("T002", false, &[], &["src/lib.rs"]);
        let t3 = make_task("T003", false, &[], &[]);
        let t4 = make_task("T004", false, &[], &[]);
        let tasks = vec![t1, t2, t3, t4];

        let active = vec![&tasks[0]]; // T001 on src
        let batch = select_parallel_batch(&tasks, &active, 4);
        let selected_ids: Vec<_> = batch.ready.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(selected_ids, vec!["T003", "T004"]);
        assert_eq!(batch.deferred_conflicts, vec![(&tasks[1], "T001".into())]);
    }

    #[test]
    fn compute_waves_groups_topologically_and_detects_cycles() {
        let tasks = vec![
            make_task("T001", false, &["T003"], &[]),
            make_task("T002", false, &[], &[]),
            make_task("T003", false, &["T002"], &[]),
            make_task("T004", false, &[], &[]),
        ];
        let waves = compute_waves(&tasks).unwrap();
        let wave_ids: Vec<Vec<&str>> = waves
            .into_iter()
            .map(|wave| wave.into_iter().map(|t| t.id.as_str()).collect())
            .collect();
        assert_eq!(
            wave_ids,
            vec![vec!["T002", "T004"], vec!["T003"], vec!["T001"]]
        );

        let cyclic = vec![
            make_task("T001", false, &[], &[]),
            make_task("T002", false, &["T003"], &[]),
            make_task("T003", false, &["T002"], &[]),
        ];
        assert_eq!(
            compute_waves(&cyclic).unwrap_err(),
            vec!["T002".to_owned(), "T003".to_owned()]
        );
    }

    fn row(extra: &str) -> String {
        format!("- [ ] T001: d | depends: - | accepts: AC-001{extra}")
    }

    #[test]
    fn parses_subtasks_field() {
        let t = parse_task("f", 1, &row(" | subtasks:  a ; b c ")).unwrap();
        assert_eq!(t.subtasks, vec!["a", "b c"]);
        let t = parse_task("f", 1, &row(" | subtasks: x | files: a.rs | class: impl")).unwrap();
        assert_eq!((t.subtasks.len(), t.files.len()), (1, 1));
        for extra in [" | subtasks: -", " | files: -", ""] {
            assert!(parse_task("f", 1, &row(extra)).unwrap().subtasks.is_empty());
        }
    }

    #[test]
    fn rejects_invalid_subtasks() {
        let twenty_one = vec!["a"; 21].join(";");
        let long = "x".repeat(201);
        for bad in [
            twenty_one.as_str(),
            long.as_str(),
            "a;;b",
            "a;",
            "",
            "a\u{7}b",
        ] {
            let line = row(&format!(" | subtasks: {bad}"));
            assert!(parse_task("f", 1, &line).is_err(), "{bad:?}");
        }
        let ok = vec!["a"; 20].join(";");
        assert!(parse_task("f", 1, &row(&format!(" | subtasks: {ok}"))).is_ok());
        assert!(parse_task("f", 1, &row(&format!(" | subtasks: {}", "x".repeat(200)))).is_ok());
        let line = row(" | subtasks: a | subtasks: b");
        let dup = parse_task("f", 1, &line).unwrap_err();
        assert!(dup.message.contains("duplicate subtasks"));
    }
}
