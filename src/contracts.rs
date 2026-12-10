use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fs, io,
    path::Path,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    Diagnostic,
    specs::{Task, numbered_id, parse_task},
};

pub const PATHS: [&str; 3] = ["docs/PRD.md", "docs/ARCHITECTURE.md", "docs/TASKS.md"];
pub const APPROVAL_PATH: &str = ".hypercoop/approval.toml";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Hashes {
    pub prd: String,
    pub architecture: String,
    pub tasks: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalRecord {
    pub schema_version: u32,
    pub approved_by: String,
    pub hashes: Hashes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalState {
    Approved,
    Missing,
    Stale,
    Invalid,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct CriterionSpec {
    pub id: String,
    pub description: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Inspection {
    pub absent: bool,
    pub errors: Vec<Diagnostic<'static>>,
    pub io_error: bool,
    pub hashes: Option<Hashes>,
    pub tasks: Vec<Task>,
}

struct Section {
    title: String,
    line: usize,
    lines: Vec<(usize, String)>,
    has_code: bool,
}

pub struct Review<'a> {
    pub errors: Vec<Diagnostic<'a>>,
    pub task_lines: Vec<usize>,
    pub tasks: Vec<Task>,
}

pub fn review(documents: [Option<&str>; 3]) -> Review<'static> {
    let mut errors = Vec::new();
    let mut criteria = BTreeMap::new();
    let mut task_lines = Vec::new();
    let mut tasks = Vec::new();
    for (index, file) in PATHS.into_iter().enumerate() {
        let Some(source) = documents[index] else {
            continue;
        };
        let template = crate::blueprints::EMBEDDED
            .iter()
            .find(|(path, _)| *path == file)
            .unwrap();
        let blueprint =
            crate::blueprints::parse(template.0, template.1).expect("invalid embedded template");
        let crate::blueprints::Metadata::Spec {
            required_sections, ..
        } = blueprint.metadata
        else {
            unreachable!()
        };

        let sections = sections(source);
        let mut seen = HashSet::new();
        let mut last = None;
        for section in &sections {
            let Some(position) = required_sections
                .iter()
                .position(|title| title == &section.title)
            else {
                continue;
            };
            if !seen.insert(position) {
                report(
                    &mut errors,
                    file,
                    section.line,
                    format!("duplicate heading: {}", section.title),
                );
            } else if last.is_some_and(|previous| position < previous) {
                report(
                    &mut errors,
                    file,
                    section.line,
                    format!("heading out of order: {}", section.title),
                );
            } else {
                last = Some(position);
            }

            if !(section.has_code && index != 2)
                && !section.lines.iter().any(|(_, text)| meaningful(text))
            {
                report(
                    &mut errors,
                    file,
                    section.line,
                    format!("empty section: {}", section.title),
                );
            }
            match (index, section.title.as_str()) {
                (0, "Acceptance Criteria") => {
                    let mut found = false;
                    for (line, text) in &section.lines {
                        if let Some(id) = criterion(text) {
                            found = true;
                            if let std::collections::btree_map::Entry::Vacant(entry) =
                                criteria.entry(id.to_owned())
                            {
                                entry.insert(*line);
                            } else {
                                report(
                                    &mut errors,
                                    file,
                                    *line,
                                    format!("duplicate criterion: {id}"),
                                );
                            }
                        }
                    }
                    if !found {
                        report(
                            &mut errors,
                            file,
                            section.line,
                            "at least one AC-XXX criterion is required",
                        );
                    }
                }
                (2, "Tasks") => {
                    check_tasks(section, &criteria, &mut task_lines, &mut tasks, &mut errors)
                }
                _ => {}
            }
        }
        for (index, title) in required_sections.iter().enumerate() {
            if !seen.contains(&index) {
                report(&mut errors, file, 1, format!("missing H2 heading: {title}"));
            }
        }
    }

    if documents[0].is_some() && !tasks.is_empty() {
        let covered: HashSet<&str> = tasks
            .iter()
            .flat_map(|task| task.acceptance.iter().map(String::as_str))
            .collect();
        for (id, line) in &criteria {
            if !covered.contains(id.as_str()) {
                report(
                    &mut errors,
                    PATHS[0],
                    *line,
                    format!("criterion {id} is not covered by any task"),
                );
            }
        }
    }

    Review {
        errors,
        task_lines,
        tasks,
    }
}

pub fn inspect_project(root: &Path) -> Inspection {
    let mut io_error = false;
    let mut errors = Vec::new();
    let documents = PATHS.map(|file| match fs::read_to_string(root.join(file)) {
        Ok(document) => Some(document),
        Err(error) => {
            let message = if error.kind() == io::ErrorKind::NotFound {
                "missing contract".into()
            } else {
                io_error = true;
                error.to_string()
            };
            errors.push(Diagnostic {
                file,
                line: 1,
                message,
            });
            None
        }
    });

    let review = review(documents.each_ref().map(Option::as_deref));
    errors.extend(review.errors);
    let absent = documents.iter().all(Option::is_none) && !io_error;
    let hashes = match documents {
        [Some(prd), Some(architecture), Some(tasks)] if errors.is_empty() => Some(Hashes {
            prd: hash_contract(&prd, &[]),
            architecture: hash_contract(&architecture, &[]),
            tasks: hash_contract(&tasks, &review.task_lines),
        }),
        _ => None,
    };
    Inspection {
        absent,
        errors,
        io_error,
        hashes,
        tasks: review.tasks,
    }
}

pub fn approval_state(root: &Path, hashes: &Hashes) -> io::Result<ApprovalState> {
    let source = match fs::read_to_string(root.join(APPROVAL_PATH)) {
        Ok(source) => source,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(ApprovalState::Missing),
        Err(error) => {
            return Err(io::Error::new(
                error.kind(),
                format!("{APPROVAL_PATH}:1: {error}"),
            ));
        }
    };
    Ok(match toml::from_str::<ApprovalRecord>(&source) {
        Ok(approval) if approval.schema_version == 1 && !approval.approved_by.trim().is_empty() => {
            if &approval.hashes == hashes {
                ApprovalState::Approved
            } else {
                ApprovalState::Stale
            }
        }
        _ => ApprovalState::Invalid,
    })
}

pub fn hash_contract(source: &str, task_lines: &[usize]) -> String {
    let normalized = source.replace("\r\n", "\n");
    let mut hasher = Sha256::new();
    let mut task_lines = task_lines.iter().copied().peekable();
    for (index, line) in normalized.split_inclusive('\n').enumerate() {
        if task_lines.next_if_eq(&(index + 1)).is_some() {
            let text = line.trim_start_matches([' ', '\t']);
            if let Some(rest) = text
                .strip_prefix("- [x]")
                .or_else(|| text.strip_prefix("- [X]"))
            {
                hasher.update(&line.as_bytes()[..line.len() - text.len()]);
                hasher.update(b"- [ ]");
                hasher.update(rest);
                continue;
            }
        }
        hasher.update(line);
    }
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(64);
    for byte in hasher.finalize() {
        write!(hex, "{byte:02x}").unwrap();
    }
    hex
}

pub fn mark_task_completed_in_source(source: &str, task_id: &str) -> Result<String, String> {
    let bom_len = source.len() - source.trim_start_matches('\u{feff}').len();
    let mut scanner = MarkdownScanner::default();
    let mut in_tasks = false;
    let mut offset = bom_len;

    for (index, raw_with_ending) in source[bom_len..].split_inclusive('\n').enumerate() {
        let line_num = index + 1;
        let line_start = offset;
        offset += raw_with_ending.len();
        let raw_no_nl = raw_with_ending
            .strip_suffix("\r\n")
            .or_else(|| raw_with_ending.strip_suffix('\n'))
            .unwrap_or(raw_with_ending);

        match scanner.scan_line(raw_no_nl) {
            LineEvent::Heading { title } => {
                in_tasks = title == "Tasks";
            }
            LineEvent::Content { text } if in_tasks => {
                if !text.trim_start().starts_with("- [") {
                    continue;
                }
                let Ok(task) = parse_task(PATHS[2], line_num, &text) else {
                    continue;
                };
                if task.id != task_id {
                    continue;
                }
                if task.completed {
                    return Err(format!("task {task_id} is already completed"));
                }
                let trimmed = raw_no_nl.trim_start();
                let indent = raw_no_nl.len() - trimmed.len();
                if !trimmed.starts_with("- [ ] ") {
                    return Err(format!(
                        "task {task_id} checkbox could not be located on line {line_num}"
                    ));
                }
                let mut updated = String::with_capacity(source.len());
                updated.push_str(&source[..line_start + indent]);
                updated.push_str("- [x] ");
                updated.push_str(&source[line_start + indent + 6..]);
                return Ok(updated);
            }
            _ => {}
        }
    }

    Err(format!("task {task_id} not found"))
}

fn report(
    errors: &mut Vec<Diagnostic<'static>>,
    file: &'static str,
    line: usize,
    message: impl Into<String>,
) {
    errors.push(Diagnostic {
        file,
        line,
        message: message.into(),
    });
}

fn check_tasks(
    section: &Section,
    criteria: &BTreeMap<String, usize>,
    lines: &mut Vec<usize>,
    tasks: &mut Vec<Task>,
    errors: &mut Vec<Diagnostic<'static>>,
) {
    let file = PATHS[2];
    let mut seen: HashSet<_> = tasks.iter().map(|task| task.id.clone()).collect();
    let mut parsed_rows: Vec<(usize, String, Vec<String>)> = Vec::new();
    let mut unique_lines: Vec<usize> = Vec::new();
    let start_index = tasks.len();

    // Pass 1: parse tasks, check descriptions, duplicate IDs, and PRD criteria.
    for (line, text) in &section.lines {
        if !text.trim_start().starts_with("- [") {
            let justification = text.trim().to_lowercase();
            let justified = ["not applicable:", "not applicable because "]
                .iter()
                .any(|prefix| justification.strip_prefix(prefix).is_some_and(meaningful));
            if meaningful(text) && !justified {
                report(
                    errors,
                    file,
                    *line,
                    "expected a task with a checkbox and a TXXX ID",
                );
            }
            continue;
        }
        let task = match parse_task(file, *line, text) {
            Ok(task) => task,
            Err(error) => {
                report(errors, file, *line, error.message);
                continue;
            }
        };
        lines.push(*line);
        if !meaningful(&task.description) {
            report(
                errors,
                file,
                *line,
                "the task requires a concrete description",
            );
        }
        for id in &task.acceptance {
            if !criteria.contains_key(id) {
                report(
                    errors,
                    file,
                    *line,
                    format!("criterion {id} is not declared in the PRD"),
                );
            }
        }
        let is_unique = seen.insert(task.id.clone());
        if !is_unique {
            report(errors, file, *line, format!("duplicate task: {}", task.id));
        }
        parsed_rows.push((*line, task.id.clone(), task.dependencies.clone()));
        if is_unique {
            unique_lines.push(*line);
            tasks.push(task);
        }
    }

    // Pass 2: validate self/undefined dependencies (allowing forward references) and cycles.
    for (line, task_id, dependencies) in &parsed_rows {
        for dependency in dependencies {
            if dependency == task_id {
                report(
                    errors,
                    file,
                    *line,
                    format!("self-dependency: {dependency}"),
                );
            } else if !seen.contains(dependency) {
                report(
                    errors,
                    file,
                    *line,
                    format!("dependency {dependency} is not defined"),
                );
            }
        }
    }

    report_task_cycles(file, &tasks[start_index..], &unique_lines, errors);
}

fn report_task_cycles(
    file: &'static str,
    tasks: &[Task],
    task_lines: &[usize],
    errors: &mut Vec<Diagnostic<'static>>,
) {
    let n = tasks.len();
    if n == 0 {
        return;
    }

    let index_by_id: HashMap<&str, usize> = tasks
        .iter()
        .enumerate()
        .map(|(index, task)| (task.id.as_str(), index))
        .collect();

    let mut in_degree = vec![0usize; n];
    let mut dependents = vec![Vec::new(); n];
    let mut deps_of = vec![Vec::new(); n];
    for (index, task) in tasks.iter().enumerate() {
        let mut seen_deps = HashSet::new();
        for dep in &task.dependencies {
            if dep == &task.id {
                continue;
            }
            if let Some(&dep_index) = index_by_id.get(dep.as_str())
                && seen_deps.insert(dep_index)
            {
                in_degree[index] += 1;
                dependents[dep_index].push(index);
                deps_of[index].push(dep_index);
            }
        }
    }

    let mut eliminated = vec![false; n];
    let mut queue: VecDeque<usize> = (0..n).filter(|&i| in_degree[i] == 0).collect();
    while let Some(node) = queue.pop_front() {
        eliminated[node] = true;
        for &dependent in &dependents[node] {
            in_degree[dependent] -= 1;
            if in_degree[dependent] == 0 {
                queue.push_back(dependent);
            }
        }
    }

    // Peel nodes with no remaining dependents so downstream tasks blocked by a cycle are not blamed.
    let mut out_degree = vec![0usize; n];
    for i in 0..n {
        if !eliminated[i] {
            out_degree[i] = dependents[i].iter().filter(|&&d| !eliminated[d]).count();
            if out_degree[i] == 0 {
                queue.push_back(i);
            }
        }
    }
    while let Some(node) = queue.pop_front() {
        if eliminated[node] {
            continue;
        }
        eliminated[node] = true;
        for &dep in &deps_of[node] {
            if !eliminated[dep] {
                out_degree[dep] -= 1;
                if out_degree[dep] == 0 {
                    queue.push_back(dep);
                }
            }
        }
    }

    let cyclic_ids: HashSet<&str> = (0..n)
        .filter(|&i| !eliminated[i])
        .map(|i| tasks[i].id.as_str())
        .collect();
    if cyclic_ids.is_empty() {
        return;
    }

    for (index, task) in tasks.iter().enumerate() {
        if eliminated[index] {
            continue;
        }
        for dep in &task.dependencies {
            if dep != &task.id && cyclic_ids.contains(dep.as_str()) {
                report(
                    errors,
                    file,
                    task_lines[index],
                    format!("dependency {dep} creates a cycle"),
                );
            }
        }
    }
}

fn list_item(text: &str) -> &str {
    let text = text.trim();
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = text.strip_prefix(marker) {
            return rest.trim_start();
        }
    }
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0
        && let Some(rest) = text[digits..]
            .strip_prefix(". ")
            .or_else(|| text[digits..].strip_prefix(") "))
    {
        return rest.trim_start();
    }
    text
}

pub fn extract_criteria_from_source(prd_source: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for section in sections(prd_source) {
        if section.title == "Acceptance Criteria" {
            for (_, text) in &section.lines {
                if let Some((id, desc)) = criterion_with_description(text) {
                    map.entry(id).or_insert(desc);
                }
            }
        }
    }
    map
}

pub fn load_criteria(root: &Path) -> Result<BTreeMap<String, String>, String> {
    let path = root.join(PATHS[0]);
    let source = fs::read_to_string(&path).map_err(|err| format!("{}: {err}", PATHS[0]))?;
    Ok(extract_criteria_from_source(&source))
}

pub fn resolve_criteria(root: &Path, ids: &[String]) -> Result<Vec<CriterionSpec>, String> {
    let map = load_criteria(root)?;
    Ok(ids
        .iter()
        .map(|id| CriterionSpec {
            id: id.clone(),
            description: map.get(id).cloned().unwrap_or_default(),
        })
        .collect())
}

fn criterion(text: &str) -> Option<&str> {
    let text = text.trim_start_matches('#').trim_start();
    let text = list_item(text).trim_start_matches(['`', '*', '_']);
    let (id, rest) = text.split_at_checked(6)?;
    (numbered_id(id, "AC-") && !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        .then_some(id)
}

fn criterion_with_description(text: &str) -> Option<(String, String)> {
    let text = text.trim_start_matches('#').trim_start();
    let text = list_item(text).trim_start_matches(['`', '*', '_']);
    let (id, rest) = text.split_at_checked(6)?;
    if !numbered_id(id, "AC-") || rest.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let cleaned = rest
        .trim_start_matches(['`', '*', '_'])
        .trim_start()
        .trim_start_matches([':', '-', '—', '–'])
        .trim();
    Some((id.to_owned(), cleaned.to_owned()))
}

fn meaningful(text: &str) -> bool {
    let text = list_item(text);
    if (text.starts_with("{{") && text.ends_with("}}"))
        || (text.starts_with('<') && text.ends_with('>'))
        || (text.starts_with('[') && text.ends_with(']'))
    {
        return false;
    }
    let value = text.trim_matches(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '#' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '.' | '-' | '…' | ':'
            )
    });
    if !value.chars().any(char::is_alphanumeric) {
        return false;
    }
    let lower = value.to_lowercase();
    if ["todo:", "tbd:", "placeholder:"]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
    {
        return false;
    }
    ![
        "todo",
        "tbd",
        "pending",
        "placeholder",
        "to be completed",
        "to be defined",
        "complete",
        "not applicable",
        "n/a",
    ]
    .iter()
    .any(|placeholder| lower == *placeholder)
}

#[derive(Default)]
struct MarkdownScanner {
    comment: bool,
    fence: Option<(u8, usize)>,
}

enum LineEvent {
    FenceBoundary,
    Code { meaningful: bool },
    Heading { title: String },
    Content { text: String },
}

impl MarkdownScanner {
    fn scan_line(&mut self, raw: &str) -> LineEvent {
        let raw = raw.trim_start_matches(' ');
        let marker = raw
            .as_bytes()
            .first()
            .copied()
            .filter(|byte| matches!(byte, b'`' | b'~'));
        let fence_width = marker.map_or(0, |marker| {
            raw.bytes().take_while(|byte| *byte == marker).count()
        });
        if let Some((opening, width)) = self.fence {
            if marker == Some(opening)
                && fence_width >= width
                && raw[fence_width..].trim().is_empty()
            {
                self.fence = None;
                return LineEvent::FenceBoundary;
            }
            return LineEvent::Code {
                meaningful: meaningful(raw),
            };
        }
        if !self.comment && fence_width >= 3 {
            self.fence = marker.map(|marker| (marker, fence_width));
            return LineEvent::FenceBoundary;
        }
        let mut line_text = String::new();
        let mut rest = raw;
        loop {
            if self.comment {
                let Some((_, after)) = rest.split_once("-->") else {
                    break;
                };
                self.comment = false;
                rest = after;
            } else if let Some((before, after)) = rest.split_once("<!--") {
                line_text.push_str(before);
                self.comment = true;
                rest = after;
            } else {
                line_text.push_str(rest);
                break;
            }
        }
        if let Some(title) = line_text
            .strip_prefix("## ")
            .or_else(|| line_text.strip_prefix("##\t"))
        {
            let title = title.trim();
            let without_closing = title.trim_end_matches('#');
            let title = if without_closing.ends_with(char::is_whitespace) {
                without_closing.trim_end()
            } else {
                title
            };
            LineEvent::Heading {
                title: title.into(),
            }
        } else {
            LineEvent::Content { text: line_text }
        }
    }
}

fn sections(source: &str) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    let mut scanner = MarkdownScanner::default();
    for (index, raw) in source.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = index + 1;
        match scanner.scan_line(raw) {
            LineEvent::FenceBoundary => {}
            LineEvent::Code { meaningful } => {
                if let Some(section) = sections.last_mut() {
                    section.has_code |= meaningful;
                }
            }
            LineEvent::Heading { title } => {
                sections.push(Section {
                    title,
                    line,
                    lines: Vec::new(),
                    has_code: false,
                });
            }
            LineEvent::Content { text } => {
                if let Some(section) = sections.last_mut() {
                    section.lines.push((line, text));
                }
            }
        }
    }
    sections
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL_PRD: &str = "## Objective\nDeliver.\n## Scope\nCLI.\n## Out of Scope\nWeb.\n## User Stories\nAs a user.\n## Edge Cases\nNot applicable: fixed.\n## Acceptance Criteria\n- AC-001: First.\n- AC-002: Second.\n";
    const MINIMAL_ARCH: &str = "## Stack\nRust.\n## Directory Structure\nsrc/\n## Data Model\nNot applicable: stateless.\n## API/CLI Contracts\ncli\n";

    #[test]
    fn reports_heading_order_and_missing_sections_with_line_numbers() {
        let review = review([
            None,
            Some(
                "## Directory Structure\nsrc/\n## Stack\nRust\n## Data Model\nNot applicable: this CLI does not store data.\n",
            ),
            None,
        ]);
        assert_eq!(
            review
                .errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            [
                "docs/ARCHITECTURE.md:3: heading out of order: Stack",
                "docs/ARCHITECTURE.md:1: missing H2 heading: API/CLI Contracts",
            ]
        );
    }

    #[test]
    fn ignores_comments_placeholders_and_fake_headings_in_code() {
        let architecture = concat!(
            "## Stack\n<!-- example\n## Data Model\nRust\n-->\n",
            "## Directory Structure\n[To be defined]\n",
            "## Data Model\nNot applicable: the tool does not persist data.\n",
            "## API/CLI Contracts\n```text\nhypercoop validate\n## Example\n```\n",
        );
        let review = review([None, Some(architecture), None]);
        assert_eq!(
            review
                .errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            [
                "docs/ARCHITECTURE.md:1: empty section: Stack",
                "docs/ARCHITECTURE.md:6: empty section: Directory Structure",
            ]
        );
    }

    #[test]
    fn only_criterion_declarations_count() {
        assert_eq!(criterion("- **AC-001**: Returns a result."), Some("AC-001"));
        assert_eq!(criterion("1. `AC-002`: Closes the file."), Some("AC-002"));
        assert_eq!(criterion("Mentions AC-003."), None);
        assert_eq!(criterion("- AC-0001: invalid ID."), None);
    }

    #[test]
    fn allows_forward_dependencies_when_acyclic() {
        let tasks = concat!(
            "## Tasks\n",
            "- [ ] T001: First | depends: T002 | accepts: AC-001\n",
            "- [ ] T002: Second | depends: - | accepts: AC-002\n",
        );
        let review = review([Some(MINIMAL_PRD), Some(MINIMAL_ARCH), Some(tasks)]);
        assert!(review.errors.is_empty(), "{:?}", review.errors);
        assert_eq!(review.tasks.len(), 2);
    }

    #[test]
    fn detects_cycles_and_does_not_blame_downstream_tasks() {
        let tasks = concat!(
            "## Tasks\n",
            "- [ ] T001: One | depends: T002 | accepts: AC-001\n",
            "- [ ] T002: Two | depends: T001 | accepts: AC-002\n",
            "- [ ] T003: Downstream | depends: T001 | accepts: AC-001\n",
        );
        let review = review([Some(MINIMAL_PRD), Some(MINIMAL_ARCH), Some(tasks)]);
        let msgs: Vec<_> = review.errors.iter().map(ToString::to_string).collect();
        assert_eq!(
            msgs,
            vec![
                "docs/TASKS.md:2: dependency T002 creates a cycle",
                "docs/TASKS.md:3: dependency T001 creates a cycle",
            ]
        );
    }

    #[test]
    fn reports_uncovered_prd_criteria_unless_tasks_are_empty() {
        let tasks = "## Tasks\n- [ ] T001: Only one | depends: - | accepts: AC-001\n";
        let with_gap = review([Some(MINIMAL_PRD), Some(MINIMAL_ARCH), Some(tasks)]);
        assert_eq!(
            with_gap
                .errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            vec!["docs/PRD.md:13: criterion AC-002 is not covered by any task"]
        );

        let not_applicable = "## Tasks\nNot applicable: documentation-only milestone.\n";
        let na_review = review([Some(MINIMAL_PRD), Some(MINIMAL_ARCH), Some(not_applicable)]);
        assert!(na_review.errors.is_empty(), "{:?}", na_review.errors);
    }

    #[test]
    fn mark_task_completed_in_source_preserves_crlf_and_other_bytes() {
        let source = "\u{feff}# Plan\r\n<!--\r\n## Tasks\r\n- [ ] T001: Fake | depends: - | accepts: AC-001\r\n-->\r\n## Notes\r\n- [ ] T001: Not a task\r\n## Tasks\r\n  - [ ] T001: First | depends: - | accepts: AC-001 | files: src/a.rs\r\n- [x] T002: Done | depends: T001 | accepts: AC-002\n";
        let updated = mark_task_completed_in_source(source, "T001").unwrap();
        let expected = "\u{feff}# Plan\r\n<!--\r\n## Tasks\r\n- [ ] T001: Fake | depends: - | accepts: AC-001\r\n-->\r\n## Notes\r\n- [ ] T001: Not a task\r\n## Tasks\r\n  - [x] T001: First | depends: - | accepts: AC-001 | files: src/a.rs\r\n- [x] T002: Done | depends: T001 | accepts: AC-002\n";
        assert_eq!(updated, expected);

        let no_trailing_nl = "## Tasks\n- [ ] T001: Last line | depends: - | accepts: AC-001";
        assert_eq!(
            mark_task_completed_in_source(no_trailing_nl, "T001").unwrap(),
            "## Tasks\n- [x] T001: Last line | depends: - | accepts: AC-001"
        );

        let in_fence = "## Tasks\n```\n- [ ] T001: Code | depends: - | accepts: AC-001\n```\n## Other\n- [ ] T001: Elsewhere | depends: - | accepts: AC-001\n";
        assert!(mark_task_completed_in_source(in_fence, "T001").is_err());

        assert!(mark_task_completed_in_source(source, "T002").is_err());
        assert!(mark_task_completed_in_source(source, "T999").is_err());
    }

    #[test]
    fn inspect_project_and_approval_state_match_contract_hashes() {
        let dir = tempfile::tempdir().unwrap();
        assert!(inspect_project(dir.path()).absent);

        fs::create_dir_all(dir.path().join("docs")).unwrap();
        fs::write(dir.path().join(PATHS[0]), MINIMAL_PRD).unwrap();
        fs::write(dir.path().join(PATHS[1]), MINIMAL_ARCH).unwrap();
        fs::write(
            dir.path().join(PATHS[2]),
            "## Tasks\n- [ ] T001: One | depends: - | accepts: AC-001, AC-002\n",
        )
        .unwrap();

        let inspection = inspect_project(dir.path());
        assert!(!inspection.absent);
        assert!(inspection.errors.is_empty(), "{:?}", inspection.errors);
        let hashes = inspection.hashes.unwrap();
        assert_eq!(
            approval_state(dir.path(), &hashes).unwrap(),
            ApprovalState::Missing
        );

        let record = ApprovalRecord {
            schema_version: 1,
            approved_by: "Tester".into(),
            hashes: hashes.clone(),
        };
        fs::create_dir_all(dir.path().join(".hypercoop")).unwrap();
        fs::write(
            dir.path().join(APPROVAL_PATH),
            toml::to_string(&record).unwrap(),
        )
        .unwrap();
        assert_eq!(
            approval_state(dir.path(), &hashes).unwrap(),
            ApprovalState::Approved
        );

        // Checking off T001 preserves approval hash!
        let updated = mark_task_completed_in_source(
            &fs::read_to_string(dir.path().join(PATHS[2])).unwrap(),
            "T001",
        )
        .unwrap();
        fs::write(dir.path().join(PATHS[2]), updated).unwrap();
        let after = inspect_project(dir.path());
        assert_eq!(
            approval_state(dir.path(), &after.hashes.unwrap()).unwrap(),
            ApprovalState::Approved
        );
    }

    #[test]
    fn crlf_checkout_gives_same_hashes_tasks_and_plan_payload_as_lf() {
        let tasks = "## Tasks\n- [ ] T001: One thing | depends: - | accepts: AC-001 | files: src/a.rs, src/b.rs | subtasks: first; second\n- [x] T002: Two | depends: T001 | accepts: AC-002 | class: research\n";
        let crlf = |text: &str| text.replace('\n', "\r\n");
        let inspect = |convert: &dyn Fn(&str) -> String| {
            let dir = tempfile::tempdir().unwrap();
            fs::create_dir_all(dir.path().join("docs")).unwrap();
            fs::write(dir.path().join(PATHS[0]), convert(MINIMAL_PRD)).unwrap();
            fs::write(dir.path().join(PATHS[1]), convert(MINIMAL_ARCH)).unwrap();
            fs::write(dir.path().join(PATHS[2]), convert(tasks)).unwrap();
            inspect_project(dir.path())
        };
        let lf = inspect(&|text| text.to_owned());
        let cr = inspect(&crlf);
        assert!(cr.errors.is_empty(), "{:?}", cr.errors);
        assert_eq!(lf.hashes, cr.hashes);
        assert_eq!(lf.tasks, cr.tasks);
        for task in &cr.tasks {
            let fields = std::iter::once(&task.description)
                .chain(&task.files)
                .chain(&task.dependencies)
                .chain(&task.acceptance)
                .chain(&task.subtasks);
            assert!(fields.into_iter().all(|f| !f.contains('\r')), "{task:?}");
        }
        assert_eq!(cr.tasks[0].subtasks, ["first", "second"]);
        let payload = |inspection: Inspection| {
            let tasks: Vec<crate::session_store::SessionTask> =
                inspection.tasks.into_iter().map(Into::into).collect();
            serde_json::to_string(&(inspection.hashes, tasks)).unwrap()
        };
        assert_eq!(payload(lf), payload(cr));
        assert_eq!(
            hash_contract(tasks, &[2]),
            hash_contract(&crlf(tasks), &[2])
        );
    }
}
