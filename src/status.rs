use std::{fs, io, path::Path};

use hypercoop::{
    config::{self, WorkflowMode},
    specs::next_eligible_task,
    state, usage,
};
use serde::Serialize;

use crate::{
    approval::{self, ApprovalState},
    emitters::{self, Target},
    init::{is_link, is_managed_block_path, parse_managed_block, same_content},
};

#[derive(Serialize)]
struct StatusReport {
    codex: &'static str,
    claude: &'static str,
    agy: &'static str,
    opencode: &'static str,
    mode: WorkflowMode,
    contracts: String,
    completed: usize,
    total: usize,
    waves: usize,
    active_tasks: Vec<String>,
    escalated_tasks: Vec<String>,
    ready_tasks: Vec<String>,
    next_task: Option<String>,
    usage: usage::UsageSummary,
}

pub fn run(json: bool) -> Result<(), String> {
    let codex = target_status(Target::Codex)?;
    let claude = target_status(Target::Claude)?;
    let agy = target_status(Target::Agy)?;
    let opencode = target_status(Target::Opencode)?;
    let targets = [
        ("codex", codex),
        ("claude", claude),
        ("agy", agy),
        ("opencode", opencode),
    ];
    let root = Path::new(".");
    let cfg = config::load(root)?;
    let inspection = approval::inspect(root);
    let overview = state::ready_overview_on(root, None, None)?;
    let contracts = contracts_status(root, &inspection, cfg.mode)?;
    let usage_summary = usage::summarize_usage(root)?;

    let tasks = &inspection.tasks;
    let total = tasks.len();
    let completed = tasks.iter().filter(|task| task.completed).count();

    if json {
        let report = StatusReport {
            codex,
            claude,
            agy,
            opencode,
            mode: cfg.mode,
            contracts,
            completed,
            total,
            waves: overview.waves.len(),
            active_tasks: overview
                .active_tasks
                .iter()
                .map(|r| r.task_id.clone())
                .collect(),
            escalated_tasks: overview
                .escalated_tasks
                .iter()
                .map(|r| r.task_id.clone())
                .collect(),
            ready_tasks: overview.ready_tasks.iter().map(|t| t.id.clone()).collect(),
            next_task: next_eligible_task(tasks).map(|t| format!("{}: {}", t.id, t.description)),
            usage: usage_summary,
        };
        println!("{}", serde_json::to_string_pretty(&report).unwrap());
        return Ok(());
    }

    for (name, state) in targets {
        println!("{name}: {state}");
    }
    println!("mode: {}", cfg.mode);
    println!("contracts: {contracts}");

    if total == 0 {
        println!("tasks: 0 / 0");
        println!("next: no valid tasks yet");
    } else {
        println!(
            "tasks: {completed} / {total} ({:.0}%)",
            100.0 * completed as f64 / total as f64
        );
        println!("waves: {}", overview.waves.len());
        if !overview.active_tasks.is_empty() {
            let ids: Vec<_> = overview
                .active_tasks
                .iter()
                .map(|record| record.task_id.as_str())
                .collect();
            println!(
                "active: {} ({})",
                overview.active_tasks.len(),
                ids.join(", ")
            );
        }
        if !overview.escalated_tasks.is_empty() {
            let ids: Vec<_> = overview
                .escalated_tasks
                .iter()
                .map(|record| record.task_id.as_str())
                .collect();
            println!(
                "escalated: {} ({})",
                overview.escalated_tasks.len(),
                ids.join(", ")
            );
        }
        if overview.ready_tasks.is_empty() {
            println!("ready: none");
        } else {
            let ids: Vec<_> = overview
                .ready_tasks
                .iter()
                .map(|task| task.id.as_str())
                .collect();
            println!("ready: {}", ids.join(", "));
        }
        if let Some(task) = next_eligible_task(tasks) {
            println!("next: {}: {}", task.id, task.description);
        } else if completed == total {
            println!("next: all tasks completed");
        } else {
            println!("next: no eligible pending tasks");
        }
    }
    if usage_summary.entries_count > 0 {
        let tokens = usage_summary
            .total_tokens
            .map_or_else(|| "unknown".to_owned(), |n| n.to_string());
        let usd = usage_summary
            .usd
            .map_or_else(|| "unknown".to_owned(), |v| format!("{v:.4}"));
        let quota = usage_summary
            .quota
            .map_or_else(|| "unknown".to_owned(), |v| format!("{v:.2}"));
        println!(
            "usage: tasks={}, entries={}, tokens={tokens}, usd={usd}, quota={quota}",
            usage_summary.tasks.len(),
            usage_summary.entries_count
        );
    }
    Ok(())
}

pub fn contracts_status(
    root: &Path,
    inspection: &approval::Inspection,
    mode: WorkflowMode,
) -> Result<String, String> {
    if inspection.io_error {
        return Err(inspection
            .errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n"));
    }
    Ok(if inspection.absent {
        "absent".into()
    } else if let Some(hashes) = &inspection.hashes {
        match approval::approval_state(root, hashes).map_err(|err| err.to_string())? {
            ApprovalState::Approved => "approved".into(),
            ApprovalState::Missing => match mode {
                WorkflowMode::Auto => "valid (auto)".into(),
                WorkflowMode::Strict => "valid (approval pending)".into(),
            },
            ApprovalState::Stale | ApprovalState::Invalid => match mode {
                WorkflowMode::Auto => "valid (auto)".into(),
                WorkflowMode::Strict => "valid (approval outdated)".into(),
            },
        }
    } else {
        format!("incomplete ({} errors)", inspection.errors.len())
    })
}

pub fn target_status(target: Target) -> Result<&'static str, String> {
    target_status_in(Path::new("."), target)
}

pub(crate) fn target_status_in(root: &Path, target: Target) -> Result<&'static str, String> {
    let mut present = 0;
    let mut missing = 0;
    let mut modified = false;
    let cfg = config::load(root)?;
    for (path, expected) in emitters::render(target, &cfg)? {
        if expected.protected {
            continue;
        }
        let disk_path = root.join(&path);
        match fs::symlink_metadata(&disk_path) {
            Ok(entry) => {
                present += 1;
                if entry.is_file() && !is_link(&entry) {
                    let bytes = fs::read(&disk_path).map_err(|err| format!("{path}: {err}"))?;
                    if is_managed_block_path(Path::new(&path)) {
                        let matches_block = std::str::from_utf8(&bytes)
                            .ok()
                            .and_then(|text| {
                                parse_managed_block(text)
                                    .ok()
                                    .flatten()
                                    .map(|(start, end)| {
                                        same_content(&bytes[start..end], &expected.content)
                                    })
                            })
                            .unwrap_or(false);
                        modified |= !matches_block;
                    } else {
                        modified |= !same_content(&bytes, &expected.content);
                    }
                } else {
                    modified = true;
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    // In a folder that cannot be entered, nothing is of use either.
                    io::ErrorKind::NotFound
                        | io::ErrorKind::NotADirectory
                        | io::ErrorKind::PermissionDenied
                ) =>
            {
                missing += 1
            }
            Err(err) => return Err(format!("{path}: {err}")),
        }
    }
    Ok(match (present, missing, modified) {
        (0, _, _) => "absent",
        (_, 0, false) => "complete",
        (_, 0, true) => "modified",
        _ => "partial",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::init;

    #[test]
    fn managed_block_status_handles_extra_user_text_crlf_missing_and_malformed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        assert_eq!(target_status_in(root, Target::All).unwrap(), "absent");
        init::run_in(root, Target::All, None, false, false).unwrap();
        for target in [Target::Codex, Target::Claude, Target::Agy] {
            assert_eq!(target_status_in(root, target).unwrap(), "complete");
        }

        let agents_block = fs::read_to_string(root.join("AGENTS.md")).unwrap();
        let with_user = format!(
            "# User header\r\n\r\n{}\r\n# Footer\r\n",
            agents_block.replace('\n', "\r\n")
        );
        fs::write(root.join("AGENTS.md"), with_user).unwrap();
        assert_eq!(target_status_in(root, Target::Codex).unwrap(), "complete");
        assert_eq!(target_status_in(root, Target::Agy).unwrap(), "complete");

        // No markers -> modified
        fs::write(root.join("CLAUDE.md"), "# Only user text\n").unwrap();
        assert_eq!(target_status_in(root, Target::Claude).unwrap(), "modified");

        // Malformed markers -> modified
        fs::write(
            root.join("CLAUDE.md"),
            "<!-- BEGIN hypercoop -->\nunclosed\n",
        )
        .unwrap();
        assert_eq!(target_status_in(root, Target::Claude).unwrap(), "modified");

        // Outdated content inside markers -> modified
        fs::write(
            root.join("CLAUDE.md"),
            "<!-- BEGIN hypercoop -->\noutdated\n<!-- END hypercoop -->\n",
        )
        .unwrap();
        assert_eq!(target_status_in(root, Target::Claude).unwrap(), "modified");
    }
}
