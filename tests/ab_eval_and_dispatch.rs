use std::{fs, path::Path};

use hypercoop::{
    ab_eval::{
        AbEvalRequest, AbJudging, AbPosition, AbScores, AbWinner, OrderJudgment, evaluate,
        load_decision,
    },
    config::{self, CONFIG_PATH, Config, DispatchPriority, WorkflowMode},
    contracts::{self, CriterionSpec},
    dispatch::{
        ARTIFACTS_DIR, ClientKind, DispatchOptions, ExecutionOrder, ImplStrategy, analyze_dag,
        dispatch_plan,
    },
    specs::{Task, TaskClass, compute_waves, files_overlap, parse_task, tasks_conflict_for_class},
    usage::{USAGE_DIR, UsageEntry, load_task_usage, record_usage, summarize_usage},
};

fn write_contracts(root: &Path, prd_ac_lines: &str, tasks_lines: &str) {
    fs::create_dir_all(root.join("docs")).unwrap();
    fs::write(
        root.join("docs/PRD.md"),
        format!(
            "## Objective\nShip feature.\n## Scope\nCLI.\n## Out of Scope\nWeb.\n## User Stories\nAs a user.\n## Edge Cases\nNot applicable: fixed.\n## Acceptance Criteria\n{prd_ac_lines}\n"
        ),
    )
    .unwrap();
    fs::write(
        root.join("docs/ARCHITECTURE.md"),
        "## Stack\nRust.\n## Directory Structure\nsrc/\n## Data Model\nNot applicable: stateless.\n## API/CLI Contracts\nhypercoop\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/TASKS.md"),
        format!("## Tasks\n{tasks_lines}\n"),
    )
    .unwrap();
}

fn make_ab_request(
    id: &str,
    ab_winner: AbWinner,
    ba_winner: AbWinner,
    err_a: bool,
    err_b: bool,
    scores: Option<(AbScores, AbScores)>,
) -> AbEvalRequest {
    AbEvalRequest {
        id: id.into(),
        topic: "Select state persistence format".into(),
        criteria: vec!["Atomic writes".into(), "Human debuggability".into()],
        evidence_packet: "Neutral benchmark packet comparing JSON vs SQLite.".into(),
        position_a: AbPosition {
            label: "Per-task JSON files".into(),
            summary: "Store one JSON file per task with atomic tempfile rename.".into(),
            isolated: true,
        },
        position_b: AbPosition {
            label: "Single SQLite DB".into(),
            summary: "Store all task rows in an embedded SQLite database.".into(),
            isolated: true,
        },
        judging: AbJudging {
            order_ab: OrderJudgment {
                winner: ab_winner,
                rationale: "Evaluated in A then B order.".into(),
                scores: scores.map(|(ab, _)| ab),
                material_error_a: err_a,
                material_error_b: false,
            },
            order_ba: OrderJudgment {
                winner: ba_winner,
                rationale: "Evaluated in B then A order.".into(),
                scores: scores.map(|(_, ba)| ba),
                material_error_a: false,
                material_error_b: err_b,
            },
        },
    }
}

#[test]
fn config_backward_compatibility_validation_and_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".hypercoop")).unwrap();
    let path = dir.path().join(CONFIG_PATH);

    // Legacy v1 config without adaptive fields loads cleanly with defaults.
    fs::write(
        &path,
        "schema_version = 1\nmode = \"strict\"\nmax_parallel = 4\nmax_qa_retries = 2\nworktree_dir = \".hypercoop/worktrees\"\n",
    )
    .unwrap();
    let loaded = config::load(dir.path()).unwrap();
    assert_eq!(loaded.mode, WorkflowMode::Strict);
    assert_eq!(loaded.impl_max_parallel, 4);
    assert_eq!(loaded.research_max_parallel, 12);
    assert_eq!(loaded.dispatch_priority, DispatchPriority::Balanced);
    assert_eq!(loaded.client_concurrency_limit, None);
    assert_eq!(loaded.integration_test_cmd, None);

    // Invalid new fields are rejected.
    for bad in [
        "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \".hypercoop/worktrees\"\nimpl_max_parallel = 0\n",
        "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \".hypercoop/worktrees\"\nimpl_max_parallel = 5\n",
        "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \".hypercoop/worktrees\"\nresearch_max_parallel = 0\n",
        "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \".hypercoop/worktrees\"\nresearch_max_parallel = 17\n",
        "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \".hypercoop/worktrees\"\ndispatch_priority = \"fastest\"\n",
        "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \".hypercoop/worktrees\"\nclient_concurrency_limit = 0\n",
        "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \".hypercoop/worktrees\"\nintegration_test_cmd = \"   \"\n",
        "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \".hypercoop/worktrees\"\nunknown_key = 1\n",
    ] {
        fs::write(&path, bad).unwrap();
        assert!(
            config::load(dir.path()).is_err(),
            "expected failure for:\n{bad}"
        );
    }

    // Roundtrip with all adaptive fields set.
    let custom = Config {
        schema_version: 1,
        mode: WorkflowMode::Auto,
        max_parallel: 8,
        max_qa_retries: 4,
        worktree_dir: ".hypercoop/worktrees".into(),
        impl_max_parallel: 3,
        research_max_parallel: 16,
        dispatch_priority: DispatchPriority::Quota,
        client_concurrency_limit: Some(10),
        integration_test_cmd: Some("cargo test --locked".into()),
        roles: Default::default(),
        dashboard: Default::default(),
    };
    config::save(dir.path(), &custom).unwrap();
    assert_eq!(config::load(dir.path()).unwrap(), custom);
}

#[test]
fn specs_parses_task_class_in_either_order_and_enforces_class_conflicts() {
    let t_default = parse_task(
        "docs/TASKS.md",
        1,
        "- [ ] T001: Implement auth | depends: - | accepts: AC-001 | files: src/auth.rs",
    )
    .unwrap();
    assert_eq!(t_default.class, TaskClass::Impl);

    let t_files_then_class = parse_task(
        "docs/TASKS.md",
        2,
        "- [ ] T002: Explore API | depends: - | accepts: AC-002 | files: - | class: research",
    )
    .unwrap();
    assert_eq!(t_files_then_class.class, TaskClass::Research);
    assert!(t_files_then_class.files.is_empty());

    let t_class_then_files = parse_task(
        "docs/TASKS.md",
        3,
        "- [ ] T003: Audit docs | depends: T002 | accepts: AC-003 | class: read-only | files: docs/PRD.md",
    )
    .unwrap();
    assert_eq!(t_class_then_files.class, TaskClass::Research);
    assert_eq!(t_class_then_files.files, vec!["docs/PRD.md"]);

    let t_class_only = parse_task(
        "docs/TASKS.md",
        4,
        "- [ ] T004: Explicit impl | depends: - | accepts: AC-001 | class: impl",
    )
    .unwrap();
    assert_eq!(t_class_only.class, TaskClass::Impl);

    // Reject duplicates, unknown keys, and invalid class values with line diagnostics.
    for bad in [
        "- [ ] T005: Bad class | depends: - | accepts: AC-001 | class: unknown",
        "- [ ] T005: Empty class | depends: - | accepts: AC-001 | class: ",
        "- [ ] T005: Dup class | depends: - | accepts: AC-001 | class: impl | class: research",
        "- [ ] T005: Dup files | depends: - | accepts: AC-001 | files: a.rs | files: b.rs",
        "- [ ] T005: Unknown key | depends: - | accepts: AC-001 | class: impl | tier: fast",
    ] {
        let diag = parse_task("docs/TASKS.md", 12, bad).unwrap_err();
        assert!(diag.to_string().starts_with("docs/TASKS.md:12: "), "{diag}");
    }

    // Pure files_overlap returns false for empty files, while tasks_conflict_for_class couples empty-files Impl tasks.
    let impl_empty_a = parse_task(
        "docs/TASKS.md",
        5,
        "- [ ] T005: Impl A | depends: - | accepts: AC-001",
    )
    .unwrap();
    let impl_empty_b = parse_task(
        "docs/TASKS.md",
        6,
        "- [ ] T006: Impl B | depends: - | accepts: AC-001",
    )
    .unwrap();
    let impl_explicit = t_default;
    let research_empty = t_files_then_class;
    let research_explicit = t_class_then_files;

    assert!(!files_overlap(&impl_empty_a.files, &impl_explicit.files));
    assert!(tasks_conflict_for_class(&impl_empty_a, &impl_empty_b));
    assert!(tasks_conflict_for_class(&impl_empty_a, &impl_explicit));
    assert!(!tasks_conflict_for_class(&research_empty, &impl_empty_a));
    assert!(!tasks_conflict_for_class(
        &research_explicit,
        &research_empty
    ));
}

#[test]
fn contracts_validate_with_task_class_and_resolve_prd_criteria() {
    let dir = tempfile::tempdir().unwrap();
    write_contracts(
        dir.path(),
        concat!(
            "- **AC-001**: Supports blind A/B evaluation.\n",
            "<!-- - AC-999: Commented out criterion -->\n",
            "- `AC-002`: Adaptive dispatch separates impl and research.\n",
        ),
        concat!(
            "- [ ] T001: Explore specs | depends: - | accepts: AC-002 | class: read-only | files: -\n",
            "- [ ] T002: Implement dispatch | depends: T001 | accepts: AC-001, AC-002 | files: src/dispatch.rs | class: impl\n",
        ),
    );

    let inspection = contracts::inspect_project(dir.path());
    assert!(inspection.errors.is_empty(), "{:?}", inspection.errors);
    assert_eq!(inspection.tasks.len(), 2);
    assert_eq!(inspection.tasks[0].class, TaskClass::Research);
    assert_eq!(inspection.tasks[1].class, TaskClass::Impl);

    let resolved =
        contracts::resolve_criteria(dir.path(), &["AC-001".into(), "AC-002".into()]).unwrap();
    assert_eq!(
        resolved,
        vec![
            CriterionSpec {
                id: "AC-001".into(),
                description: "Supports blind A/B evaluation.".into(),
            },
            CriterionSpec {
                id: "AC-002".into(),
                description: "Adaptive dispatch separates impl and research.".into(),
            },
        ]
    );
}

#[test]
fn ab_eval_two_order_verdicts_validation_and_persistence() {
    let dir = tempfile::tempdir().unwrap();

    // Consistent A win across both orders.
    let req_a = make_ab_request(
        "DEC-001",
        AbWinner::A,
        AbWinner::A,
        false,
        false,
        Some((AbScores { a: 9.0, b: 7.0 }, AbScores { a: 8.5, b: 7.5 })),
    );
    let out_a = evaluate(dir.path(), &req_a, true).unwrap();
    assert_eq!(out_a.final_verdict, AbWinner::A);
    assert!(out_a.order_consistent);
    assert_eq!(out_a.averaged_scores, Some(AbScores { a: 8.75, b: 7.25 }));
    assert_eq!(
        out_a.saved_path.as_deref(),
        Some(".hypercoop/decisions/DEC-001.json")
    );
    let loaded = load_decision(dir.path(), "DEC-001").unwrap().unwrap();
    assert_eq!(loaded.final_verdict, AbWinner::A);
    assert_eq!(loaded.averaged_scores, out_a.averaged_scores);

    // Consistent B win.
    let req_b = make_ab_request("DEC-002", AbWinner::B, AbWinner::B, false, false, None);
    let out_b = evaluate(dir.path(), &req_b, false).unwrap();
    assert_eq!(out_b.final_verdict, AbWinner::B);
    assert!(out_b.order_consistent);
    assert!(out_b.saved_path.is_none());
    assert!(load_decision(dir.path(), "DEC-002").unwrap().is_none());

    // Order disagreement forces Tie.
    let req_disagree = make_ab_request("DEC-003", AbWinner::A, AbWinner::B, false, false, None);
    let out_disagree = evaluate(dir.path(), &req_disagree, false).unwrap();
    assert_eq!(out_disagree.final_verdict, AbWinner::Tie);
    assert!(!out_disagree.order_consistent);

    // Either order Tie forces Tie.
    let req_one_tie = make_ab_request("DEC-004", AbWinner::A, AbWinner::Tie, false, false, None);
    let out_one_tie = evaluate(dir.path(), &req_one_tie, false).unwrap();
    assert_eq!(out_one_tie.final_verdict, AbWinner::Tie);
    assert!(!out_one_tie.order_consistent);

    // Material error on winning candidate disqualifies consistent winner.
    let req_err = make_ab_request("DEC-005", AbWinner::A, AbWinner::A, true, false, None);
    let out_err = evaluate(dir.path(), &req_err, false).unwrap();
    assert_eq!(out_err.final_verdict, AbWinner::Tie);
    assert!(out_err.order_consistent);

    // Validation checks: non-isolated position, identical summaries, invalid score, invalid id.
    let mut non_isolated = req_a.clone();
    non_isolated.position_b.isolated = false;
    assert!(evaluate(dir.path(), &non_isolated, false).is_err());

    let mut same_summary = req_a.clone();
    same_summary.position_b.summary = same_summary.position_a.summary.clone();
    assert!(evaluate(dir.path(), &same_summary, false).is_err());

    let mut bad_score = req_a.clone();
    bad_score.judging.order_ab.scores = Some(AbScores { a: 10.5, b: 5.0 });
    assert!(evaluate(dir.path(), &bad_score, false).is_err());

    let mut bad_id = req_a.clone();
    bad_id.id = "../escape".into();
    assert!(evaluate(dir.path(), &bad_id, false).is_err());

    // Reject symlinks under .hypercoop/decisions.
    #[cfg(unix)]
    {
        use hypercoop::ab_eval::DECISIONS_DIR;
        use std::os::unix::fs::symlink;
        let sym_dir = tempfile::tempdir().unwrap();
        let target = sym_dir.path().join("outside.json");
        fs::write(&target, "{}").unwrap();
        fs::create_dir_all(sym_dir.path().join(DECISIONS_DIR)).unwrap();
        symlink(
            &target,
            sym_dir.path().join(DECISIONS_DIR).join("DEC-SYM.json"),
        )
        .unwrap();
        let sym_req = make_ab_request("DEC-SYM", AbWinner::A, AbWinner::A, false, false, None);
        assert!(evaluate(sym_dir.path(), &sym_req, true).is_err());
        assert!(load_decision(sym_dir.path(), "DEC-SYM").is_err());
    }
}

fn task(id: &str, deps: &[&str], files: &[&str], class: TaskClass) -> Task {
    Task {
        id: id.into(),
        description: format!("Task {id}"),
        completed: false,
        dependencies: deps.iter().map(|&s| s.into()).collect(),
        acceptance: vec!["AC-001".into()],
        files: files.iter().map(|&s| s.into()).collect(),
        class,
        subtasks: Vec::new(),
        milestone: None,
        boost: None,
    }
}

#[test]
fn dispatch_routes_coupled_or_small_impl_dags_to_s_plus_v() {
    let cfg = Config::default();
    let opts = DispatchOptions::default();

    // 1. Single impl task -> S+V.
    let single = vec![task("T001", &[], &["src/a.rs"], TaskClass::Impl)];
    let plan = analyze_dag(&single, &cfg, &opts).unwrap();
    assert_eq!(plan.impl_plan.strategy, ImplStrategy::SPlusV);
    assert_eq!(plan.impl_plan.execution_order, ExecutionOrder::Sequential);
    assert_eq!(plan.impl_plan.effective_cap, 1);

    // 2. Sequential chain -> critical_path_gain == 0 -> S+V.
    let chain = vec![
        task("T001", &[], &["src/a.rs"], TaskClass::Impl),
        task("T002", &["T001"], &["src/b.rs"], TaskClass::Impl),
        task("T003", &["T002"], &["src/c.rs"], TaskClass::Impl),
    ];
    let plan = analyze_dag(&chain, &cfg, &opts).unwrap();
    assert_eq!(plan.impl_plan.strategy, ImplStrategy::SPlusV);
    assert_eq!(plan.impl_plan.critical_path_gain, 0);
    assert_eq!(plan.impl_plan.effective_cap, 1);

    // 3. Overlapping files -> max_disjoint_width == 1 -> S+V.
    let overlapping = vec![
        task("T001", &[], &["src"], TaskClass::Impl),
        task("T002", &[], &["src/sub/mod.rs"], TaskClass::Impl),
    ];
    let plan = analyze_dag(&overlapping, &cfg, &opts).unwrap();
    assert_eq!(plan.impl_plan.strategy, ImplStrategy::SPlusV);
    assert_eq!(plan.impl_plan.max_disjoint_width, 1);

    // 4. Empty files on Impl tasks are treated as coupled/serial -> S+V.
    let empty_files = vec![
        task("T001", &[], &[], TaskClass::Impl),
        task("T002", &[], &[], TaskClass::Impl),
    ];
    let plan = analyze_dag(&empty_files, &cfg, &opts).unwrap();
    assert_eq!(plan.impl_plan.strategy, ImplStrategy::SPlusV);
    assert_eq!(plan.impl_plan.max_disjoint_width, 0);
    assert_eq!(
        plan.impl_plan.coupled_empty_files_tasks,
        vec!["T001", "T002"]
    );

    // 5. Quota priority and client_limit=1 both force S+V even on disjoint DAGs.
    let disjoint = vec![
        task("T001", &[], &["src/a.rs"], TaskClass::Impl),
        task("T002", &[], &["src/b.rs"], TaskClass::Impl),
    ];
    let quota_plan = analyze_dag(
        &disjoint,
        &cfg,
        &DispatchOptions {
            priority: Some(DispatchPriority::Quota),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(quota_plan.impl_plan.strategy, ImplStrategy::SPlusV);
    assert_eq!(quota_plan.impl_plan.effective_cap, 1);

    let limit_one_plan = analyze_dag(
        &disjoint,
        &cfg,
        &DispatchOptions {
            client_limit: Some(1),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(limit_one_plan.impl_plan.strategy, ImplStrategy::SPlusV);
    assert_eq!(limit_one_plan.impl_plan.effective_cap, 1);
}

#[test]
fn dispatch_routes_disjoint_impl_waves_and_high_concurrency_research() {
    let dir = tempfile::tempdir().unwrap();
    write_contracts(
        dir.path(),
        "- AC-001: Works.\n",
        concat!(
            "- [ ] T001: Research auth | depends: - | accepts: AC-001 | class: research\n",
            "- [ ] T002: Research db | depends: - | accepts: AC-001 | class: read-only\n",
            "- [ ] T003: Core module | depends: T001, T002 | accepts: AC-001 | files: src/core.rs\n",
            "- [ ] T004: API handler | depends: T003 | accepts: AC-001 | files: src/api.rs\n",
            "- [ ] T005: CLI command | depends: T003 | accepts: AC-001 | files: src/cli.rs\n",
            "- [ ] T006: MCP tool | depends: T003 | accepts: AC-001 | files: src/mcp.rs\n",
            "- [ ] T007: Docs page | depends: T003 | accepts: AC-001 | files: docs/guide.md\n",
            "- [ ] T008: Extra crate | depends: T003 | accepts: AC-001 | files: src/extra.rs\n",
        ),
    );
    config::save(
        dir.path(),
        &Config {
            impl_max_parallel: 4,
            research_max_parallel: 16,
            ..Config::default()
        },
    )
    .unwrap();

    // T003 has 5/6 (83% > 40%) Impl dependents -> flagged as hub in wave 1,
    // while wave 2 has 5 disjoint Impl tasks (capped conservatively at 4).
    let plan = dispatch_plan(
        dir.path(),
        &DispatchOptions {
            client: Some(ClientKind::Claude),
            ..Default::default()
        },
    )
    .unwrap();

    assert_eq!(plan.impl_plan.strategy, ImplStrategy::ParallelWaves);
    assert_eq!(
        plan.impl_plan.execution_order,
        ExecutionOrder::ProducerToConsumer
    );
    assert_eq!(plan.impl_plan.effective_cap, 4);
    assert_eq!(plan.impl_plan.hub_tasks, vec!["T003"]);
    assert_eq!(plan.impl_plan.max_disjoint_width, 5);
    assert_eq!(plan.impl_plan.worker_model_tier, "standard");
    assert_eq!(plan.impl_plan.qa_auditor_model_tier, "standard");
    assert_eq!(plan.impl_plan.escalation_model_tier, "strong");
    assert_eq!(plan.impl_plan.worker_effort, "medium");
    assert_eq!(plan.impl_plan.qa_effort, "medium");
    assert_eq!(plan.waves.len(), 3);
    assert_eq!(plan.waves[0].research_task_ids, vec!["T001", "T002"]);
    assert_eq!(plan.waves[1].impl_task_ids, vec!["T003"]);
    assert_eq!(plan.waves[1].hub_task_ids, vec!["T003"]);
    assert_eq!(
        plan.waves[2].impl_task_ids,
        vec!["T004", "T005", "T006", "T007", "T008"]
    );

    // Research routing verifies clean context, cheapest viable model, artifact pointers, and strong model reservation.
    assert_eq!(plan.research_plan.effective_cap, 16);
    assert_eq!(plan.research_plan.model_tier, "cheapest_viable");
    assert_eq!(plan.research_plan.effort, "medium");
    let qa = &plan.research_plan.qa;
    assert_eq!((qa.mode.as_str(), qa.sample_size), ("sampled", 8));
    assert_eq!(qa.model_tier, "cheapest_viable");
    assert_eq!(qa.effort, "medium");
    assert_eq!(qa.retry_mode, "delta");
    assert_eq!(qa.escalate_tier, "standard");
    assert_eq!(plan.research_plan.context_mode, "fresh_clean");
    assert!(plan.research_plan.no_heavy_fork);
    assert_eq!(
        plan.research_plan.return_contract,
        "compact_summary_and_pointer"
    );
    assert_eq!(
        plan.research_plan.strong_model_reserved_for,
        vec!["synthesis"]
    );
    assert_eq!(plan.delegation.selection, "lead_chooses");
    assert_eq!(plan.delegation.max_step, 1);
    assert_eq!(
        plan.delegation.step_up_reasons,
        ["qa_step_up", "disputed_verdict", "named_risk"]
    );
    assert_eq!(plan.research_plan.tasks.len(), 2);
    assert_eq!(
        plan.research_plan.tasks[0].artifact_path,
        format!("{ARTIFACTS_DIR}/T001.md")
    );
    assert_eq!(
        plan.research_plan.tasks[1].artifact_path,
        format!("{ARTIFACTS_DIR}/T002.md")
    );

    // Client limit bounds both classes, and Quota priority caps Research at <= 4.
    let limited = dispatch_plan(
        dir.path(),
        &DispatchOptions {
            client_limit: Some(3),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(limited.impl_plan.effective_cap, 3);
    assert_eq!(limited.research_plan.effective_cap, 3);

    let quota = dispatch_plan(
        dir.path(),
        &DispatchOptions {
            priority: Some(DispatchPriority::Quota),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(quota.impl_plan.effective_cap, 1);
    assert_eq!(quota.research_plan.effective_cap, 4);

    // Cyclic DAG is rejected.
    let cyclic = vec![
        task("T001", &["T002"], &["src/a.rs"], TaskClass::Impl),
        task("T002", &["T001"], &["src/b.rs"], TaskClass::Impl),
    ];
    assert!(compute_waves(&cyclic).is_err());
    assert!(analyze_dag(&cyclic, &Config::default(), &DispatchOptions::default()).is_err());
}

#[test]
fn usage_persists_preserves_non_null_fields_and_summarizes_run() {
    let dir = tempfile::tempdir().unwrap();

    // First entry records role, model, input/output tokens, usd.
    let first = record_usage(
        dir.path(),
        "T001",
        UsageEntry {
            role: Some("worker".into()),
            model: Some("claude-sonnet".into()),
            model_tier: Some("standard".into()),
            effort: Some("medium".into()),
            input_tokens: Some(1200),
            output_tokens: Some(300),
            usd: Some(0.025),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(first.total_tokens, None);
    assert!(first.unknown.contains(&"quota".to_owned()));
    assert!(
        first
            .unknown
            .contains(&"cache_read_input_tokens".to_owned())
    );

    // Second entry with None values never erases earlier non-null fields, and adds cache/quota.
    let second = record_usage(
        dir.path(),
        "T001",
        UsageEntry {
            role: None,
            model: None,
            model_tier: None,
            effort: None,
            input_tokens: Some(100),
            output_tokens: None,
            cache_read_input_tokens: Some(400),
            usd: None,
            quota: Some(1.25),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(second.role.as_deref(), Some("worker"));
    assert_eq!(second.model.as_deref(), Some("claude-sonnet"));
    // Partial coverage is unknown, with the observed subtotal kept apart.
    assert_eq!(second.input_tokens, Some(1300));
    assert_eq!(second.output_tokens, None);
    assert_eq!(second.cache_read_input_tokens, None);
    assert_eq!(second.total_tokens, None);
    assert_eq!(second.usd, None);
    assert_eq!(second.quota, None);
    assert_eq!(second.entries_count, 2);
    assert!(second.unknown.contains(&"quota".to_owned()));
    assert!(second.unknown.contains(&"output_tokens".to_owned()));
    assert_eq!(second.partial["output_tokens"].subtotal, 300.0);
    assert_eq!(second.partial["output_tokens"].reporting, 1);
    assert_eq!(second.partial["output_tokens"].total, 2);

    // Second task with only research usage.
    record_usage(
        dir.path(),
        "T002",
        UsageEntry {
            role: Some("worker".into()),
            model: Some("haiku".into()),
            model_tier: Some("cheapest_viable".into()),
            input_tokens: Some(500),
            output_tokens: Some(100),
            ..Default::default()
        },
    )
    .unwrap();

    let summary = summarize_usage(dir.path()).unwrap();
    assert_eq!(summary.tasks.len(), 2);
    assert_eq!(summary.entries_count, 3);
    assert_eq!(summary.input_tokens, Some(1800));
    assert_eq!(summary.output_tokens, None);
    assert_eq!(summary.total_tokens, None);
    assert_eq!(summary.usd, None);
    assert!(summary.unknown.contains(&"output_tokens".to_owned()));
    assert!(summary.partial.contains_key("output_tokens"));

    let stored = load_task_usage(dir.path(), "T001").unwrap().unwrap();
    assert_eq!(stored.entries.len(), 2);

    // Validation rejects negative, NaN, Inf, empty fields, and bad task IDs.
    for bad in [
        UsageEntry {
            usd: Some(-0.01),
            ..Default::default()
        },
        UsageEntry {
            usd: Some(f64::NAN),
            ..Default::default()
        },
        UsageEntry {
            quota: Some(f64::INFINITY),
            ..Default::default()
        },
        UsageEntry {
            model: Some("   ".into()),
            ..Default::default()
        },
    ] {
        assert!(record_usage(dir.path(), "T001", bad).is_err());
    }
    assert!(record_usage(dir.path(), "BAD", UsageEntry::default()).is_err());

    // Lock file blocks concurrent update.
    let lock_path = dir.path().join(USAGE_DIR).join("T001.lock");
    fs::write(&lock_path, "pid=999\n").unwrap();
    assert!(
        record_usage(dir.path(), "T001", UsageEntry::default())
            .unwrap_err()
            .contains("locked")
    );
    fs::remove_file(&lock_path).unwrap();
}

#[test]
fn boost_exposed_in_dispatch_json_and_omitted_when_absent() {
    let cfg = Config::default();
    let mut boosted = task("T001", &[], &["src/a.rs"], TaskClass::Impl);
    boosted.boost = Some(2);
    let plain = task("T002", &[], &["src/b.rs"], TaskClass::Impl);
    let plan = analyze_dag(&[boosted, plain], &cfg, &DispatchOptions::default()).unwrap();
    let v = serde_json::to_value(&plan).unwrap();
    let routes = v["boost_tasks"].as_array().unwrap();
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0]["task_id"], "T001");
    let b = &routes[0]["boost"];
    assert_eq!(b["rounds"], 2);
    assert_eq!(b["challenger"]["tier"], "standard");
    assert_eq!(b["challenger"]["effort"], "low");
    assert_eq!(b["challenger"]["context"], "clean");
    assert_eq!(b["challenger"]["evidence"], "executable repro");
    assert_eq!(b["stop"], "no new failing evidence or N rounds");
    assert_eq!(b["strong_tier"], "only after a disputed verdict");

    let none = analyze_dag(
        &[task("T003", &[], &["src/c.rs"], TaskClass::Impl)],
        &cfg,
        &DispatchOptions::default(),
    )
    .unwrap();
    assert!(
        serde_json::to_value(&none)
            .unwrap()
            .get("boost_tasks")
            .is_none()
    );

    let snap = hypercoop::state::TaskSnapshot::from(&{
        let mut t = task("T004", &[], &[], TaskClass::Impl);
        t.boost = Some(3);
        t
    });
    assert_eq!(serde_json::to_value(&snap).unwrap()["boost"]["rounds"], 3);
    let snap = hypercoop::state::TaskSnapshot::from(&task("T005", &[], &[], TaskClass::Impl));
    assert!(serde_json::to_value(&snap).unwrap().get("boost").is_none());
}

#[test]
fn dispatch_accepts_opencode_client() {
    assert_eq!(ClientKind::parse("opencode"), Some(ClientKind::Opencode));
    assert_eq!(ClientKind::Opencode.as_str(), "opencode");
    assert_eq!(ClientKind::Opencode.to_string(), "opencode");
    assert_eq!(
        serde_json::to_value(ClientKind::Opencode).unwrap(),
        "opencode"
    );
    let dir = tempfile::tempdir().unwrap();
    write_contracts(
        dir.path(),
        "- AC-001: Works.\n",
        "- [ ] T001: One | depends: - | accepts: AC-001 | files: src/a.rs\n",
    );
    config::save(dir.path(), &Config::default()).unwrap();
    let plan = dispatch_plan(
        dir.path(),
        &DispatchOptions {
            client: Some(ClientKind::Opencode),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(plan.waves.len(), 1);
}
