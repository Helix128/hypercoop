mod approval;
mod doctor;
mod emitters;
mod init;
mod mcp;
mod optimize;
mod setup;
mod status;
mod update;

use std::{
    ffi::OsString,
    io::{self, Read},
    path::Path,
    process::ExitCode,
};

use emitters::Target;
use hypercoop::{
    ab_eval::{self, AbEvalRequest},
    config::{self, DispatchPriority, WorkflowMode},
    dispatch::{self, ClientKind, DispatchOptions},
    state::{self, QaResult},
    usage::{self, UsageEntry},
};

const USAGE: &str = "\
Usage: hypercoop init --target <codex|claude|agy|all> [--mode <auto|strict>] [--force] [--with-git-hook]
     hypercoop init --global [--target <codex|claude|all>] [--force]
     hypercoop validate [--strict]
     hypercoop status [--json]
     hypercoop approve [--by <name>]
     hypercoop mode [<auto|strict>]
     hypercoop dispatch [--client <codex|claude|agy>] [--client-limit <N>] [--priority <balanced|time|quota>] [--impl-max <N>] [--research-max <N>] [--json]
     hypercoop ab-eval [--save] [--json]
     hypercoop ab-eval show <DECISION_ID> [--json]
     hypercoop ready [--max <N>] [--json]
     hypercoop claim <TASK_ID> [--owner <name>] [--no-worktree] [--allow-overlap] [--json]
     hypercoop qa-packet <TASK_ID> [--json]
     hypercoop record-qa <TASK_ID> --result <pass|fail> --summary <text> [--tests <cmd>] [--findings <text>] [--hc-ref <SPEC>]... [--json]
     hypercoop record-usage <TASK_ID> [--role <name>] [--model <name>] [--model-tier <tier>] [--effort <level>] [--input-tokens N] [--output-tokens N] [--cache-read-tokens N] [--cache-creation-tokens N] [--usd F] [--quota F] [--json]
     hypercoop usage [--task <TASK_ID>] [--json]
     hypercoop complete <TASK_ID> [--no-merge] [--skip-qa] [--test-cmd <CMD>] [--json]
     hypercoop release <TASK_ID> [--force] [--json]
     hypercoop mcp
     hypercoop setup [--target <codex|claude|agy|all>] [--local|--global] [--optimize] [--dry-run] [--force]
     hypercoop doctor [--target <codex|claude|agy|all>]
     hypercoop update [--version <TAG>]";

const SUBCOMMANDS: [&str; 19] = [
    "init",
    "validate",
    "status",
    "approve",
    "mode",
    "dispatch",
    "ab-eval",
    "ready",
    "claim",
    "qa-packet",
    "record-qa",
    "record-usage",
    "usage",
    "complete",
    "release",
    "mcp",
    "setup",
    "doctor",
    "update",
];

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args == ["--help"]
        || (args.len() == 2
            && args[1] == "--help"
            && args[0]
                .to_str()
                .is_some_and(|cmd| SUBCOMMANDS.contains(&cmd)))
    {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if args == ["--version"] {
        println!("hypercoop {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    let Some((command, rest)) = args.split_first() else {
        return usage_error();
    };
    let Some(cmd) = command.to_str() else {
        return usage_error();
    };

    match cmd {
        "setup" => {
            let Some(options) = parse_setup(rest) else {
                return usage_error();
            };
            checked(setup::run(options).map(|()| true))
        }
        "doctor" => {
            let target = match rest {
                [] => Some(Target::All),
                [flag, name] if flag == "--target" => name.to_str().and_then(Target::parse),
                _ => None,
            };
            let Some(target) = target else {
                return usage_error();
            };
            checked(doctor::run(target))
        }
        "update" => {
            let version = match rest {
                [] => None,
                [flag, tag] if flag == "--version" => match tag.to_str() {
                    Some(tag) => Some(tag),
                    None => return usage_error(),
                },
                _ => return usage_error(),
            };
            match update::run(version) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            }
        }
        "mcp" if rest.is_empty() => match mcp::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("hypercoop mcp: {error}");
                ExitCode::from(2)
            }
        },
        "status" => match rest {
            [] => run_status(false),
            [flag] if flag == "--json" => run_status(true),
            _ => usage_error(),
        },
        "validate" => match rest {
            [] => ExitCode::from(approval::run(approval::Mode::Validate { strict: false })),
            [flag] if flag == "--strict" => {
                ExitCode::from(approval::run(approval::Mode::Validate { strict: true }))
            }
            _ => usage_error(),
        },
        "approve" => {
            let by = match rest {
                [] => None,
                [flag, name] if flag == "--by" => {
                    let Some(name) = name.to_str().map(str::trim).filter(|name| !name.is_empty())
                    else {
                        return usage_error();
                    };
                    Some(name)
                }
                _ => return usage_error(),
            };
            ExitCode::from(approval::run(approval::Mode::Approve(by)))
        }
        "mode" => run_mode(rest),
        "dispatch" => run_dispatch(rest),
        "ab-eval" => run_ab_eval(rest),
        "ready" => run_ready(rest),
        "claim" => run_claim(rest),
        "qa-packet" => run_qa_packet(rest),
        "record-qa" => run_record_qa(rest),
        "record-usage" => run_record_usage(rest),
        "usage" => run_usage(rest),
        "complete" => run_complete(rest),
        "release" => run_release(rest),
        "init" => {
            let Some((target, mode, force, with_git_hook, global)) = parse_init(rest) else {
                return usage_error();
            };
            let result = if global {
                init::run_global(target, force)
            } else {
                init::run(target, mode, force, with_git_hook)
            };
            match result {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => usage_error(),
    }
}

fn run_status(json: bool) -> ExitCode {
    match status::run(json) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}

fn run_mode(args: &[OsString]) -> ExitCode {
    let root = Path::new(".");
    match args {
        [] => match config::load(root) {
            Ok(cfg) => {
                println!("mode: {}", cfg.mode);
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::from(2)
            }
        },
        [value] => {
            let Some(requested) = value.to_str().and_then(WorkflowMode::parse) else {
                return usage_error();
            };
            let mut cfg = match config::load(root) {
                Ok(cfg) => cfg,
                Err(error) => {
                    eprintln!("{error}");
                    return ExitCode::from(2);
                }
            };
            cfg.mode = requested;
            if let Err(error) = config::save(root, &cfg) {
                eprintln!("{error}");
                return ExitCode::from(2);
            }
            println!("mode: {}", cfg.mode);
            ExitCode::SUCCESS
        }
        _ => usage_error(),
    }
}

fn run_dispatch(mut args: &[OsString]) -> ExitCode {
    let mut client = None;
    let mut client_limit = None;
    let mut priority = None;
    let mut impl_max = None;
    let mut research_max = None;
    let mut json = false;

    while let Some((flag, rest)) = args.split_first() {
        args = rest;
        match flag.to_str() {
            Some("--client") if client.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                client = val.to_str().and_then(ClientKind::parse);
                if client.is_none() {
                    return usage_error();
                }
                args = rest;
            }
            Some("--client-limit") if client_limit.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Ok(parsed) = val.to_str().unwrap_or_default().parse::<usize>() else {
                    return usage_error();
                };
                if parsed == 0 {
                    return usage_error();
                }
                client_limit = Some(parsed);
                args = rest;
            }
            Some("--priority") if priority.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                priority = val.to_str().and_then(DispatchPriority::parse);
                if priority.is_none() {
                    return usage_error();
                }
                args = rest;
            }
            Some("--impl-max") if impl_max.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Ok(parsed) = val.to_str().unwrap_or_default().parse::<usize>() else {
                    return usage_error();
                };
                impl_max = Some(parsed);
                args = rest;
            }
            Some("--research-max") if research_max.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Ok(parsed) = val.to_str().unwrap_or_default().parse::<usize>() else {
                    return usage_error();
                };
                research_max = Some(parsed);
                args = rest;
            }
            Some("--json") if !json => json = true,
            _ => return usage_error(),
        }
    }

    let opts = DispatchOptions {
        client,
        client_limit,
        priority,
        impl_max,
        research_max,
    };

    match dispatch::dispatch_plan(Path::new("."), &opts) {
        Ok(plan) => {
            if json {
                println!("{}", serde_json::to_string_pretty(&plan).unwrap());
            } else {
                println!(
                    "priority: {} | tasks: {}/{} | critical_path: {} | waves: {}",
                    plan.priority,
                    plan.pending_tasks,
                    plan.total_tasks,
                    plan.critical_path_len,
                    plan.waves.len()
                );
                if let Some(client) = plan.client {
                    println!("client: {client}");
                }
                if let Some(limit) = plan.client_concurrency_limit {
                    println!("client_concurrency_limit: {limit}");
                }
                let strategy = match plan.impl_plan.strategy {
                    dispatch::ImplStrategy::SPlusV => "s_plus_v",
                    dispatch::ImplStrategy::ParallelWaves => "parallel_waves",
                };
                let order = match plan.impl_plan.execution_order {
                    dispatch::ExecutionOrder::Sequential => "sequential",
                    dispatch::ExecutionOrder::ProducerToConsumer => "producer_to_consumer",
                };
                println!(
                    "impl: strategy={strategy}, order={order}, cap={}, tasks={}, max_width={}, gain={}",
                    plan.impl_plan.effective_cap,
                    plan.impl_plan.task_count,
                    plan.impl_plan.max_disjoint_width,
                    plan.impl_plan.critical_path_gain
                );
                println!("impl_reason: {}", plan.impl_plan.reason);
                println!(
                    "research: cap={}, tasks={}, model_tier={}, context={}, no_heavy_fork={}",
                    plan.research_plan.effective_cap,
                    plan.research_plan.task_count,
                    plan.research_plan.model_tier,
                    plan.research_plan.context_mode,
                    plan.research_plan.no_heavy_fork
                );
            }
            ExitCode::SUCCESS
        }
        Err(error) => domain_or_config_error(&error),
    }
}

fn run_ab_eval(mut args: &[OsString]) -> ExitCode {
    if args.first().and_then(|s| s.to_str()) == Some("show") {
        args = &args[1..];
        let mut decision_id: Option<String> = None;
        let mut json = false;
        while let Some((arg, rest)) = args.split_first() {
            args = rest;
            match arg.to_str() {
                Some("--json") if !json => json = true,
                Some(positional) if !positional.starts_with('-') && decision_id.is_none() => {
                    decision_id = Some(positional.to_owned());
                }
                _ => return usage_error(),
            }
        }
        let Some(decision_id) = decision_id else {
            return usage_error();
        };
        return match ab_eval::load_decision(Path::new("."), &decision_id) {
            Ok(Some(outcome)) => {
                print_ab_outcome(&outcome, json);
                ExitCode::SUCCESS
            }
            Ok(None) => {
                eprintln!("decision '{decision_id}' not found");
                ExitCode::FAILURE
            }
            Err(error) => domain_or_config_error(&error),
        };
    }

    let mut save = false;
    let mut json = false;
    while let Some((arg, rest)) = args.split_first() {
        args = rest;
        match arg.to_str() {
            Some("--save") if !save => save = true,
            Some("--json") if !json => json = true,
            _ => return usage_error(),
        }
    }

    let mut raw = String::new();
    if let Err(err) = io::stdin().lock().read_to_string(&mut raw) {
        eprintln!("ab-eval: failed to read stdin: {err}");
        return ExitCode::from(2);
    }
    let request: AbEvalRequest = match serde_json::from_str(&raw) {
        Ok(req) => req,
        Err(err) => {
            eprintln!("ab-eval: invalid request JSON: {err}");
            return ExitCode::from(2);
        }
    };

    match ab_eval::evaluate(Path::new("."), &request, save) {
        Ok(outcome) => {
            print_ab_outcome(&outcome, json);
            ExitCode::SUCCESS
        }
        Err(error) => domain_or_config_error(&error),
    }
}

fn print_ab_outcome(outcome: &ab_eval::AbEvalOutcome, json: bool) {
    if json {
        println!("{}", serde_json::to_string_pretty(outcome).unwrap());
    } else {
        println!(
            "decision {}: verdict={}, order_consistent={}",
            outcome.id, outcome.final_verdict, outcome.order_consistent
        );
        println!("topic: {}", outcome.topic);
        println!("reason: {}", outcome.reason);
        if let Some(scores) = outcome.averaged_scores {
            println!("averaged_scores: A={:.2}, B={:.2}", scores.a, scores.b);
        }
        if let Some(path) = &outcome.saved_path {
            println!("saved: {path}");
        }
    }
}

fn run_ready(mut args: &[OsString]) -> ExitCode {
    let mut max_override = None;
    let mut json = false;
    while let Some((flag, rest)) = args.split_first() {
        args = rest;
        match flag.to_str() {
            Some("--max") if max_override.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Ok(parsed) = val.to_str().unwrap_or_default().parse::<usize>() else {
                    return usage_error();
                };
                if parsed == 0 {
                    return usage_error();
                }
                max_override = Some(parsed);
                args = rest;
            }
            Some("--json") if !json => json = true,
            _ => return usage_error(),
        }
    }

    match state::ready_overview(Path::new("."), max_override) {
        Ok(overview) => {
            if json {
                println!("{}", serde_json::to_string_pretty(&overview).unwrap());
            } else {
                println!(
                    "mode: {} | can_proceed: {} | progress: {}/{}",
                    overview.mode, overview.can_proceed, overview.completed, overview.total
                );
                if overview.ready_tasks.is_empty() {
                    println!("ready: none");
                } else {
                    let ids: Vec<_> = overview.ready_tasks.iter().map(|t| t.id.as_str()).collect();
                    println!("ready: {}", ids.join(", "));
                }
                if !overview.deferred_conflicts.is_empty() {
                    let items: Vec<_> = overview
                        .deferred_conflicts
                        .iter()
                        .map(|d| format!("{} (conflicts with {})", d.task_id, d.conflicts_with))
                        .collect();
                    println!("deferred: {}", items.join(", "));
                }
                if !overview.active_tasks.is_empty() {
                    let items: Vec<_> = overview
                        .active_tasks
                        .iter()
                        .map(|r| format!("{} ({})", r.task_id, r.status))
                        .collect();
                    println!("active: {}", items.join(", "));
                }
                if !overview.escalated_tasks.is_empty() {
                    let items: Vec<_> = overview
                        .escalated_tasks
                        .iter()
                        .map(|r| r.task_id.as_str())
                        .collect();
                    println!("escalated: {}", items.join(", "));
                }
                if let Some(reason) = &overview.reason {
                    println!("reason: {reason}");
                }
                if let Some(summary) = &overview.dispatch_summary {
                    let strategy = match summary.impl_strategy {
                        dispatch::ImplStrategy::SPlusV => "s_plus_v",
                        dispatch::ImplStrategy::ParallelWaves => "parallel_waves",
                    };
                    println!(
                        "dispatch: impl={strategy} (cap={}), research_cap={} ({})",
                        summary.impl_effective_cap,
                        summary.research_effective_cap,
                        summary.research_model_tier
                    );
                }
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}

fn run_claim(mut args: &[OsString]) -> ExitCode {
    let mut task_id: Option<String> = None;
    let mut owner: Option<String> = None;
    let mut no_worktree = false;
    let mut allow_overlap = false;
    let mut json = false;

    while let Some((arg, rest)) = args.split_first() {
        args = rest;
        match arg.to_str() {
            Some("--owner") if owner.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Some(text) = val.to_str().map(str::trim).filter(|s| !s.is_empty()) else {
                    return usage_error();
                };
                owner = Some(text.to_owned());
                args = rest;
            }
            Some("--no-worktree") if !no_worktree => no_worktree = true,
            Some("--allow-overlap") if !allow_overlap => allow_overlap = true,
            Some("--json") if !json => json = true,
            Some(positional) if !positional.starts_with('-') && task_id.is_none() => {
                task_id = Some(positional.to_owned());
            }
            _ => return usage_error(),
        }
    }

    let Some(task_id) = task_id else {
        return usage_error();
    };

    match state::claim_task(
        Path::new("."),
        &task_id,
        owner.as_deref(),
        !no_worktree,
        allow_overlap,
    ) {
        Ok(outcome) => {
            if json {
                println!("{}", serde_json::to_string_pretty(&outcome).unwrap());
            } else {
                let mut details = format!(
                    "claimed {} (status: {}, attempts: {}",
                    outcome.task_id, outcome.status, outcome.attempts
                );
                if outcome.resumed {
                    details.push_str(", resumed");
                }
                if let Some(branch) = &outcome.branch {
                    details.push_str(&format!(", branch: {branch}"));
                }
                if let Some(worktree) = &outcome.worktree {
                    details.push_str(&format!(", worktree: {worktree}"));
                }
                details.push(')');
                println!("{details}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => domain_or_config_error(&error),
    }
}

fn run_qa_packet(mut args: &[OsString]) -> ExitCode {
    let mut task_id: Option<String> = None;
    let mut json = false;
    while let Some((arg, rest)) = args.split_first() {
        args = rest;
        match arg.to_str() {
            Some("--json") if !json => json = true,
            Some(positional) if !positional.starts_with('-') && task_id.is_none() => {
                task_id = Some(positional.to_owned());
            }
            _ => return usage_error(),
        }
    }
    let Some(task_id) = task_id else {
        return usage_error();
    };
    match state::qa_packet(Path::new("."), &task_id) {
        Ok(pkt) => {
            if json {
                println!("{}", serde_json::to_string_pretty(&pkt).unwrap());
            } else {
                println!(
                    "qa-packet {}: class={} | description={}",
                    pkt.task_id, pkt.class, pkt.description
                );
                for ac in &pkt.accepts {
                    println!("  {}: {}", ac.id, ac.description);
                }
                if let Some(wt) = &pkt.worktree {
                    println!(
                        "worktree: {wt} (branch={}, clean={})",
                        pkt.branch.as_deref().unwrap_or("-"),
                        pkt.is_clean
                    );
                }
                if let Some(artifact) = &pkt.artifact_path {
                    println!("artifact: {artifact} (exists={})", pkt.artifact_exists);
                }
                if !pkt.test_hints.is_empty() {
                    println!("test_hints: {}", pkt.test_hints.join(", "));
                }
                if !pkt.diff_stat.is_empty() {
                    println!("diff_stat:\n{}", pkt.diff_stat);
                }
            }
            ExitCode::SUCCESS
        }
        Err(error) => domain_or_config_error(&error),
    }
}

fn run_record_qa(mut args: &[OsString]) -> ExitCode {
    let mut task_id: Option<String> = None;
    let mut result: Option<QaResult> = None;
    let mut summary: Option<String> = None;
    let mut tests: Option<String> = None;
    let mut findings: Option<String> = None;
    let mut evidence_refs = Vec::new();
    let mut json = false;

    while let Some((arg, rest)) = args.split_first() {
        args = rest;
        match arg.to_str() {
            Some("--result") if result.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                result = val.to_str().and_then(QaResult::parse);
                if result.is_none() {
                    return usage_error();
                }
                args = rest;
            }
            Some("--summary") if summary.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Some(text) = val.to_str() else {
                    return usage_error();
                };
                summary = Some(text.to_owned());
                args = rest;
            }
            Some("--tests") if tests.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Some(text) = val.to_str() else {
                    return usage_error();
                };
                tests = Some(text.to_owned());
                args = rest;
            }
            Some("--findings") if findings.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Some(text) = val.to_str() else {
                    return usage_error();
                };
                findings = Some(text.to_owned());
                args = rest;
            }
            Some("--hc-ref") => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Some(spec) = val.to_str() else {
                    return usage_error();
                };
                match state::parse_hc_ref_spec(spec) {
                    Ok(parsed) => evidence_refs.push(parsed),
                    Err(err) => {
                        eprintln!("{err}");
                        return ExitCode::from(2);
                    }
                }
                args = rest;
            }
            Some("--json") if !json => json = true,
            Some(positional) if !positional.starts_with('-') && task_id.is_none() => {
                task_id = Some(positional.to_owned());
            }
            _ => return usage_error(),
        }
    }

    let (Some(task_id), Some(result), Some(summary)) = (task_id, result, summary) else {
        return usage_error();
    };

    match state::record_qa_with_evidence(
        Path::new("."),
        &task_id,
        result,
        &summary,
        tests.as_deref(),
        findings.as_deref(),
        &evidence_refs,
    ) {
        Ok(outcome) => {
            if json {
                println!("{}", serde_json::to_string_pretty(&outcome).unwrap());
            } else {
                println!(
                    "{}: status={}, attempts={}/{}, escalate={}",
                    outcome.task_id,
                    outcome.status,
                    outcome.attempts,
                    outcome.max_qa_retries,
                    outcome.escalate
                );
                if let Some(reason) = &outcome.escalation_reason {
                    println!("escalation_reason: {reason}");
                }
            }
            ExitCode::SUCCESS
        }
        Err(error) => domain_or_config_error(&error),
    }
}

fn run_record_usage(mut args: &[OsString]) -> ExitCode {
    let mut task_id: Option<String> = None;
    let mut entry = UsageEntry::default();
    let mut json = false;

    while let Some((arg, rest)) = args.split_first() {
        args = rest;
        match arg.to_str() {
            Some("--role") if entry.role.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Some(text) = val.to_str() else {
                    return usage_error();
                };
                entry.role = Some(text.to_owned());
                args = rest;
            }
            Some("--model") if entry.model.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Some(text) = val.to_str() else {
                    return usage_error();
                };
                entry.model = Some(text.to_owned());
                args = rest;
            }
            Some("--model-tier") if entry.model_tier.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Some(text) = val.to_str() else {
                    return usage_error();
                };
                entry.model_tier = Some(text.to_owned());
                args = rest;
            }
            Some("--effort") if entry.effort.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Some(text) = val.to_str() else {
                    return usage_error();
                };
                entry.effort = Some(text.to_owned());
                args = rest;
            }
            Some("--input-tokens") if entry.input_tokens.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Ok(n) = val.to_str().unwrap_or_default().parse::<u64>() else {
                    return usage_error();
                };
                entry.input_tokens = Some(n);
                args = rest;
            }
            Some("--output-tokens") if entry.output_tokens.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Ok(n) = val.to_str().unwrap_or_default().parse::<u64>() else {
                    return usage_error();
                };
                entry.output_tokens = Some(n);
                args = rest;
            }
            Some("--cache-read-tokens") if entry.cache_read_input_tokens.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Ok(n) = val.to_str().unwrap_or_default().parse::<u64>() else {
                    return usage_error();
                };
                entry.cache_read_input_tokens = Some(n);
                args = rest;
            }
            Some("--cache-creation-tokens") if entry.cache_creation_input_tokens.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Ok(n) = val.to_str().unwrap_or_default().parse::<u64>() else {
                    return usage_error();
                };
                entry.cache_creation_input_tokens = Some(n);
                args = rest;
            }
            Some("--usd") if entry.usd.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Ok(v) = val.to_str().unwrap_or_default().parse::<f64>() else {
                    return usage_error();
                };
                entry.usd = Some(v);
                args = rest;
            }
            Some("--quota") if entry.quota.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Ok(v) = val.to_str().unwrap_or_default().parse::<f64>() else {
                    return usage_error();
                };
                entry.quota = Some(v);
                args = rest;
            }
            Some("--json") if !json => json = true,
            Some(positional) if !positional.starts_with('-') && task_id.is_none() => {
                task_id = Some(positional.to_owned());
            }
            _ => return usage_error(),
        }
    }

    let Some(task_id) = task_id else {
        return usage_error();
    };

    match usage::record_usage(Path::new("."), &task_id, entry) {
        Ok(summary) => {
            if json {
                println!("{}", serde_json::to_string_pretty(&summary).unwrap());
            } else {
                let tokens = summary
                    .total_tokens
                    .map_or_else(|| "unknown".to_owned(), |n| n.to_string());
                let usd = summary
                    .usd
                    .map_or_else(|| "unknown".to_owned(), |v| format!("{v:.4}"));
                println!(
                    "{}: entries={}, role={}, model={}, tokens={tokens}, usd={usd}",
                    summary.task_id,
                    summary.entries_count,
                    summary.role.as_deref().unwrap_or("unknown"),
                    summary.model.as_deref().unwrap_or("unknown"),
                );
            }
            ExitCode::SUCCESS
        }
        Err(error) => domain_or_config_error(&error),
    }
}

fn run_usage(mut args: &[OsString]) -> ExitCode {
    let mut task_id: Option<String> = None;
    let mut json = false;

    while let Some((arg, rest)) = args.split_first() {
        args = rest;
        match arg.to_str() {
            Some("--task") if task_id.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Some(text) = val.to_str().map(str::trim).filter(|s| !s.is_empty()) else {
                    return usage_error();
                };
                task_id = Some(text.to_owned());
                args = rest;
            }
            Some("--json") if !json => json = true,
            _ => return usage_error(),
        }
    }

    if let Some(task_id) = task_id {
        return match usage::load_task_usage(Path::new("."), &task_id) {
            Ok(Some(record)) => {
                if json {
                    println!("{}", serde_json::to_string_pretty(&record).unwrap());
                } else {
                    let tokens = record
                        .total_tokens
                        .map_or_else(|| "unknown".to_owned(), |n| n.to_string());
                    let usd = record
                        .usd
                        .map_or_else(|| "unknown".to_owned(), |v| format!("{v:.4}"));
                    let quota = record
                        .quota
                        .map_or_else(|| "unknown".to_owned(), |v| format!("{v:.2}"));
                    println!(
                        "{}: entries={}, role={}, model={}, tier={}, effort={}, tokens={tokens}, usd={usd}, quota={quota}",
                        record.task_id,
                        record.entries_count,
                        record.role.as_deref().unwrap_or("unknown"),
                        record.model.as_deref().unwrap_or("unknown"),
                        record.model_tier.as_deref().unwrap_or("unknown"),
                        record.effort.as_deref().unwrap_or("unknown"),
                    );
                }
                ExitCode::SUCCESS
            }
            Ok(None) => {
                if json {
                    println!("null");
                } else {
                    println!("{task_id}: no usage recorded");
                }
                ExitCode::SUCCESS
            }
            Err(error) => domain_or_config_error(&error),
        };
    }

    match usage::summarize_usage(Path::new(".")) {
        Ok(summary) => {
            if json {
                println!("{}", serde_json::to_string_pretty(&summary).unwrap());
            } else {
                let tokens = summary
                    .total_tokens
                    .map_or_else(|| "unknown".to_owned(), |n| n.to_string());
                let usd = summary
                    .usd
                    .map_or_else(|| "unknown".to_owned(), |v| format!("{v:.4}"));
                let quota = summary
                    .quota
                    .map_or_else(|| "unknown".to_owned(), |v| format!("{v:.2}"));
                println!(
                    "usage: tasks={}, entries={}, tokens={tokens}, usd={usd}, quota={quota}",
                    summary.tasks.len(),
                    summary.entries_count
                );
                for task in summary.tasks.values() {
                    let t_tokens = task
                        .total_tokens
                        .map_or_else(|| "unknown".to_owned(), |n| n.to_string());
                    let t_usd = task
                        .usd
                        .map_or_else(|| "unknown".to_owned(), |v| format!("{v:.4}"));
                    println!(
                        "  {}: entries={}, model={}, tokens={t_tokens}, usd={t_usd}",
                        task.task_id,
                        task.entries_count,
                        task.model.as_deref().unwrap_or("unknown"),
                    );
                }
            }
            ExitCode::SUCCESS
        }
        Err(error) => domain_or_config_error(&error),
    }
}

fn run_complete(mut args: &[OsString]) -> ExitCode {
    let mut task_id: Option<String> = None;
    let mut no_merge = false;
    let mut skip_qa = false;
    let mut test_cmd: Option<String> = None;
    let mut json = false;

    while let Some((arg, rest)) = args.split_first() {
        args = rest;
        match arg.to_str() {
            Some("--no-merge") if !no_merge => no_merge = true,
            Some("--skip-qa") if !skip_qa => skip_qa = true,
            Some("--test-cmd") if test_cmd.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Some(text) = val.to_str() else {
                    return usage_error();
                };
                test_cmd = Some(text.to_owned());
                args = rest;
            }
            Some("--json") if !json => json = true,
            Some(positional) if !positional.starts_with('-') && task_id.is_none() => {
                task_id = Some(positional.to_owned());
            }
            _ => return usage_error(),
        }
    }

    let Some(task_id) = task_id else {
        return usage_error();
    };

    match state::complete_task_with_gate(
        Path::new("."),
        &task_id,
        !no_merge,
        skip_qa,
        test_cmd.as_deref(),
    ) {
        Ok(outcome) => {
            if outcome.merge_conflict {
                if json {
                    println!("{}", serde_json::to_string_pretty(&outcome).unwrap());
                } else {
                    eprintln!(
                        "merge conflict completing {}: {}",
                        outcome.task_id,
                        outcome.conflict_details.as_deref().unwrap_or("conflict")
                    );
                }
                return ExitCode::FAILURE;
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&outcome).unwrap());
            } else {
                println!(
                    "completed {} ({}/{})",
                    outcome.task_id, outcome.completed, outcome.total
                );
                if let Some(sha) = &outcome.merge_commit {
                    println!("merged: {sha}");
                }
                if !outcome.newly_ready.is_empty() {
                    let ids: Vec<_> = outcome.newly_ready.iter().map(|t| t.id.as_str()).collect();
                    println!("newly_ready: {}", ids.join(", "));
                }
            }
            ExitCode::SUCCESS
        }
        Err(error) => domain_or_config_error(&error),
    }
}

fn run_release(mut args: &[OsString]) -> ExitCode {
    let mut task_id: Option<String> = None;
    let mut force = false;
    let mut json = false;

    while let Some((arg, rest)) = args.split_first() {
        args = rest;
        match arg.to_str() {
            Some("--force") if !force => force = true,
            Some("--json") if !json => json = true,
            Some(positional) if !positional.starts_with('-') && task_id.is_none() => {
                task_id = Some(positional.to_owned());
            }
            _ => return usage_error(),
        }
    }

    let Some(task_id) = task_id else {
        return usage_error();
    };

    match state::release_task(Path::new("."), &task_id, force) {
        Ok(outcome) => {
            if json {
                println!("{}", serde_json::to_string_pretty(&outcome).unwrap());
            } else if outcome.released {
                println!("released {}", outcome.task_id);
            } else {
                println!("{}: no active claim", outcome.task_id);
            }
            ExitCode::SUCCESS
        }
        Err(error) => domain_or_config_error(&error),
    }
}

fn domain_or_config_error(error: &str) -> ExitCode {
    eprintln!("{error}");
    if error.starts_with(config::CONFIG_PATH) {
        ExitCode::from(2)
    } else {
        ExitCode::FAILURE
    }
}

fn usage_error() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

fn parse_init(mut args: &[OsString]) -> Option<(Target, Option<WorkflowMode>, bool, bool, bool)> {
    let mut target = None;
    let mut mode = None;
    let mut force = false;
    let mut with_git_hook = false;
    let mut global = false;
    while let Some((flag, rest)) = args.split_first() {
        args = rest;
        match flag.to_str()? {
            "--global" if !global => global = true,
            "--target" if target.is_none() => {
                let (value, rest) = args.split_first()?;
                target = Some(Target::parse(value.to_str()?)?);
                args = rest;
            }
            "--mode" if mode.is_none() => {
                let (value, rest) = args.split_first()?;
                mode = Some(WorkflowMode::parse(value.to_str()?)?);
                args = rest;
            }
            "--force" if !force => force = true,
            "--with-git-hook" if !with_git_hook => with_git_hook = true,
            _ => return None,
        }
    }
    if global && (mode.is_some() || with_git_hook) {
        return None;
    }
    Some((target?, mode, force, with_git_hook, global))
}

fn checked(result: Result<bool, String>) -> ExitCode {
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}

fn parse_setup(mut args: &[OsString]) -> Option<setup::Options> {
    let mut target = None;
    let mut local = false;
    let mut global = false;
    let mut optimize = false;
    let mut dry_run = false;
    let mut force = false;
    while let Some((flag, rest)) = args.split_first() {
        args = rest;
        match flag.to_str()? {
            "--target" if target.is_none() => {
                let (name, rest) = args.split_first()?;
                target = Some(Target::parse(name.to_str()?)?);
                args = rest;
            }
            "--local" if !local && !global => local = true,
            "--global" if !global && !local => global = true,
            "--optimize" if !optimize => optimize = true,
            "--dry-run" if !dry_run => dry_run = true,
            "--force" if !force => force = true,
            _ => return None,
        }
    }
    if target.is_none() && !optimize {
        return None;
    }
    Some(setup::Options {
        target,
        global,
        dry_run,
        force,
        optimize,
    })
}
