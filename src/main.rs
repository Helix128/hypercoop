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
    collections::BTreeSet,
    ffi::OsString,
    io::{self, BufRead, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

use emitters::Target;
use hypercoop::{
    ab_eval::{self, AbEvalRequest},
    config::{self, DispatchPriority, WorkflowMode},
    dispatch::{self, ClientKind, DispatchOptions},
    graph,
    session_client::{SharedSession, open_or_print},
    state::{self, QaResult},
    usage::{self, UsageEntry},
};

const USAGE: &str = "\
Usage: hypercoop init --target <codex|claude|agy|opencode|all> [--mode <auto|strict>] [--force] [--with-git-hook]
     hypercoop init --global [--target <codex|claude|opencode|all>] [--force]
     hypercoop validate [--strict]
     hypercoop status [--json]
     hypercoop approve [--by <name>]
     hypercoop mode [<auto|strict>]
     hypercoop dispatch [--client <codex|claude|opencode|agy>] [--client-limit <N>] [--priority <balanced|time|quota>] [--impl-max <N>] [--research-max <N>] [--json]
     hypercoop graph [--format <mermaid|tree>] [--edges depends,files,ac,state (mermaid only)]
     hypercoop ab-eval [--save] [--json]
     hypercoop ab-eval show <DECISION_ID> [--json]
     hypercoop ready [--max <N>] [--json]
     hypercoop claim <TASK_ID> [--owner <name>] [--no-worktree] [--allow-overlap] [--json]
     hypercoop qa-packet <TASK_ID> [--json]
     hypercoop record-qa <TASK_ID> --result <pass|fail> --summary <text> [--tests <cmd>] [--findings <text>] [--hc-ref <SPEC>]... [--json]
     hypercoop record-usage <TASK_ID> [--role <name>] [--model <name>] [--model-tier <tier>] [--effort <level>] [--reason <text>] [--input-tokens N] [--output-tokens N] [--cache-read-tokens N] [--cache-creation-tokens N] [--usd F] [--quota F] [--json]
     hypercoop usage [--task <TASK_ID>] [--json]
     hypercoop complete <TASK_ID> [--no-merge] [--skip-qa] [--test-cmd <CMD>] [--json]
     hypercoop release <TASK_ID> [--force] [--json]
     hypercoop serve [--listen <address>] [--db <path>] --admin-token-file <path>
     hypercoop session create|join --server <origin> --name <name> --owner <owner> [--secret-file <path>] [--no-browser]
     hypercoop session trust <origin>
     hypercoop admin list [--json] | delete <name> | dashboard  [--server <origin>] [--secret-file <path>]
     hypercoop session leave|rotate|dashboard
     hypercoop dashboard [--no-browser]
     hypercoop session open
     hypercoop session revoke <MEMBER_ID>
     hypercoop session plan check|push [--release-claims] [--json]
     hypercoop session progress <TASK_ID> [--subtasks 1,2] [--percent N] [--note TEXT] [--json]
     hypercoop session complete <TASK_ID> --commit <SHA> --integration-ref <ref> --qa-passed
     hypercoop mcp
     hypercoop setup [--target <codex|claude|agy|opencode|all>] [--local|--global] [--optimize] [--dry-run] [--force]
     hypercoop doctor [--target <codex|claude|agy|opencode|all>]
     hypercoop update [--version <TAG>]

--qa-passed attests that QA passed for the integrated task commit.";

const SUBCOMMANDS: [&str; 24] = [
    "serve",
    "session",
    "admin",
    "init",
    "validate",
    "status",
    "approve",
    "mode",
    "dispatch",
    "graph",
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
    "dashboard",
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
        "serve" => run_serve(rest),
        "session" => run_session(rest),
        "dashboard" => match rest {
            [] => match hypercoop::local_board::serve_foreground(Path::new("."), true) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            },
            [flag] if flag == "--no-browser" => {
                match hypercoop::local_board::serve_foreground(Path::new("."), false) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(error) => {
                        eprintln!("{error}");
                        ExitCode::FAILURE
                    }
                }
            }
            _ => usage_error(),
        },
        "admin" => run_admin(rest),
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
        "graph" => run_graph(rest),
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
                println!(
                    "impl_tiers: worker={}, qa={}, escalation={}, worker_effort={}, qa_effort={}",
                    plan.impl_plan.worker_model_tier,
                    plan.impl_plan.qa_auditor_model_tier,
                    plan.impl_plan.escalation_model_tier,
                    plan.impl_plan.worker_effort,
                    plan.impl_plan.qa_effort
                );
                println!("impl_reason: {}", plan.impl_plan.reason);
                println!(
                    "research: cap={}, tasks={}, model_tier={}, effort={}, context={}, no_heavy_fork={}",
                    plan.research_plan.effective_cap,
                    plan.research_plan.task_count,
                    plan.research_plan.model_tier,
                    plan.research_plan.effort,
                    plan.research_plan.context_mode,
                    plan.research_plan.no_heavy_fork
                );
                let qa = &plan.research_plan.qa;
                println!(
                    "research_qa: mode={}, sample={}, model_tier={}, effort={}, retry={}, escalate={}",
                    qa.mode,
                    qa.sample_size,
                    qa.model_tier,
                    qa.effort,
                    qa.retry_mode,
                    qa.escalate_tier
                );
                println!(
                    "delegation: selection={}, max_step={}, step_up_reasons={}",
                    plan.delegation.selection,
                    plan.delegation.max_step,
                    plan.delegation.step_up_reasons.join(",")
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

fn run_graph(mut args: &[OsString]) -> ExitCode {
    let mut tree = None;
    let mut edges = None;
    while let Some((flag, rest)) = args.split_first() {
        args = rest;
        let Some((val, rest)) = args.split_first() else {
            return usage_error();
        };
        args = rest;
        match (flag.to_str(), val.to_str()) {
            (Some("--format"), Some(name @ ("mermaid" | "tree"))) if tree.is_none() => {
                tree = Some(name == "tree");
            }
            (Some("--edges"), Some(list)) if edges.is_none() => {
                match graph::parse_edge_kinds(list) {
                    Ok(kinds) => edges = Some(kinds),
                    Err(error) => {
                        eprintln!("error: {error}");
                        return ExitCode::from(2);
                    }
                }
            }
            _ => return usage_error(),
        }
    }
    let tree = tree == Some(true);
    if tree && edges.is_some() {
        eprintln!("error: --edges has no effect with --format tree; remove it or use mermaid");
        return ExitCode::from(2);
    }
    let kinds = edges.unwrap_or_else(|| BTreeSet::from([graph::EdgeKind::Depends]));
    match graph::TaskGraph::load(Path::new(".")) {
        Ok(graph) => {
            let text = if tree {
                graph.to_tree()
            } else {
                graph.to_mermaid(&kinds)
            };
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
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

    match SharedSession::load(Path::new(".")) {
        Ok(Some(session)) => return shared_ready(&session, max_override, json),
        Ok(None) => {}
        Err(error) => return shared_error(error),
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

    match SharedSession::load(Path::new(".")) {
        Ok(Some(session)) => {
            if owner.is_some() || no_worktree || allow_overlap {
                eprintln!("local claim options are unavailable in a shared session");
                return ExitCode::from(2);
            }
            return match session.claim(&task_id, Some("cli")) {
                Ok(reservation) => {
                    if json {
                        println!(
                            "{}",
                            serde_json::json!({"backend":"shared", "reservation":reservation})
                        );
                    } else {
                        println!(
                            "shared: claimed {} by {} (reservation {})",
                            reservation.task_id, reservation.owner, reservation.id
                        );
                    }
                    ExitCode::SUCCESS
                }
                Err(error) => shared_error(error),
            };
        }
        Ok(None) => {}
        Err(error) => return shared_error(error),
    }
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
                for artifact in &outcome.research_artifacts {
                    println!("research: {artifact}");
                }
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
                for artifact in &pkt.research_artifacts {
                    println!("research: {artifact}");
                }
                if let Some(b) = &pkt.boost {
                    println!(
                        "boost: rounds={} challenger={}/{}/{}/{} stop={} strong_tier={}",
                        b.rounds,
                        b.challenger.tier,
                        b.challenger.effort,
                        b.challenger.context,
                        b.challenger.evidence,
                        b.stop,
                        b.strong_tier
                    );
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
                    "{}: status={}, attempts={}/{}, escalate={}, step_up={}",
                    outcome.task_id,
                    outcome.status,
                    outcome.attempts,
                    outcome.max_qa_retries,
                    outcome.escalate,
                    outcome.step_up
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
            Some("--reason") if entry.reason.is_none() => {
                let Some((val, rest)) = args.split_first() else {
                    return usage_error();
                };
                let Some(text) = val.to_str() else {
                    return usage_error();
                };
                entry.reason = Some(text.to_owned());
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
                    if !record.reasons.is_empty() {
                        println!("reasons: {}", record.reasons.join("; "));
                    }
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

    match SharedSession::load(Path::new(".")) {
        Ok(Some(_)) => {
            eprintln!("use session complete with a verified commit in a shared session");
            return ExitCode::from(2);
        }
        Ok(None) => {}
        Err(error) => return shared_error(error),
    }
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

    match SharedSession::load(Path::new(".")) {
        Ok(Some(session)) => {
            if force {
                eprintln!("--force is unavailable in a shared session");
                return ExitCode::from(2);
            }
            let view = match session.view() {
                Ok(view) => view,
                Err(error) => return shared_error(error),
            };
            let Some(reservation) = view.reservations.iter().find(|r| r.task_id == task_id) else {
                eprintln!("no active shared reservation for {task_id}");
                return ExitCode::FAILURE;
            };
            return match session.release(&task_id, &reservation.id) {
                Ok(()) => {
                    if json {
                        println!(
                            "{}",
                            serde_json::json!({"backend":"shared", "task_id":task_id, "released":true})
                        );
                    } else {
                        println!("shared: released {task_id}");
                    }
                    ExitCode::SUCCESS
                }
                Err(error) => shared_error(error),
            };
        }
        Ok(None) => {}
        Err(error) => return shared_error(error),
    }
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

fn shared_error(error: impl std::fmt::Display) -> ExitCode {
    eprintln!("{error}");
    ExitCode::FAILURE
}

fn shared_ready(session: &SharedSession, max: Option<usize>, json: bool) -> ExitCode {
    match session.view() {
        Ok(mut view) => {
            if let Some(max) = max {
                view.ready.truncate(max);
            }
            if let Some(notice) = session.checkout_notice(&view) {
                eprintln!("{notice}");
            }
            if json {
                println!(
                    "{}",
                    serde_json::json!({"backend":"shared", "session":view})
                );
            } else {
                println!("backend: shared | session: {}", session.name());
                let ids: Vec<_> = view.ready.iter().map(|t| t.id.as_str()).collect();
                println!(
                    "ready: {}",
                    if ids.is_empty() {
                        "none".into()
                    } else {
                        ids.join(", ")
                    }
                );
                for reservation in view.reservations {
                    println!("active: {} ({})", reservation.task_id, reservation.owner);
                }
            }
            ExitCode::SUCCESS
        }
        Err(error) => shared_error(error),
    }
}

fn run_serve(mut args: &[OsString]) -> ExitCode {
    if let Err(message) = mcp::operator_gate(mcp::current_platform(), &["serve"]) {
        eprintln!("{message}");
        return ExitCode::FAILURE;
    }
    let mut listen = None;
    let mut db = None;
    let mut token_file = None;
    while let Some((flag, rest)) = args.split_first() {
        let Some((value, tail)) = rest.split_first() else {
            return usage_error();
        };
        match flag.to_str() {
            Some("--listen") if listen.is_none() => listen = value.to_str(),
            Some("--db") if db.is_none() => db = Some(Path::new(value)),
            Some("--admin-token-file") if token_file.is_none() => {
                token_file = Some(Path::new(value))
            }
            _ => return usage_error(),
        }
        args = tail;
    }
    let Some(token_file) = token_file else {
        return usage_error();
    };
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        let token = std::fs::read_to_string(token_file)?;
        let listener = std::net::TcpListener::bind(listen.unwrap_or("127.0.0.1:8787"))?;
        if let Ok(address) = listener.local_addr()
            && address.ip().is_loopback()
        {
            // Lets the agent restart this server later; a failed write never stops the server.
            let _ = hypercoop::local_server::write_record(
                &address.to_string(),
                db.unwrap_or(Path::new("sessions.sqlite")),
                token_file,
            );
        }
        let store = hypercoop::session_store::SessionStore::open(
            db.unwrap_or(Path::new("sessions.sqlite")),
        )?;
        hypercoop::session_server::serve(listener, store, token.trim_end_matches(['\r', '\n']))?;
        Ok(())
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => shared_error(error),
    }
}

fn dashboard_text(server: &str, name: &str, token: &str) -> String {
    format!(
        "dashboard: {server}/\nsession: {name}\ncredential: {token}\nKeep this credential private: do not paste it into chats or agent prompts."
    )
}

type JoinArgs<'a> = (&'a str, &'a str, &'a str, bool, Option<&'a str>);

/// Parses `--server`, `--name`, `--owner`, `--secret-file`, and the boolean `--no-browser`,
/// each at most once.
fn parse_join_args(mut args: &[OsString]) -> Option<JoinArgs<'_>> {
    let (mut server, mut name, mut owner, mut no_browser, mut file) =
        (None, None, None, false, None);
    while let Some((flag, rest)) = args.split_first() {
        if flag.to_str() == Some("--no-browser") && !no_browser {
            no_browser = true;
            args = rest;
            continue;
        }
        let (value, tail) = rest.split_first()?;
        let value = value.to_str().filter(|s| !s.is_empty())?;
        match flag.to_str() {
            Some("--server") if server.is_none() => server = Some(value),
            Some("--name") if name.is_none() => name = Some(value),
            Some("--owner") if owner.is_none() => owner = Some(value),
            Some("--secret-file") if file.is_none() => file = Some(value),
            _ => return None,
        }
        args = tail;
    }
    Some((server?, name?, owner?, no_browser, file))
}

/// Asks the human to type `name` and reports whether the line matches it exactly.
fn confirm_name(input: &mut impl BufRead, output: &mut impl Write, name: &str) -> io::Result<bool> {
    write!(output, "Type the session name to confirm deletion: ")?;
    output.flush()?;
    let mut line = String::new();
    input.take(256).read_line(&mut line)?;
    Ok(line.trim_end_matches(['\r', '\n']) == name)
}

fn human_bytes(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < 4 {
        value /= 1024.0;
        unit += 1;
    }
    match unit {
        0 => format!("{bytes} B"),
        _ => format!("{value:.1} {}", ["", "KiB", "MiB", "GiB", "TiB"][unit]),
    }
}

/// Server text is shown without control or invisible formatting characters (escape sequences,
/// bidi overrides, zero-width marks, line separators, BOM).
fn plain(text: &str) -> String {
    text.chars()
        .map(|c| {
            let format = matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}');
            if c.is_control() || format { '?' } else { c }
        })
        .collect()
}

fn print_overview(overview: &hypercoop::session_client::AdminOverview) {
    println!(
        "{:<24} {:<32} {:>7} {:>9} {:>4} {:>10} {:>15} STATUS",
        "NAME", "REPOSITORY", "MEMBERS", "TASKS", "REV", "SIZE", "LAST ACTIVITY"
    );
    for s in &overview.sessions {
        let last = s
            .last_activity_at
            .map_or("unknown".to_owned(), |t| format!("unix {t}"));
        println!(
            "{:<24} {:<32} {:>7} {:>9} {:>4} {:>10} {:>15} {}",
            plain(&s.name),
            plain(&s.repository),
            s.members,
            format!("{}/{}", s.tasks_integrated, s.tasks_total),
            s.plan_revision,
            human_bytes(s.state_bytes),
            last,
            plain(&s.status)
        );
    }
    println!(
        "{} sessions, database {}",
        overview.session_count,
        human_bytes(overview.database_bytes)
    );
}

fn run_admin(args: &[OsString]) -> ExitCode {
    if let Err(message) = mcp::operator_gate(mcp::current_platform(), &["admin"]) {
        eprintln!("{message}");
        return ExitCode::FAILURE;
    }
    use hypercoop::session_client::{AdminSession, admin_dashboard_url, validate_name};
    let Some((action, mut rest)) = args.split_first() else {
        return usage_error();
    };
    let Some(action) = action.to_str() else {
        return usage_error();
    };
    let (mut server, mut file, mut json, mut name) = (None, None, false, None);
    while let Some((arg, tail)) = rest.split_first() {
        let Some(arg) = arg.to_str() else {
            return usage_error();
        };
        rest = tail;
        match arg {
            "--json" if action == "list" && !json => json = true,
            "--server" | "--secret-file" => {
                let Some((value, tail)) = rest.split_first() else {
                    return usage_error();
                };
                let slot = if arg == "--server" {
                    &mut server
                } else {
                    &mut file
                };
                let Some(value) = value.to_str().filter(|_| slot.is_none()) else {
                    return usage_error();
                };
                *slot = Some(value.to_owned());
                rest = tail;
            }
            _ if action == "delete" && !arg.starts_with('-') && name.is_none() => {
                name = Some(arg.to_owned());
            }
            _ => return usage_error(),
        }
    }
    if !matches!(action, "list" | "delete" | "dashboard") || (action == "delete") != name.is_some()
    {
        return usage_error();
    }
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        let server = match server {
            Some(server) => server,
            None => SharedSession::credentials(Path::new("."))?
                .map(|(server, _, _)| server)
                .ok_or("--server is required when no shared session is linked")?,
        };
        let file = match file {
            Some(file) => PathBuf::from(file),
            None => hypercoop::session_client::default_secret_path("admin-token")
                .ok_or("no config directory; use --secret-file")?,
        };
        match action {
            "dashboard" => {
                open_or_print(&admin_dashboard_url(&server, &file)?);
            }
            "list" => {
                let overview = AdminSession::open(&server, &file)?.overview()?;
                if json {
                    println!("{}", serde_json::to_string(&overview)?);
                } else {
                    print_overview(&overview);
                }
            }
            _ => {
                let name = name.unwrap_or_default();
                validate_name(&name)?;
                // Fail closed before any request: only a person at a terminal may confirm.
                let mut tty = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open("/dev/tty")
                    .map_err(|_| "no terminal available; admin delete needs a person to confirm")?;
                let session = AdminSession::open(&server, &file)?;
                let overview = session.overview()?;
                let row = overview
                    .sessions
                    .iter()
                    .find(|s| s.name == name)
                    .ok_or("the server has no session with that name")?;
                writeln!(
                    tty,
                    "This permanently deletes session {} ({} members, {}/{} tasks integrated, {}).",
                    plain(&row.name),
                    row.members,
                    row.tasks_integrated,
                    row.tasks_total,
                    human_bytes(row.state_bytes)
                )?;
                if !confirm_name(&mut io::BufReader::new(tty.try_clone()?), &mut tty, &name)? {
                    return Err("the typed name did not match; nothing was deleted".into());
                }
                session.delete(&name)?;
                println!("deleted session {name}");
            }
        }
        Ok(())
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => shared_error(plain(&error.to_string())),
    }
}

fn run_session(args: &[OsString]) -> ExitCode {
    if args.first().is_some_and(|a| a == "create")
        && let Err(message) = mcp::operator_gate(mcp::current_platform(), &["session", "create"])
    {
        eprintln!("{message}");
        return ExitCode::FAILURE;
    }
    let Some((action, args)) = args.split_first() else {
        return usage_error();
    };
    let Some(action) = action.to_str() else {
        return usage_error();
    };
    if action == "leave" && args.is_empty() {
        return match SharedSession::leave(Path::new(".")) {
            Ok(true) => {
                println!("left shared session");
                ExitCode::SUCCESS
            }
            Ok(false) => {
                println!("no shared session");
                ExitCode::SUCCESS
            }
            Err(error) => shared_error(error),
        };
    }
    if action == "dashboard" && args.is_empty() {
        return match SharedSession::credentials(Path::new(".")) {
            Ok(Some((server, name, token))) => {
                println!("{}", dashboard_text(&server, &name, &token));
                ExitCode::SUCCESS
            }
            Ok(None) => {
                eprintln!("no shared session is linked");
                ExitCode::FAILURE
            }
            Err(error) => shared_error(error),
        };
    }
    if action == "open" && args.is_empty() {
        return match hypercoop::local_server::open_dashboard(Path::new(".")) {
            Ok(result) => {
                if let Some(session) = &result.session {
                    println!("session: {}", plain(session));
                }
                if let Some(server) = &result.server {
                    println!("server: {}", plain(server));
                }
                println!("dashboard_opened: {}", result.opened);
                if let Some(reason) = result.reason {
                    println!("reason: {reason}");
                }
                if let Some(hint) = &result.hint {
                    eprintln!("{}", plain(hint));
                }
                if result.opened {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                }
            }
            Err(error) => shared_error(error),
        };
    }
    if action == "trust" {
        let [origin] = args else {
            return usage_error();
        };
        let Some(origin) = origin.to_str() else {
            return usage_error();
        };
        return match hypercoop::session_client::trust_server(origin) {
            Ok(origin) => {
                println!("trusted {origin}");
                ExitCode::SUCCESS
            }
            Err(error) => shared_error(error),
        };
    }
    if matches!(action, "create" | "join") {
        let Some((server, name, owner, no_browser, secret_file)) = parse_join_args(args) else {
            return usage_error();
        };
        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            if let Some(message) = join_key_error(cfg!(windows), action, secret_file.is_some()) {
                return Err(message.into());
            }
            let mut tty = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/tty")
                .ok();
            let secret = match secret_file {
                Some(path) => hypercoop::session_client::load_secret_file(server, Path::new(path))?
                    .ok_or("the secret file does not exist")?,
                None => read_secret(
                    tty.as_mut()
                        .ok_or("no terminal available; use --secret-file")?,
                    if action == "create" {
                        "Admin token: "
                    } else {
                        "Invitation key: "
                    },
                )?,
            };
            if action == "create" {
                let invitation =
                    SharedSession::create(Path::new("."), server, name, owner, &secret)?;
                if let Some(tty) = tty.as_mut() {
                    writeln!(
                        tty,
                        "Invitation (expires {}):\nserver: {}\nname: {}\nkey: {}",
                        invitation.expires_at, server, name, invitation.key
                    )?;
                } else {
                    let path =
                        hypercoop::session_client::write_invitation(server, name, &invitation)?;
                    println!("Invitation saved to {}", path.display());
                }
            } else {
                SharedSession::join(Path::new("."), server, name, owner, &secret)?;
                match tty.as_mut() {
                    Some(tty) => writeln!(tty, "Joined session {name}")?,
                    None => println!("Joined session {name}"),
                }
            }
            if !no_browser {
                // A failed sign-in step never fails a command that already succeeded.
                if let Ok(url) = SharedSession::dashboard_url(Path::new(".")) {
                    open_or_print(&url);
                }
            }
            Ok(())
        })();
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => shared_error(error),
        };
    }
    let session = match SharedSession::load(Path::new(".")) {
        Ok(Some(session)) => session,
        Ok(None) => {
            eprintln!("no shared session is linked");
            return ExitCode::FAILURE;
        }
        Err(error) => return shared_error(error),
    };
    match (action, args) {
        ("rotate", []) => {
            let result = (|| -> Result<(), Box<dyn std::error::Error>> {
                let mut tty = std::fs::OpenOptions::new().write(true).open("/dev/tty")?;
                let invitation = session.rotate_invitation()?;
                writeln!(
                    tty,
                    "Invitation (expires {}):\nserver: {}\nname: {}\nkey: {}",
                    invitation.expires_at,
                    session.server(),
                    session.name(),
                    invitation.key
                )?;
                Ok(())
            })();
            match result {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => shared_error(error),
            }
        }
        ("plan", [sub, rest @ ..]) if matches!(sub.to_str(), Some("check" | "push")) => {
            let (mut release, mut json) = (false, false);
            for flag in rest {
                match flag.to_str() {
                    Some("--release-claims") if !release => release = true,
                    Some("--json") if !json => json = true,
                    _ => return usage_error(),
                }
            }
            let push = sub == "push";
            let report = if push {
                session.plan_push(release)
            } else {
                session.plan_check(release)
            };
            match report {
                Ok(report) => {
                    if json {
                        println!("{}", serde_json::to_string(&report).unwrap());
                    } else {
                        print_plan_report(push, &report);
                    }
                    ExitCode::SUCCESS
                }
                Err(error) => shared_error(error),
            }
        }
        ("progress", [task, rest @ ..]) => match parse_progress(rest) {
            Some((done, percent, note, json)) => {
                match session.report_progress(
                    &task.to_string_lossy(),
                    done,
                    percent,
                    note.as_deref(),
                ) {
                    Ok(report) => {
                        if json {
                            println!("{}", serde_json::to_string(&report).unwrap());
                        } else {
                            println!(
                                "progress on {}: {} ({})",
                                report.task,
                                report
                                    .progress_percent
                                    .map_or("no percent".into(), |p| format!("{p}%")),
                                report.progress_kind.as_deref().unwrap_or("none"),
                            );
                        }
                        ExitCode::SUCCESS
                    }
                    Err(error) => shared_error(error),
                }
            }
            None => usage_error(),
        },
        ("revoke", [member]) => match member.to_str() {
            Some(member) => match session.revoke(member) {
                Ok(()) => {
                    println!("member revoked");
                    ExitCode::SUCCESS
                }
                Err(error) => shared_error(error),
            },
            None => usage_error(),
        },
        ("complete", [task, flag, commit, ref_flag, integration_ref, qa])
            if flag == "--commit" && ref_flag == "--integration-ref" && qa == "--qa-passed" =>
        {
            match (task.to_str(), commit.to_str(), integration_ref.to_str()) {
                (Some(task), Some(commit), Some(integration_ref)) => {
                    match session.complete(task, commit, integration_ref) {
                        Ok(()) => {
                            println!("shared: completed {task}");
                            ExitCode::SUCCESS
                        }
                        Err(error) => shared_error(error),
                    }
                }
                _ => usage_error(),
            }
        }
        _ => usage_error(),
    }
}

fn print_plan_report(push: bool, report: &hypercoop::session_client::PlanReport) {
    let list = |ids: &[String]| {
        if ids.is_empty() {
            "none".to_owned()
        } else {
            ids.join(", ")
        }
    };
    match (push, report.plan_revision) {
        (true, Some(revision)) => println!("plan pushed: live revision is now {revision}"),
        (true, None) => println!("plan pushed"),
        _ => println!("plan check: the plan is valid; nothing was written"),
    }
    println!("added: {}", list(&report.added));
    println!("changed: {}", list(&report.changed));
    println!("removed: {}", list(&report.removed));
    println!("released claims: {}", list(&report.released));
    let w = &report.warnings;
    println!(
        "critical path: {} -> {}",
        w.critical_path_before, w.critical_path_after
    );
    if !w.tasks_without_files.is_empty() {
        println!(
            "warning: tasks without files: {}",
            list(&w.tasks_without_files)
        );
    }
}

#[allow(clippy::type_complexity)]
fn parse_progress(
    args: &[OsString],
) -> Option<(Option<Vec<u32>>, Option<u8>, Option<String>, bool)> {
    let (mut done, mut percent, mut note, mut json) = (None, None, None, false);
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        match flag.to_str()? {
            "--json" if !json => json = true,
            "--subtasks" if done.is_none() => {
                let value = args.next()?.to_str()?;
                done = Some(
                    value
                        .split(',')
                        .filter(|p| !p.is_empty())
                        .map(|p| p.trim().parse().ok())
                        .collect::<Option<Vec<u32>>>()?,
                );
            }
            "--percent" if percent.is_none() => {
                percent = Some(args.next()?.to_str()?.parse().ok()?)
            }
            "--note" if note.is_none() => note = Some(args.next()?.to_str()?.to_owned()),
            _ => return None,
        }
    }
    Some((done, percent, note, json))
}

/// Windows has no private terminal prompt, so `session join` must get its key from a file.
/// Checked before any file or network access.
fn join_key_error(windows: bool, action: &str, has_file: bool) -> Option<&'static str> {
    (windows && action == "join" && !has_file).then_some(
        "on Windows the invitation key must come from --secret-file (there is no private terminal prompt)",
    )
}

#[cfg(unix)]
fn read_secret(tty: &mut std::fs::File, prompt: &str) -> io::Result<String> {
    use std::process::{Command, Stdio};
    let terminal = tty.try_clone()?;
    let stty = |args: &[&str]| {
        Command::new("stty")
            .args(args)
            .stdin(Stdio::from(terminal.try_clone()?))
            .output()
    };
    let saved = stty(&["-g"])?;
    if !saved.status.success() {
        return Err(io::Error::other("a terminal is required"));
    }
    let settings = String::from_utf8(saved.stdout).map_err(io::Error::other)?;
    let mut input = tty.try_clone()?;
    if !stty(&["-echo", "-icanon", "-isig", "min", "1", "time", "0"])?
        .status
        .success()
    {
        return Err(io::Error::other(
            "could not configure private terminal input",
        ));
    }
    let read = (|| -> io::Result<String> {
        write!(tty, "{prompt}")?;
        tty.flush()?;
        let mut secret = String::new();
        loop {
            let mut byte = [0];
            if input.read(&mut byte)? == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "terminal input ended",
                ));
            }
            match byte[0] {
                b'\r' | b'\n' => return Ok(secret),
                3 | 4 => {
                    return Err(io::Error::new(
                        io::ErrorKind::Interrupted,
                        "input cancelled",
                    ));
                }
                8 | 127 => {
                    secret.pop();
                }
                b'0'..=b'9' | b'a'..=b'f' if secret.len() < 64 => secret.push(byte[0] as char),
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "invalid secret input",
                    ));
                }
            }
        }
    })();
    let restored = stty(&[settings.trim()]);
    if !restored?.status.success() {
        return Err(io::Error::other("could not restore terminal settings"));
    }
    writeln!(tty)?;
    read
}

#[cfg(not(unix))]
fn read_secret(_: &mut std::fs::File, _: &str) -> io::Result<String> {
    Err(io::Error::other(
        "private terminal input is unavailable on this platform",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmation_needs_the_exact_name() {
        let ask = |typed: &str| {
            let mut out = Vec::new();
            confirm_name(&mut typed.as_bytes(), &mut out, "demo-team").unwrap()
        };
        assert!(ask("demo-team\n") && ask("demo-team\r\n") && ask("demo-team"));
        assert!(!ask("") && !ask("demo-team2\n") && !ask(" demo-team\n") && !ask("DEMO-TEAM\n"));
        assert_eq!(human_bytes(1536), "1.5 KiB");
    }

    #[test]
    fn windows_join_needs_a_secret_file() {
        let message = join_key_error(true, "join", false).unwrap();
        assert!(message.contains("--secret-file") && message.contains("Windows"));
        assert!(join_key_error(true, "join", true).is_none());
        assert!(join_key_error(false, "join", false).is_none());
        assert!(join_key_error(true, "create", false).is_none());
    }

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn join_args_accept_no_browser_once_in_any_position() {
        let base = ["--server", "http://x", "--name", "n", "--owner", "o"];
        let plain = args(&base);
        assert_eq!(
            parse_join_args(&plain),
            Some(("http://x", "n", "o", false, None))
        );
        let mut front = vec!["--no-browser"];
        front.extend(base);
        assert_eq!(
            parse_join_args(&args(&front)),
            Some(("http://x", "n", "o", true, None))
        );
        let mut file = base.to_vec();
        file.extend(["--secret-file", "/p"]);
        assert_eq!(parse_join_args(&args(&file)).unwrap().4, Some("/p"));
        file.extend(["--secret-file", "/q"]);
        assert_eq!(parse_join_args(&args(&file)), None);
        let mut back = base.to_vec();
        back.push("--no-browser");
        assert_eq!(parse_join_args(&args(&back)).map(|a| a.3), Some(true));
        back.push("--no-browser");
        assert_eq!(parse_join_args(&args(&back)), None);
        assert_eq!(parse_join_args(&args(&["--no-browser"])), None);
        assert_eq!(parse_join_args(&args(&["--no-browser=1"])), None);
    }
}
