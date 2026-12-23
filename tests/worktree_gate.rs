use std::{fs, path::Path, process::Command};

use hypercoop::{
    config::{self, Config, DispatchPriority},
    dispatch::{ARTIFACTS_DIR, ExecutionOrder, ImplStrategy},
    specs::TaskClass,
    state::{
        HypercompactEvidenceRef, QaResult, TaskState, claim_task, complete_task,
        complete_task_with_gate, load, parse_hc_ref_spec, qa_packet, ready_overview,
        ready_overview_on, record_qa, record_qa_with_evidence, validate_hc_ref,
        verify_hc_ref_with_path,
    },
    worktree::{self, INTEGRATION_LOCK_PATH, IntegrationLock, MergeResult},
};

/// Gate command that succeeds when `file` exists (shell portable: `sh` or `cmd`).
fn has_file(file: &str) -> String {
    if cfg!(windows) {
        format!("type {file} >nul")
    } else {
        format!("test -f {file}")
    }
}

/// Gate command that succeeds when `file` contains `text`.
fn has_text(text: &str, file: &str) -> String {
    if cfg!(windows) {
        format!("findstr /C:\"{text}\" {} >nul", file.replace('/', "\\"))
    } else {
        format!("grep -q '{text}' {file}")
    }
}

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn setup_contracts(root: &Path, prd_ac_lines: &str, tasks_lines: &str) {
    fs::create_dir_all(root.join("docs")).unwrap();
    fs::write(
        root.join("docs/PRD.md"),
        format!(
            "## Objective\nShip converged hypercoop.\n## Scope\nCLI and MCP.\n## Out of Scope\nWeb UI.\n## User Stories\nAs a developer, I want isolated QA and gated merges.\n## Edge Cases\nNot applicable: deterministic.\n## Acceptance Criteria\n{prd_ac_lines}\n"
        ),
    )
    .unwrap();
    fs::write(
        root.join("docs/ARCHITECTURE.md"),
        "## Stack\nRust.\n## Directory Structure\nsrc/\n## Data Model\nNot applicable: json files.\n## API/CLI Contracts\nhypercoop\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/TASKS.md"),
        format!("## Tasks\n{tasks_lines}\n"),
    )
    .unwrap();
}

fn init_git_project(prd_ac_lines: &str, tasks_lines: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    setup_contracts(dir.path(), prd_ac_lines, tasks_lines);
    git(dir.path(), &["init", "-b", "main"]);
    git(dir.path(), &["config", "user.name", "Test User"]);
    git(dir.path(), &["config", "user.email", "test@example.com"]);
    git(dir.path(), &["add", "docs"]);
    git(dir.path(), &["commit", "-m", "initial contracts"]);
    dir
}

#[test]
fn qa_packet_is_isolated_and_handles_impl_and_research() {
    let repo = init_git_project(
        "- AC-001: Implement greeting helper cleanly.\n- AC-002: Document findings in artifact.\n",
        concat!(
            "- [ ] T001: Add greeting | depends: - | accepts: AC-001 | files: src/greet.rs\n",
            "- [ ] T002: Research caching | depends: - | accepts: AC-002 | class: research | files: -\n",
        ),
    );
    let root = repo.path();

    // Add manifests and integration_test_cmd so test_hints are deterministic.
    fs::write(root.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
    fs::write(root.join("package.json"), "{}\n").unwrap();
    fs::write(root.join("pnpm-lock.yaml"), "lockfileVersion: '9.0'\n").unwrap();
    config::save(
        root,
        &Config {
            integration_test_cmd: Some("cargo test --locked".into()),
            ..Config::default()
        },
    )
    .unwrap();
    git(
        root,
        &[
            "add",
            "Cargo.toml",
            "package.json",
            "pnpm-lock.yaml",
            ".hypercoop/config.toml",
        ],
    );
    git(root, &["commit", "-m", "add manifests"]);

    // Claim T001 with an explicit worker owner and prior QA fail/trace note.
    let claimed = claim_task(root, "T001", Some("secret-worker-trace-id"), true, false).unwrap();
    let wt_abs = root.join(claimed.worktree.as_deref().unwrap());
    fs::create_dir_all(wt_abs.join("src")).unwrap();
    fs::write(
        wt_abs.join("src/greet.rs"),
        "pub fn hello() -> &'static str { \"hi\" }\n",
    )
    .unwrap();
    git(&wt_abs, &["add", "src/greet.rs"]);
    git(&wt_abs, &["commit", "-m", "add greet"]);

    // Record a failed QA attempt with sensitive findings, then resume, to ensure QaAuditPacket omits worker traces/owner/prior reports.
    record_qa(
        root,
        "T001",
        QaResult::Fail,
        "secret-prior-qa-summary",
        Some("cargo test"),
        Some("secret-prior-findings"),
    )
    .unwrap();
    claim_task(root, "T001", Some("secret-worker-2"), true, false).unwrap();

    let pkt = qa_packet(root, "T001").unwrap();
    assert_eq!(pkt.task_id, "T001");
    assert_eq!(pkt.class, TaskClass::Impl);
    assert_eq!(pkt.accepts.len(), 1);
    assert_eq!(pkt.accepts[0].id, "AC-001");
    assert_eq!(
        pkt.accepts[0].description,
        "Implement greeting helper cleanly."
    );
    assert_eq!(pkt.branch.as_deref(), Some("hc/t001"));
    assert_eq!(pkt.worktree.as_deref(), Some(".hypercoop/worktrees/T001"));
    assert!(pkt.base_commit.is_some());
    assert!(pkt.is_clean);
    assert!(pkt.diff_stat.contains("src/greet.rs"), "{}", pkt.diff_stat);
    assert!(pkt.diff.contains("pub fn hello()"), "{}", pkt.diff);
    assert!(pkt.artifact_path.is_none());
    assert!(!pkt.artifact_exists);
    assert_eq!(
        pkt.test_hints,
        vec!["cargo test --locked", "cargo test", "pnpm test"]
    );

    let json = serde_json::to_value(&pkt).unwrap();
    let obj = json.as_object().unwrap();
    for forbidden_key in [
        "owner",
        "qa_reports",
        "escalation_reason",
        "prompts",
        "traces",
    ] {
        assert!(
            !obj.contains_key(forbidden_key),
            "unexpected key {forbidden_key}"
        );
    }
    let raw_json = serde_json::to_string(&pkt).unwrap();
    assert!(!raw_json.contains("secret-worker"), "{raw_json}");
    assert!(!raw_json.contains("secret-prior"), "{raw_json}");

    // Dirty worktree is reflected in is_clean = false.
    fs::write(wt_abs.join("scratch.tmp"), "dirty\n").unwrap();
    let dirty_pkt = qa_packet(root, "T001").unwrap();
    assert!(!dirty_pkt.is_clean);

    // Research task packet has no worktree/diff and tracks artifact existence.
    let res_claim = claim_task(root, "T002", Some("research-worker"), true, false).unwrap();
    assert!(res_claim.worktree.is_none());
    assert!(res_claim.branch.is_none());

    let res_pkt_missing = qa_packet(root, "T002").unwrap();
    assert_eq!(res_pkt_missing.class, TaskClass::Research);
    assert!(res_pkt_missing.worktree.is_none());
    assert!(res_pkt_missing.branch.is_none());
    assert!(res_pkt_missing.base_commit.is_none());
    assert!(res_pkt_missing.is_clean);
    assert!(res_pkt_missing.diff_stat.is_empty());
    assert!(res_pkt_missing.diff.is_empty());
    assert_eq!(
        res_pkt_missing.artifact_path.as_deref(),
        Some(".hypercoop/artifacts/T002.md")
    );
    assert!(!res_pkt_missing.artifact_exists);

    fs::create_dir_all(root.join(ARTIFACTS_DIR)).unwrap();
    fs::write(
        root.join(ARTIFACTS_DIR).join("T002.md"),
        "# Findings\nUse LRU.\n",
    )
    .unwrap();
    let res_pkt_present = qa_packet(root, "T002").unwrap();
    assert!(res_pkt_present.artifact_exists);
}

#[test]
fn merge_tree_gate_passes_and_cleans_up_and_works_without_git_user_config() {
    let repo = init_git_project(
        "- AC-001: Feature works and passes gate.\n",
        "- [ ] T001: Add Hypercoop module | depends: - | accepts: AC-001 | files: module.txt\n",
    );
    let root = repo.path();

    let claimed = claim_task(root, "T001", Some("w1"), true, false).unwrap();
    let wt_rel = claimed.worktree.unwrap();
    let wt_abs = root.join(&wt_rel);

    fs::write(wt_abs.join("module.txt"), "ok\n").unwrap();
    git(&wt_abs, &["add", "module.txt"]);
    git(&wt_abs, &["commit", "-m", "implement T001"]);

    git(root, &["config", "merge.log", "true"]);

    // Unset user.name and user.email to verify fallback identity during commit-tree and merge.
    git(root, &["config", "--unset", "user.name"]);
    git(root, &["config", "--unset", "user.email"]);

    record_qa(
        root,
        "T001",
        QaResult::Pass,
        "looks good",
        Some(&has_file("module.txt")),
        None,
    )
    .unwrap();

    let tested_head = git(root, &["rev-parse", "hc/t001"]);

    // Gate runs inside temporary detached _gate_T001 worktree containing merged state.
    let done = complete_task_with_gate(
        root,
        "T001",
        true,
        false,
        Some(&format!(
            "{} && {}",
            has_file("module.txt"),
            if cfg!(windows) {
                "cd docs"
            } else {
                "test -d docs"
            }
        )),
    )
    .unwrap();
    assert!(done.merged);
    assert!(!done.merge_conflict);
    assert!(done.merge_commit.is_some());
    assert_eq!(done.completed, 1);
    // The merge records exactly the tested task commit as its second parent.
    let merge_commit = done.merge_commit.as_deref().unwrap();
    assert_eq!(
        git(root, &["rev-parse", &format!("{merge_commit}^2")]),
        tested_head
    );

    // Worktree, gate worktree, integration lock, and hc/t001 branch are all cleaned up.
    assert!(!wt_abs.exists());
    assert!(!root.join(".hypercoop/worktrees/_gate_T001").exists());
    assert!(!root.join(INTEGRATION_LOCK_PATH).exists());
    // Git may check files out with CRLF on Windows, so compare ignoring line endings.
    assert_eq!(
        fs::read_to_string(root.join("module.txt"))
            .unwrap()
            .replace("\r\n", "\n"),
        "ok\n"
    );

    let branch_exists = Command::new("git")
        .current_dir(root)
        .args(["show-ref", "--verify", "--quiet", "refs/heads/hc/t001"])
        .status()
        .unwrap();
    assert!(!branch_exists.success());

    let commit_msg = git(root, &["log", "-1", "--pretty=%B"]);
    assert_eq!(commit_msg, "Merge changes");
    let identity = git(root, &["log", "-1", "--pretty=%an <%ae>%n%cn <%ce>"]);
    assert!(!identity.to_ascii_lowercase().contains("hypercoop"));
    assert!(
        fs::read_to_string(root.join("docs/TASKS.md"))
            .unwrap()
            .contains("- [x] T001:")
    );
}

#[test]
fn merge_tree_conflict_leaves_main_untouched_and_marks_merge_conflict() {
    let repo = init_git_project(
        "- AC-001: Conflict handled safely.\n",
        "- [ ] T001: Edit shared | depends: - | accepts: AC-001 | files: shared.txt\n",
    );
    let root = repo.path();
    fs::write(root.join("shared.txt"), "base\n").unwrap();
    git(root, &["add", "shared.txt"]);
    git(root, &["commit", "-m", "add shared"]);

    let claimed = claim_task(root, "T001", Some("w1"), true, false).unwrap();
    let wt_abs = root.join(claimed.worktree.as_deref().unwrap());

    // Advance main and branch with conflicting edits.
    fs::write(root.join("shared.txt"), "main version\n").unwrap();
    git(root, &["add", "shared.txt"]);
    git(root, &["commit", "-m", "main edit"]);
    let main_head_before = git(root, &["rev-parse", "HEAD"]);

    fs::write(wt_abs.join("shared.txt"), "branch version\n").unwrap();
    git(&wt_abs, &["add", "shared.txt"]);
    git(&wt_abs, &["commit", "-m", "branch edit"]);

    record_qa(root, "T001", QaResult::Pass, "ok", None, None).unwrap();
    let outcome = complete_task_with_gate(root, "T001", true, false, Some("exit 0")).unwrap();

    assert!(!outcome.merged);
    assert!(outcome.merge_conflict);
    assert!(
        outcome
            .conflict_details
            .as_deref()
            .unwrap()
            .contains("shared.txt")
    );
    assert_eq!(git(root, &["rev-parse", "HEAD"]), main_head_before);
    assert!(
        !Command::new("git")
            .current_dir(root)
            .args(["rev-parse", "-q", "--verify", "MERGE_HEAD"])
            .status()
            .unwrap()
            .success()
    );
    assert!(worktree::is_clean(root).unwrap());
    assert!(wt_abs.exists());
    assert!(!root.join(INTEGRATION_LOCK_PATH).exists());

    let rec = load(root, "T001").unwrap().unwrap();
    assert_eq!(rec.status, TaskState::MergeConflict);
    assert!(
        fs::read_to_string(root.join("docs/TASKS.md"))
            .unwrap()
            .contains("- [ ] T001:")
    );
}

#[test]
fn failing_integration_gate_aborts_cleanly_without_touching_main_or_tasks_md() {
    let repo = init_git_project(
        "- AC-001: Gate enforces passing tests.\n",
        "- [ ] T001: Feature | depends: - | accepts: AC-001 | files: feature.txt\n",
    );
    let root = repo.path();

    // Configure integration_test_cmd in config.toml so it triggers even when test_cmd arg is None.
    config::save(
        root,
        &Config {
            integration_test_cmd: Some(has_text("MUST_PASS", "feature.txt")),
            ..Config::default()
        },
    )
    .unwrap();
    git(root, &["add", ".hypercoop/config.toml"]);
    git(root, &["commit", "-m", "configure integration gate"]);

    let claimed = claim_task(root, "T001", Some("w1"), true, false).unwrap();
    let wt_abs = root.join(claimed.worktree.as_deref().unwrap());

    fs::write(wt_abs.join("feature.txt"), "FAILS_GATE\n").unwrap();
    git(&wt_abs, &["add", "feature.txt"]);
    git(&wt_abs, &["commit", "-m", "commit failing feature"]);

    let main_head_before = git(root, &["rev-parse", "HEAD"]);
    record_qa(root, "T001", QaResult::Pass, "qa ok", None, None).unwrap();

    // Complete fails inside detached _gate_T001 worktree.
    let err = complete_task(root, "T001", true, false).unwrap_err();
    assert!(err.contains("integration gate failed"), "{err}");

    // Main branch, docs/TASKS.md, and task worktree remain intact; _gate_T001 and lock are cleaned up.
    assert_eq!(git(root, &["rev-parse", "HEAD"]), main_head_before);
    assert!(!root.join("feature.txt").exists());
    assert!(!root.join(".hypercoop/worktrees/_gate_T001").exists());
    assert!(!root.join(INTEGRATION_LOCK_PATH).exists());
    assert!(wt_abs.exists());
    assert_eq!(
        load(root, "T001").unwrap().unwrap().status,
        TaskState::QaPassed
    );
    assert!(
        fs::read_to_string(root.join("docs/TASKS.md"))
            .unwrap()
            .contains("- [ ] T001:")
    );
}

#[test]
fn task_branch_moving_during_gate_aborts_and_keeps_newer_branch_and_worktree() {
    let repo = init_git_project(
        "- AC-001: Merge only the tested commit.\n",
        "- [ ] T001: Feature | depends: - | accepts: AC-001 | files: feature.txt\n",
    );
    let root = repo.path();

    let claimed = claim_task(root, "T001", Some("w1"), true, false).unwrap();
    let wt_abs = root.join(claimed.worktree.as_deref().unwrap());
    fs::write(wt_abs.join("feature.txt"), "ok\n").unwrap();
    git(&wt_abs, &["add", "feature.txt"]);
    git(&wt_abs, &["commit", "-m", "implement feature"]);

    let main_head_before = git(root, &["rev-parse", "HEAD"]);
    let tested_head = git(root, &["rev-parse", "hc/t001"]);
    record_qa(root, "T001", QaResult::Pass, "qa ok", None, None).unwrap();

    // The gate command itself advances the task branch, simulating a concurrent worker commit.
    let move_branch = format!(
        "git -C \"{}\" commit --allow-empty -q -m late-commit",
        wt_abs.display()
    );
    let err = complete_task_with_gate(root, "T001", true, false, Some(&move_branch)).unwrap_err();
    assert!(err.contains("moved during integration gate"), "{err}");

    let newer_head = git(root, &["rev-parse", "hc/t001"]);
    assert_ne!(newer_head, tested_head);
    assert_eq!(git(&wt_abs, &["rev-parse", "HEAD"]), newer_head);
    assert_eq!(git(root, &["rev-parse", "HEAD"]), main_head_before);
    assert!(!root.join("feature.txt").exists());
    assert!(wt_abs.exists());
    assert!(!root.join(".hypercoop/worktrees/_gate_T001").exists());
    assert!(!root.join(INTEGRATION_LOCK_PATH).exists());
    assert_eq!(
        load(root, "T001").unwrap().unwrap().status,
        TaskState::QaPassed
    );
}

#[test]
fn integration_lock_and_dirty_main_prevent_concurrent_or_unsafe_merge() {
    let repo = init_git_project(
        "- AC-001: Serialized integration.\n",
        "- [ ] T001: Safe merge | depends: - | accepts: AC-001 | files: a.txt\n",
    );
    let root = repo.path();
    fs::write(root.join("tracked.txt"), "clean\n").unwrap();
    git(root, &["add", "tracked.txt"]);
    git(root, &["commit", "-m", "add tracked"]);

    let claimed = claim_task(root, "T001", Some("w1"), true, false).unwrap();
    let wt_rel = claimed.worktree.unwrap();
    let wt_abs = root.join(&wt_rel);
    fs::write(wt_abs.join("a.txt"), "done\n").unwrap();
    git(&wt_abs, &["add", "a.txt"]);
    git(&wt_abs, &["commit", "-m", "add a"]);
    record_qa(root, "T001", QaResult::Pass, "ok", None, None).unwrap();

    // Concurrent integration lock blocks merge.
    let lock = IntegrationLock::acquire(root).unwrap();
    let lock_err = complete_task_with_gate(root, "T001", true, false, None).unwrap_err();
    assert!(lock_err.contains("locked"), "{lock_err}");
    drop(lock);
    assert!(!root.join(INTEGRATION_LOCK_PATH).exists());

    // Dirty tracked file on main blocks merge; untracked .hypercoop files do not.
    fs::write(root.join("tracked.txt"), "dirty on main\n").unwrap();
    let dirty_err = worktree::merge_task_branch_gated(
        root,
        ".hypercoop/worktrees",
        "hc/t001",
        &wt_rel,
        "T001",
        "Safe merge",
        None,
    )
    .unwrap_err();
    assert!(
        dirty_err.contains("uncommitted changes to tracked files"),
        "{dirty_err}"
    );
    fs::write(root.join("tracked.txt"), "clean\n").unwrap();

    // Now passes cleanly.
    let res = worktree::merge_task_branch_gated(
        root,
        ".hypercoop/worktrees",
        "hc/t001",
        &wt_rel,
        "T001",
        "Safe merge",
        None,
    )
    .unwrap();
    assert!(matches!(res, MergeResult::Merged(_)));
}

#[test]
fn research_tasks_skip_worktree_and_merge_and_require_artifact() {
    let repo = init_git_project(
        "- AC-001: Explore codebase.\n- AC-002: Explore architecture.\n",
        concat!(
            "- [ ] T001: Research storage | depends: - | accepts: AC-001 | class: research\n",
            "- [ ] T002: Read-only audit | depends: - | accepts: AC-002 | class: read-only | files: -\n",
        ),
    );
    let root = repo.path();
    let head_before = git(root, &["rev-parse", "HEAD"]);

    // Both research tasks claim concurrently without conflict and without creating worktrees.
    let c1 = claim_task(root, "T001", Some("r1"), true, false).unwrap();
    let c2 = claim_task(root, "T002", Some("r2"), true, false).unwrap();
    assert!(c1.worktree.is_none());
    assert!(c1.branch.is_none());
    assert!(c2.worktree.is_none());
    assert!(c2.branch.is_none());
    assert!(!root.join(".hypercoop/worktrees/T001").exists());

    record_qa(
        root,
        "T001",
        QaResult::Pass,
        "verified artifact",
        None,
        None,
    )
    .unwrap();

    // Missing artifact blocks completion when !skip_qa.
    let missing_err = complete_task(root, "T001", true, false).unwrap_err();
    assert!(
        missing_err.contains(".hypercoop/artifacts/T001.md"),
        "{missing_err}"
    );

    // Whitespace-only artifact also blocks completion.
    fs::create_dir_all(root.join(ARTIFACTS_DIR)).unwrap();
    fs::write(root.join(ARTIFACTS_DIR).join("T001.md"), "   \n\t\n").unwrap();
    let empty_err = complete_task(root, "T001", true, false).unwrap_err();
    assert!(empty_err.contains("must not be empty"), "{empty_err}");

    // Symlink artifact is rejected.
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside = root.join("outside.md");
        fs::write(&outside, "# Outside\n").unwrap();
        let sym_path = root.join(ARTIFACTS_DIR).join("T001.md");
        fs::remove_file(&sym_path).unwrap();
        fs::remove_file(&outside).unwrap();
        symlink(&outside, &sym_path).unwrap();
        let sym_err = complete_task(root, "T001", true, false).unwrap_err();
        assert!(sym_err.contains("regular file"), "{sym_err}");
        fs::remove_file(&sym_path).unwrap();
    }

    // Valid non-empty artifact allows completion without touching git HEAD.
    fs::write(
        root.join(ARTIFACTS_DIR).join("T001.md"),
        "# Research T001\nDetailed findings.\n",
    )
    .unwrap();
    let done = complete_task(root, "T001", true, false).unwrap();
    assert!(!done.merged);
    assert!(done.merge_commit.is_none());
    assert_eq!(git(root, &["rev-parse", "HEAD"]), head_before);
    assert!(
        fs::read_to_string(root.join("docs/TASKS.md"))
            .unwrap()
            .contains("- [x] T001:")
    );

    // skip_qa bypasses artifact check for T002.
    let done2 = complete_task(root, "T002", true, true).unwrap();
    assert!(!done2.merged);
}

#[test]
fn adaptive_ready_overview_and_empty_files_coupling() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    // 1. Coupled empty-files Impl tasks + Research tasks: Impl capped to 1 (S+V), Research capped to 12.
    setup_contracts(
        root,
        "- AC-001: Works.\n",
        concat!(
            "- [ ] T001: Impl A | depends: - | accepts: AC-001\n",
            "- [ ] T002: Impl B | depends: - | accepts: AC-001\n",
            "- [ ] T003: Research 1 | depends: - | accepts: AC-001 | class: research\n",
            "- [ ] T004: Research 2 | depends: - | accepts: AC-001 | class: read-only\n",
        ),
    );
    let overview = ready_overview(root, None).unwrap();
    let summary = overview.dispatch_summary.as_ref().unwrap();
    assert_eq!(summary.impl_strategy, ImplStrategy::SPlusV);
    assert_eq!(summary.impl_execution_order, ExecutionOrder::Sequential);
    assert_eq!(summary.impl_effective_cap, 1);
    assert_eq!(summary.research_effective_cap, 12);
    let ids: Vec<_> = overview.ready_tasks.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, vec!["T001", "T003", "T004"]);

    // Claiming empty-files T001 blocks claiming empty-files T002 unless allow_overlap = true.
    claim_task(root, "T001", Some("w1"), false, false).unwrap();
    let conflict_err = claim_task(root, "T002", Some("w2"), false, false).unwrap_err();
    assert!(
        conflict_err.contains("overlaps") && conflict_err.contains("T001"),
        "{conflict_err}"
    );

    // ready_overview now reports T002 in deferred_conflicts against T001.
    let after_claim = ready_overview(root, None).unwrap();
    assert_eq!(after_claim.deferred_conflicts.len(), 1);
    assert_eq!(after_claim.deferred_conflicts[0].task_id, "T002");
    assert_eq!(after_claim.deferred_conflicts[0].conflicts_with, "T001");

    // 2. Disjoint Impl waves + Research with tight client_concurrency_limit prioritizes Impl up to impl_cap.
    let dir2 = tempfile::tempdir().unwrap();
    let root2 = dir2.path();
    setup_contracts(
        root2,
        "- AC-001: Works.\n",
        concat!(
            "- [ ] T001: Impl A | depends: - | accepts: AC-001 | files: src/a.rs\n",
            "- [ ] T002: Impl B | depends: - | accepts: AC-001 | files: src/b.rs\n",
            "- [ ] T003: Impl C | depends: - | accepts: AC-001 | files: src/c.rs\n",
            "- [ ] T004: Join | depends: T001, T002, T003 | accepts: AC-001 | files: src/main.rs\n",
            "- [ ] T005: Research 1 | depends: - | accepts: AC-001 | class: research\n",
            "- [ ] T006: Research 2 | depends: - | accepts: AC-001 | class: research\n",
        ),
    );
    config::save(
        root2,
        &Config {
            impl_max_parallel: 2,
            research_max_parallel: 16,
            client_concurrency_limit: Some(3),
            dispatch_priority: DispatchPriority::Balanced,
            ..Config::default()
        },
    )
    .unwrap();
    let mixed = ready_overview_on(root2, None, None).unwrap();
    let mixed_summary = mixed.dispatch_summary.as_ref().unwrap();
    assert_eq!(mixed_summary.impl_strategy, ImplStrategy::ParallelWaves);
    assert_eq!(mixed_summary.impl_effective_cap, 2);
    assert_eq!(mixed_summary.research_effective_cap, 3);
    assert_eq!(mixed_summary.client_concurrency_limit, Some(3));
    let mixed_ids: Vec<_> = mixed.ready_tasks.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(mixed_ids, vec!["T001", "T002", "T005"]);

    // Explicit max_override honors exact ceiling.
    let overridden = ready_overview(root2, Some(1)).unwrap();
    assert_eq!(overridden.ready_tasks.len(), 1);
}

#[test]
fn hc_evidence_ref_parsing_validation_persistence_and_stub_verification() {
    // Parsing <id>, <id>:<first>:<last>, and JSON.
    assert_eq!(
        parse_hc_ref_spec("abcdef12").unwrap(),
        HypercompactEvidenceRef {
            id: "abcdef12".into(),
            session: None,
            agent: None,
            first: None,
            last: None,
        }
    );
    assert_eq!(
        parse_hc_ref_spec("0123456789abcdef:10:25").unwrap(),
        HypercompactEvidenceRef {
            id: "0123456789abcdef".into(),
            session: None,
            agent: None,
            first: Some(10),
            last: Some(25),
        }
    );
    let json_ref = parse_hc_ref_spec(
        r#"{"id":"deadbeef1234","session":"0123456789abcdef0123456789abcdef","agent":"codex","first":1,"last":5}"#,
    )
    .unwrap();
    assert_eq!(json_ref.agent.as_deref(), Some("codex"));

    // Invalid specs rejected strictly.
    for bad_spec in [
        "",
        "short",
        "ABCDEF12",
        "nothex12",
        "0123456789abcdef0123456789abcdef0", // 33 chars
        "abcdef12:0:5",
        "abcdef12:10:5",
        "abcdef12:5",
        r#"{"id":"abcdef12","session":"bad","agent":"codex"}"#,
        r#"{"id":"abcdef12","agent":"gemini"}"#,
        r#"{"id":"abcdef12","first":1}"#,
        r#"{"id":"abcdef12","unknown":true}"#,
    ] {
        assert!(
            parse_hc_ref_spec(bad_spec).is_err(),
            "expected error for {bad_spec}"
        );
    }
    assert!(
        validate_hc_ref(&HypercompactEvidenceRef {
            id: "abcdef12".into(),
            session: None,
            agent: Some("agy".into()),
            first: Some(2),
            last: Some(2),
        })
        .is_ok()
    );

    // record_qa_with_evidence persists evidence_refs and works without hypercomp on PATH.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    setup_contracts(
        root,
        "- AC-001: Works.\n",
        "- [ ] T001: Work | depends: - | accepts: AC-001 | files: src/a.rs\n",
    );
    claim_task(root, "T001", Some("w1"), false, false).unwrap();
    let outcome = record_qa_with_evidence(
        root,
        "T001",
        QaResult::Pass,
        "all pass",
        Some("cargo test"),
        None,
        std::slice::from_ref(&json_ref),
    )
    .unwrap();
    assert_eq!(outcome.status, TaskState::QaPassed);

    let saved = load(root, "T001").unwrap().unwrap();
    assert_eq!(saved.qa_reports.len(), 1);
    assert_eq!(saved.qa_reports[0].evidence_refs, vec![json_ref.clone()]);

    // verify_hc_ref returns Ok(None) when hypercomp is absent from PATH.
    let empty_bin = tempfile::tempdir().unwrap();
    assert_eq!(
        verify_hc_ref_with_path(root, &json_ref, Some(empty_bin.path().as_os_str())).unwrap(),
        None
    );

    // verify_hc_ref invokes local stub hypercomp script (never an AI client) with exact flags.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let stub_bin = tempfile::tempdir().unwrap();
        let stub_path = stub_bin.path().join("hypercomp");
        fs::write(
            &stub_path,
            "#!/bin/sh\nif [ \"$1\" = \"show\" ] && [ \"$2\" = \"deadbeef1234\" ]; then\n  printf 'ARGS=%s\\n' \"$*\"\n  exit 0\nfi\necho \"ref not found\" >&2\nexit 1\n",
        )
        .unwrap();
        let mut perms = fs::metadata(&stub_path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&stub_path, perms).unwrap();

        let existing_path = std::env::var_os("PATH").unwrap_or_default();
        let mut combined = std::ffi::OsString::from(stub_bin.path());
        combined.push(":");
        combined.push(existing_path);

        let recovered = verify_hc_ref_with_path(root, &json_ref, Some(&combined))
            .unwrap()
            .unwrap();
        assert!(recovered.contains("show deadbeef1234"), "{recovered}");
        assert!(recovered.contains("--dir"), "{recovered}");
        assert!(
            recovered.contains("--session 0123456789abcdef0123456789abcdef"),
            "{recovered}"
        );
        assert!(recovered.contains("--agent codex"), "{recovered}");
        assert!(recovered.contains("--lines 1:5"), "{recovered}");

        let missing_ref = parse_hc_ref_spec("feedface").unwrap();
        let err = verify_hc_ref_with_path(root, &missing_ref, Some(&combined)).unwrap_err();
        assert!(err.contains("ref not found"), "{err}");
    }
}

#[test]
fn sequential_complete_with_tracked_tasks_md_works_unless_branch_also_edits_tasks_md() {
    let repo = init_git_project(
        "- AC-001: Sequential tasks complete cleanly.\n",
        concat!(
            "- [ ] T001: First task | depends: - | accepts: AC-001 | files: a.txt\n",
            "- [ ] T002: Second task | depends: T001 | accepts: AC-001 | files: b.txt\n",
            "- [ ] T003: Touches tasks md | depends: T002 | accepts: AC-001 | files: c.txt\n",
        ),
    );
    let root = repo.path();

    // T001 claims, commits a.txt, passes QA, and completes with gate (leaving tracked docs/TASKS.md modified in main).
    let c1 = claim_task(root, "T001", Some("w1"), true, false).unwrap();
    let wt1 = root.join(c1.worktree.as_deref().unwrap());
    fs::write(wt1.join("a.txt"), "one\n").unwrap();
    git(&wt1, &["add", "a.txt"]);
    git(&wt1, &["commit", "-m", "t001"]);
    record_qa(root, "T001", QaResult::Pass, "ok", None, None).unwrap();
    let done1 =
        complete_task_with_gate(root, "T001", true, false, Some(&has_file("a.txt"))).unwrap();
    assert!(done1.merged);
    assert_eq!(done1.completed, 1);
    assert_eq!(
        git(root, &["status", "--porcelain", "--untracked-files=no"]),
        "M docs/TASKS.md"
    );

    // T002 claims after T001 (while docs/TASKS.md is unstaged-modified in main), commits b.txt, and completes with gate.
    let c2 = claim_task(root, "T002", Some("w2"), true, false).unwrap();
    let wt2 = root.join(c2.worktree.as_deref().unwrap());
    fs::write(wt2.join("b.txt"), "two\n").unwrap();
    git(&wt2, &["add", "b.txt"]);
    git(&wt2, &["commit", "-m", "t002"]);
    record_qa(root, "T002", QaResult::Pass, "ok", None, None).unwrap();
    let done2 = complete_task_with_gate(
        root,
        "T002",
        true,
        false,
        Some(&format!("{} && {}", has_file("a.txt"), has_file("b.txt"))),
    )
    .unwrap();
    assert!(done2.merged);
    assert_eq!(done2.completed, 2);
    let tasks_md = fs::read_to_string(root.join("docs/TASKS.md")).unwrap();
    assert!(tasks_md.contains("- [x] T001:"), "{tasks_md}");
    assert!(tasks_md.contains("- [x] T002:"), "{tasks_md}");

    // T003 branch modifies docs/TASKS.md itself; merge gate must reject dirty docs/TASKS.md on main cleanly.
    let c3 = claim_task(root, "T003", Some("w3"), true, false).unwrap();
    let wt3 = root.join(c3.worktree.as_deref().unwrap());
    fs::write(wt3.join("c.txt"), "three\n").unwrap();
    fs::write(
        wt3.join("docs/TASKS.md"),
        format!("{tasks_md}\n<!-- branch edit -->\n"),
    )
    .unwrap();
    git(&wt3, &["add", "c.txt", "docs/TASKS.md"]);
    git(&wt3, &["commit", "-m", "t003 also edits tasks"]);
    record_qa(root, "T003", QaResult::Pass, "ok", None, None).unwrap();
    let err = complete_task_with_gate(root, "T003", true, false, None).unwrap_err();
    assert!(
        err.contains("uncommitted changes to tracked files") && err.contains("docs/TASKS.md"),
        "{err}"
    );
    assert!(
        fs::read_to_string(root.join("docs/TASKS.md"))
            .unwrap()
            .contains("- [ ] T003:")
    );
}

#[test]
fn concurrent_research_complete_blocked_by_integration_lock_preserves_checkoffs() {
    let repo = init_git_project(
        "- AC-001: Research completions serialize safely.\n",
        concat!(
            "- [ ] T001: Impl task | depends: - | accepts: AC-001 | files: a.txt\n",
            "- [ ] T002: Research task | depends: - | accepts: AC-001 | class: research\n",
        ),
    );
    let root = repo.path();

    // Prepare T001 (Impl) and T002 (Research) up to QaPassed.
    let c1 = claim_task(root, "T001", Some("w1"), true, false).unwrap();
    let wt1 = root.join(c1.worktree.as_deref().unwrap());
    fs::write(wt1.join("a.txt"), "one\n").unwrap();
    git(&wt1, &["add", "a.txt"]);
    git(&wt1, &["commit", "-m", "t001"]);
    record_qa(root, "T001", QaResult::Pass, "ok", None, None).unwrap();

    claim_task(root, "T002", Some("r1"), true, false).unwrap();
    fs::create_dir_all(root.join(ARTIFACTS_DIR)).unwrap();
    fs::write(
        root.join(ARTIFACTS_DIR).join("T002.md"),
        "# Findings\nDone.\n",
    )
    .unwrap();
    record_qa(root, "T002", QaResult::Pass, "ok", None, None).unwrap();

    // Simulate an in-flight completion holding IntegrationLock (including while merging T001 via merge_task_branch_gated_locked).
    let lock = IntegrationLock::acquire(root).unwrap();
    let lock_err = complete_task_with_gate(root, "T002", true, false, None).unwrap_err();
    assert!(
        lock_err.contains("locked") && lock_err.contains(INTEGRATION_LOCK_PATH),
        "{lock_err}"
    );
    // T002 stays unchecked and QaPassed while blocked.
    assert!(
        fs::read_to_string(root.join("docs/TASKS.md"))
            .unwrap()
            .contains("- [ ] T002:")
    );
    assert_eq!(
        load(root, "T002").unwrap().unwrap().status,
        TaskState::QaPassed
    );

    // Caller holding IntegrationLock can run merge_task_branch_gated_locked without deadlock.
    let merged = worktree::merge_task_branch_gated_locked(
        root,
        ".hypercoop/worktrees",
        "hc/t001",
        c1.worktree.as_deref().unwrap(),
        "T001",
        "Impl task",
        None,
        &lock,
    )
    .unwrap();
    assert!(matches!(merged, MergeResult::Merged(_)));
    drop(lock);
    assert!(!root.join(INTEGRATION_LOCK_PATH).exists());

    // Complete T001 (merge=false since branch was already merged under the lock) and then retry T002.
    let done1 = complete_task_with_gate(root, "T001", false, false, None).unwrap();
    assert_eq!(done1.completed, 1);
    let done2 = complete_task_with_gate(root, "T002", true, false, None).unwrap();
    assert_eq!(done2.completed, 2);
    assert!(!root.join(INTEGRATION_LOCK_PATH).exists());

    let tasks_md = fs::read_to_string(root.join("docs/TASKS.md")).unwrap();
    assert!(tasks_md.contains("- [x] T001:"), "{tasks_md}");
    assert!(tasks_md.contains("- [x] T002:"), "{tasks_md}");
}

/// Runs T001 with the given edits to docs/LESSONS.md and returns the completion result.
fn lessons_case(
    tracked: bool,
    staged: bool,
    branch_edits_it: bool,
) -> (tempfile::TempDir, Result<(), String>) {
    let repo = init_git_project(
        "- AC-001: Lessons never block integration.\n",
        "- [ ] T001: Feature | depends: - | accepts: AC-001 | files: a.txt\n",
    );
    let root = repo.path();
    let lessons = root.join("docs/LESSONS.md");
    if tracked {
        fs::write(&lessons, "- old\n").unwrap();
        git(root, &["add", "docs/LESSONS.md"]);
        git(root, &["commit", "-m", "lessons"]);
    }
    let claimed = claim_task(root, "T001", Some("w1"), true, false).unwrap();
    let wt = root.join(claimed.worktree.as_deref().unwrap());
    fs::write(wt.join("a.txt"), "one\n").unwrap();
    git(&wt, &["add", "a.txt"]);
    if branch_edits_it {
        fs::write(wt.join("docs/LESSONS.md"), "- branch\n").unwrap();
        git(&wt, &["add", "docs/LESSONS.md"]);
    }
    git(&wt, &["commit", "-m", "feature"]);
    record_qa(root, "T001", QaResult::Pass, "ok", None, None).unwrap();
    fs::write(&lessons, "- new\n").unwrap();
    if staged {
        git(root, &["add", "docs/LESSONS.md"]);
    }
    let result = complete_task_with_gate(root, "T001", true, false, None).map(|_| ());
    (repo, result)
}

#[test]
fn unsaved_lessons_do_not_block_integration() {
    for tracked in [true, false] {
        let (repo, result) = lessons_case(tracked, false, false);
        result.unwrap();
        assert_eq!(
            fs::read_to_string(repo.path().join("docs/LESSONS.md")).unwrap(),
            "- new\n"
        );
        assert!(repo.path().join("a.txt").is_file());
    }
}

#[test]
fn staged_or_conflicting_lessons_block_integration() {
    for (tracked, staged, branch) in [
        (true, true, false),
        (true, false, true),
        (false, false, true),
    ] {
        let (repo, result) = lessons_case(tracked, staged, branch);
        let err = result.unwrap_err();
        assert!(err.contains("docs/LESSONS.md"), "{err}");
        assert_eq!(
            fs::read_to_string(repo.path().join("docs/LESSONS.md")).unwrap(),
            "- new\n"
        );
        assert!(!repo.path().join("a.txt").exists());
    }
}

#[test]
fn renaming_lessons_on_the_branch_is_reported_before_the_merge() {
    let repo = init_git_project(
        "- AC-001: Lessons never block integration.\n",
        "- [ ] T001: Feature | depends: - | accepts: AC-001 | files: a.txt\n",
    );
    let root = repo.path();
    fs::write(root.join("docs/LESSONS.md"), "- old\n").unwrap();
    git(root, &["add", "docs/LESSONS.md"]);
    git(root, &["commit", "-m", "lessons"]);
    let claimed = claim_task(root, "T001", Some("w1"), true, false).unwrap();
    let wt = root.join(claimed.worktree.as_deref().unwrap());
    git(&wt, &["mv", "docs/LESSONS.md", "docs/NOTES.md"]);
    git(&wt, &["commit", "-m", "rename"]);
    record_qa(root, "T001", QaResult::Pass, "ok", None, None).unwrap();
    fs::write(root.join("docs/LESSONS.md"), "- new\n").unwrap();
    let err = complete_task_with_gate(root, "T001", true, false, None)
        .map(|_| ())
        .unwrap_err();
    assert!(
        err.contains("uncommitted changes") && err.contains("docs/LESSONS.md"),
        "{err}"
    );
}

/// A project with a committed glossary page and a reviewed task.
/// `branch` runs in the task worktree's folder before its commit.
fn glossary_case(branch: impl Fn(&Path)) -> (tempfile::TempDir, std::path::PathBuf) {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path().to_path_buf();
    setup_contracts(
        &root,
        "- AC-001: The glossary never blocks integration.\n",
        "- [ ] T001: Feature | depends: - | accepts: AC-001 | files: a.txt\n",
    );
    fs::create_dir_all(root.join("docs/glossary")).unwrap();
    for name in ["a.md", "b.md"] {
        fs::write(root.join("docs/glossary").join(name), "old\n").unwrap();
    }
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "Test User"]);
    git(&root, &["config", "user.email", "test@example.com"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "initial"]);
    let claimed = claim_task(&root, "T001", Some("w1"), true, false).unwrap();
    let wt = root.join(claimed.worktree.as_deref().unwrap());
    fs::write(wt.join("a.txt"), "one\n").unwrap();
    branch(&wt);
    git(&wt, &["add", "-A", "."]);
    git(&wt, &["commit", "-m", "feature"]);
    record_qa(&root, "T001", QaResult::Pass, "ok", None, None).unwrap();
    (repo, root)
}

#[test]
fn unstaged_and_untracked_glossary_changes_do_not_block_integration() {
    let (_repo, root) = glossary_case(|_| {});
    fs::write(root.join("docs/glossary/a.md"), "new\n").unwrap();
    fs::remove_file(root.join("docs/glossary/b.md")).unwrap();
    fs::write(root.join("docs/glossary/c.md"), "new\n").unwrap();
    complete_task_with_gate(&root, "T001", true, false, None).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("docs/glossary/a.md")).unwrap(),
        "new\n"
    );
    assert!(!root.join("docs/glossary/b.md").exists());
    assert!(root.join("a.txt").is_file());
}

#[test]
fn staged_or_conflicting_glossary_changes_block_integration() {
    // (staged, file the main checkout changes, file the branch changes)
    for (staged, main, branch) in [
        (true, "a.md", None),
        (false, "a.md", Some("a.md")),
        (false, "c.md", Some("c.md")),
    ] {
        let (_repo, root) = glossary_case(|wt| {
            if let Some(name) = branch {
                fs::write(wt.join("docs/glossary").join(name), "branch\n").unwrap();
            }
        });
        fs::write(root.join("docs/glossary").join(main), "new\n").unwrap();
        if staged {
            git(&root, &["add", "docs/glossary"]);
        }
        let err = complete_task_with_gate(&root, "T001", true, false, None)
            .map(|_| ())
            .unwrap_err();
        assert!(err.contains(&format!("docs/glossary/{main}")), "{err}");
        assert!(!root.join("a.txt").exists());
    }
}

#[test]
fn renaming_a_glossary_page_on_the_branch_is_reported_before_the_merge() {
    let (_repo, root) = glossary_case(|wt| {
        git(wt, &["mv", "docs/glossary/a.md", "docs/glossary/z.md"]);
    });
    fs::write(root.join("docs/glossary/a.md"), "new\n").unwrap();
    let err = complete_task_with_gate(&root, "T001", true, false, None)
        .map(|_| ())
        .unwrap_err();
    assert!(
        err.contains("uncommitted changes") && err.contains("docs/glossary/a.md"),
        "{err}"
    );
}
