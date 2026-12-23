use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const DOCS: &[&str] = &["docs/PRD.md", "docs/ARCHITECTURE.md", "docs/TASKS.md"];
const CONFIG: &str = ".hypercoop/config.toml";
const CODEX: &[&str] = &[
    "AGENTS.md",
    ".agents/skills/hypercoop-discovery/SKILL.md",
    ".agents/rules/workflow.md",
    ".codex/agents/architect.toml",
    ".codex/agents/worker.toml",
    ".codex/agents/qa-auditor.toml",
    ".codex/agents/researcher.toml",
    ".codex/agents/product-analyst.toml",
    ".agents/skills/hypercoop-grill-me/SKILL.md",
    ".agents/skills/hypercoop-teamwork/SKILL.md",
    ".agents/skills/hypercoop-swarm/SKILL.md",
];
const CLAUDE: &[&str] = &[
    "CLAUDE.md",
    ".claude/skills/hypercoop-discovery/SKILL.md",
    ".claude/rules/workflow.md",
    ".claude/agents/architect.md",
    ".claude/agents/worker.md",
    ".claude/agents/qa-auditor.md",
    ".claude/agents/researcher.md",
    ".claude/agents/product-analyst.md",
    ".claude/skills/hypercoop-grill-me/SKILL.md",
    ".claude/skills/hypercoop-teamwork/SKILL.md",
    ".claude/skills/hypercoop-swarm/SKILL.md",
];
const AGY: &[&str] = &[
    "AGENTS.md",
    ".agents/skills/hypercoop-discovery/SKILL.md",
    ".agents/rules/workflow.md",
    ".agents/agents/architect/agent.md",
    ".agents/agents/worker/agent.md",
    ".agents/agents/qa-auditor/agent.md",
    ".agents/agents/researcher/agent.md",
    ".agents/agents/product-analyst/agent.md",
    ".agents/skills/hypercoop-grill-me/SKILL.md",
    ".agents/skills/hypercoop-teamwork/SKILL.md",
    ".agents/skills/hypercoop-swarm/SKILL.md",
];

fn run(root: &Path, target: &str, flags: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .current_dir(root)
        .args(["init", "--target", target])
        .args(flags)
        .output()
        .unwrap()
}

fn summary(output: Output, created: usize, unchanged: usize, updated: usize, preserved: usize) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        format!(
            "created: {created} | unchanged: {unchanged} | updated: {updated} | preserved: {preserved}"
        )
    );
}

fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).unwrap()
}

fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

#[test]
fn each_target_emits_its_native_tree_and_all_deduplicates() {
    let all = tempfile::tempdir().unwrap();
    summary(run(all.path(), "all", &[]), 31, 0, 0, 0);

    for (target, paths) in [("codex", CODEX), ("claude", CLAUDE), ("agy", AGY)] {
        let root = tempfile::tempdir().unwrap();
        summary(
            run(root.path(), target, &[]),
            paths.len() + DOCS.len() + 1,
            0,
            0,
            0,
        );
        for path in CODEX
            .iter()
            .chain(CLAUDE)
            .chain(AGY)
            .chain(DOCS)
            .chain(std::iter::once(&CONFIG))
        {
            if paths.contains(path) || DOCS.contains(path) || *path == CONFIG {
                assert_eq!(read(root.path(), path), read(all.path(), path));
            } else {
                assert!(!root.path().join(path).exists(), "{target}: {path}");
            }
        }
    }

    let architect_codex = read(all.path(), CODEX[3]).parse::<toml::Table>().unwrap();
    assert_eq!(architect_codex["sandbox_mode"].as_str(), Some("read-only"));
    assert!(
        !architect_codex["developer_instructions"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains("terminal")
    );
    for agent_path in [CODEX[4], CODEX[5]] {
        let table = read(all.path(), agent_path).parse::<toml::Table>().unwrap();
        assert_eq!(table["sandbox_mode"].as_str(), Some("workspace-write"));
    }

    let codex = read(all.path(), CODEX[5]).parse::<toml::Table>().unwrap();
    assert!(!codex.contains_key("model_reasoning_effort"));
    assert!(
        codex["developer_instructions"]
            .as_str()
            .unwrap()
            .contains("worktree")
    );

    let header = |path: &str| {
        let source = read(all.path(), path);
        let yaml = source
            .strip_prefix("---\n")
            .unwrap()
            .split_once("\n---\n")
            .unwrap()
            .0;
        serde_saphyr::from_str::<std::collections::BTreeMap<String, serde_json::Value>>(yaml)
            .unwrap()
    };
    assert!(header(AGY[5]).contains_key("commandExecutionPolicy"));
    assert_eq!(header(AGY[3])["commandExecutionPolicy"], "off");
    assert!(!read(all.path(), AGY[3]).contains("run_command"));
    assert!(!read(all.path(), CLAUDE[3]).contains("Bash"));
    assert!(header(CLAUDE[5]).contains_key("tools"));
    assert!(header(CODEX[1]).contains_key("name"));
    assert!(read(all.path(), AGY[2]).starts_with("---\ntrigger: always_on\n---\n"));
    assert!(read(all.path(), CLAUDE[2]).starts_with("# Global Rules"));
    assert!(read(all.path(), DOCS[0]).starts_with("## Objective\n"));
    assert!(read(all.path(), CONFIG).contains("mode = \"auto\""));
}

#[test]
fn rerun_preserves_crlf_and_is_idempotent() {
    let root = tempfile::tempdir().unwrap();
    summary(run(root.path(), "all", &[]), 31, 0, 0, 0);
    let rule = read(root.path(), "AGENTS.md").replace('\n', "\r\n");
    let skill = read(root.path(), CODEX[1]).replace('\n', "\r\n");
    write(root.path(), "AGENTS.md", &rule);
    write(root.path(), CODEX[1], &skill);
    summary(run(root.path(), "all", &[]), 0, 27, 0, 4);
    summary(run(root.path(), "all", &["--force"]), 0, 27, 0, 4);
    assert_eq!(read(root.path(), "AGENTS.md"), rule);
    assert_eq!(read(root.path(), CODEX[1]), skill);
}

#[test]
fn conflict_aborts_before_writing_and_force_preserves_contracts_and_approval() {
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "CLAUDE.md", "manual config\n");
    write(root.path(), ".claude/rules/workflow.md", "manual rules");
    write(root.path(), "docs/PRD.md", "approved PRD\r\n");
    write(root.path(), "docs/TASKS.md", "approved tasks");
    write(root.path(), ".hypercoop/approval.toml", "approval");
    let result = run(root.path(), "all", &[]);
    assert!(!result.status.success());
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert!(
        stderr.contains(".claude/rules/workflow.md") && stderr.contains("--force"),
        "{stderr}"
    );
    for dir in [".agents", ".codex"] {
        assert!(!root.path().join(dir).exists());
    }
    assert!(!root.path().join(".claude/agents").exists());
    assert!(!root.path().join("AGENTS.md").exists());
    assert!(!root.path().join("docs/ARCHITECTURE.md").exists());
    assert_eq!(read(root.path(), "CLAUDE.md"), "manual config\n");
    assert_eq!(
        read(root.path(), ".claude/rules/workflow.md"),
        "manual rules"
    );

    summary(run(root.path(), "all", &["--force"]), 27, 0, 2, 3);
    let claude_md = read(root.path(), "CLAUDE.md");
    assert!(claude_md.starts_with("manual config\n"), "{claude_md}");
    assert!(
        claude_md.contains("<!-- BEGIN hypercoop -->"),
        "{claude_md}"
    );
    assert!(read(root.path(), ".claude/rules/workflow.md").contains("Global Rules"));
    assert_eq!(read(root.path(), "docs/PRD.md"), "approved PRD\r\n");
    assert_eq!(read(root.path(), "docs/TASKS.md"), "approved tasks");
    assert_eq!(read(root.path(), ".hypercoop/approval.toml"), "approval");
    assert!(read(root.path(), "docs/ARCHITECTURE.md").starts_with("## Stack"));
    assert!(read(root.path(), CONFIG).contains("mode = \"auto\""));
}

#[test]
fn blocked_parent_aborts_even_with_force() {
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "docs", "regular file");
    let result = run(root.path(), "all", &["--force"]);
    assert!(!result.status.success());
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    assert_eq!(read(root.path(), "docs"), "regular file");
}

fn specs(root: &Path) {
    for (path, body) in [
        (
            "docs/PRD.md",
            "## Objective\nDeliver a product.\n## Scope\nCLI.\n## Out of Scope\nIntegrations.\n## User Stories\nAs a user, I want to validate.\n## Edge Cases\nNot applicable: the catalog is fixed.\n## Acceptance Criteria\n- AC-001: The CLI validates the structure.\n",
        ),
        (
            "docs/ARCHITECTURE.md",
            "## Stack\nRust.\n## Directory Structure\nSource files in src.\n## Data Model\nNot applicable: the application does not persist data.\n## API/CLI Contracts\nhypercoop validate.\n",
        ),
        (
            "docs/TASKS.md",
            "## Tasks\n- [ ] T001: Build CLI | depends: - | accepts: AC-001\n- [ ] T002: Review output | depends: T001 | accepts: AC-001\n",
        ),
    ] {
        write(root, path, body);
    }
}

fn spec_command(root: &Path, args: &[&str], expected: i32) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(expected), "{args:?}: {stderr}");
    stderr.into_owned()
}

#[test]
fn rejects_empty_templates_and_keeps_existing_approval() {
    let root = tempfile::tempdir().unwrap();
    summary(run(root.path(), "all", &[]), 31, 0, 0, 0);
    let registry = ".hypercoop/approval.toml";
    write(root.path(), registry, "prior approval");
    let stderr = spec_command(root.path(), &["approve", "--by", "Test User"], 1);
    for expected in [
        "docs/PRD.md:1: empty section",
        "docs/PRD.md:11: at least one",
        "docs/ARCHITECTURE.md:1: empty section",
        "docs/TASKS.md:1: empty section",
    ] {
        assert!(stderr.contains(expected), "{stderr}");
    }
    assert_eq!(read(root.path(), registry), "prior approval");
}

#[test]
fn aggregates_duplicate_criteria_missing_criteria_and_dependency_errors() {
    let root = tempfile::tempdir().unwrap();
    specs(root.path());
    let prd = read(root.path(), DOCS[0]) + "- AC-001: Duplicate.\n";
    write(root.path(), DOCS[0], &prd);
    write(
        root.path(),
        DOCS[2],
        "## Tasks\n- [ ] T001: One | depends: T002 | accepts: AC-999\n- [ ] T002: Two | depends: T001 | accepts: AC-001\n- [ ] T002: Duplicate | depends: T002, T999 | accepts: AC-001\n",
    );
    let stderr = spec_command(root.path(), &["validate"], 1);
    for expected in [
        "docs/PRD.md:13: duplicate criterion: AC-001",
        "docs/TASKS.md:2: dependency T002",
        "docs/TASKS.md:2: criterion AC-999",
        "docs/TASKS.md:4: duplicate task",
        "docs/TASKS.md:4: self-dependency",
        "docs/TASKS.md:4: dependency T999",
    ] {
        assert!(stderr.contains(expected), "{stderr}");
    }
}

#[test]
fn approval_survives_crlf_and_progress_but_expires_on_contract_edits() {
    let root = tempfile::tempdir().unwrap();
    specs(root.path());
    spec_command(root.path(), &["validate"], 0);
    let stderr = spec_command(root.path(), &["validate", "--strict"], 1);
    assert!(stderr.contains("approval is missing") && stderr.contains("human approval"));
    spec_command(root.path(), &["approve", "--by", "Test User"], 0);
    let approval = read(root.path(), ".hypercoop/approval.toml")
        .parse::<toml::Table>()
        .unwrap();
    assert_eq!(approval["schema_version"].as_integer(), Some(1));
    assert_eq!(approval["approved_by"].as_str(), Some("Test User"));
    for doc in ["prd", "architecture", "tasks"] {
        assert_eq!(approval["hashes"][doc].as_str().unwrap().len(), 64);
    }
    for path in DOCS {
        write(
            root.path(),
            path,
            &read(root.path(), path).replace('\n', "\r\n"),
        );
    }
    let tasks = read(root.path(), DOCS[2])
        .replace("[ ] T001", "[x] T001")
        .replace("[ ] T002", "[X] T002");
    write(root.path(), DOCS[2], &tasks);
    spec_command(root.path(), &["validate", "--strict"], 0);
    write(
        root.path(),
        DOCS[2],
        &tasks.replace("Build CLI", "Build application"),
    );
    assert!(
        spec_command(root.path(), &["validate", "--strict"], 1).contains("approval is outdated")
    );
    write(root.path(), DOCS[2], &tasks);
    let prd = read(root.path(), DOCS[0]).replace("validates the structure", "prints the errors");
    write(root.path(), DOCS[0], &prd);
    assert!(
        spec_command(root.path(), &["validate", "--strict"], 1).contains("approval is outdated")
    );
    spec_command(root.path(), &["approve", "--by", "Test User"], 0);
    spec_command(root.path(), &["validate", "--strict"], 0);
}

#[test]
fn returns_two_for_invalid_arguments_or_unreadable_contract() {
    let root = tempfile::tempdir().unwrap();
    specs(root.path());
    spec_command(root.path(), &["approve", "--by"], 2);
    spec_command(root.path(), &["approve", "--by", " "], 2);
    spec_command(root.path(), &["validate", "--force"], 2);
    fs::write(root.path().join(DOCS[0]), [0xff]).unwrap();
    for args in [&["validate"][..], &["approve", "--by", "Test User"][..]] {
        assert!(spec_command(root.path(), args, 2).contains("docs/PRD.md:1:"));
    }
    assert!(!root.path().join(".hypercoop/approval.toml").exists());
}

#[test]
fn approver_defaults_to_git_then_environment() {
    let root = tempfile::tempdir().unwrap();
    specs(root.path());
    for (git_name, expected) in [("Git Name", "Git Name"), ("", "Environment Name")] {
        let git_available = Command::new("git")
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success());
        let expected = if git_available {
            expected
        } else {
            "Environment Name"
        };
        let output = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
            .current_dir(root.path())
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "user.name")
            .env("GIT_CONFIG_VALUE_0", git_name)
            .env("USERNAME", "Environment Name")
            .env("USER", "Fallback Name")
            .arg("approve")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let approval = read(root.path(), ".hypercoop/approval.toml")
            .parse::<toml::Table>()
            .unwrap();
        assert_eq!(approval["approved_by"].as_str(), Some(expected));
    }
}

fn status(root: &Path) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .current_dir(root)
        .arg("status")
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn status_of_an_empty_directory_is_absent() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(
        status(root.path()).lines().collect::<Vec<_>>(),
        [
            "codex: absent",
            "claude: absent",
            "agy: absent",
            "opencode: absent",
            "mode: auto",
            "contracts: absent",
            "tasks: 0 / 0",
            "next: no valid tasks yet"
        ]
    );
}

#[test]
fn opencode_target_emits_agent_profiles_without_other_clients_and_is_idempotent() {
    let root = tempfile::tempdir().unwrap();
    let paths = [
        "AGENTS.md",
        ".agents/rules/workflow.md",
        ".agents/skills/hypercoop-discovery/SKILL.md",
        ".opencode/agents/architect.md",
        ".opencode/agents/worker.md",
        ".opencode/agents/qa-auditor.md",
        ".opencode/agents/researcher.md",
        ".opencode/agents/product-analyst.md",
    ];
    summary(run(root.path(), "opencode", &[]), 15, 0, 0, 0);
    for path in paths {
        assert!(root.path().join(path).is_file(), "{path}");
    }
    assert!(!root.path().join(".codex").exists());
    assert!(!root.path().join(".claude").exists());
    assert!(!root.path().join("CLAUDE.md").exists());
    let worker = read(root.path(), ".opencode/agents/worker.md");
    assert!(worker.contains("mode: subagent"), "{worker}");
    summary(run(root.path(), "opencode", &[]), 0, 11, 0, 4);
    assert!(status(root.path()).contains("opencode: complete"));

    let json = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .current_dir(root.path())
        .args(["status", "--json"])
        .output()
        .unwrap();
    assert!(json.status.success());
    let report: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(report["opencode"], "complete");
    assert_eq!(report["codex"], "partial");
}

#[test]
fn opencode_setup_and_doctor_work_end_to_end_with_commented_crlf_jsonc() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let (root, home, bin) = (root.path(), home.path(), bin.path());
    for name in ["hypercoop", "git", "opencode"] {
        fs::copy(
            env!("CARGO_BIN_EXE_hypercoop"),
            bin.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)),
        )
        .unwrap();
    }
    let fixture = "{\r\n  // keep me\r\n  \"model\": \"x\", /* c */\r\n  \"mcp\": {\r\n    \"servers\": {\r\n      \"hypercompact-skills\": {\"type\": \"local\", \"command\": [\"hypercomp\", \"skills\", \"mcp\"],},\r\n    },\r\n  },\r\n}\r\n";
    write(root, "opencode.jsonc", fixture);
    let doctor = |expected| {
        let result = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
            .current_dir(root)
            .env("HYPERCOOP_HOME", home)
            .env("PATH", bin)
            .args(["doctor", "--target", "opencode"])
            .output()
            .unwrap();
        assert_eq!(
            result.status.code(),
            Some(expected),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8_lossy(&result.stdout).into_owned()
    };
    summary(run(root, "opencode", &[]), 15, 0, 0, 0);
    let before = doctor(1);
    assert!(
        before.contains(
            "opencode: complete | MCP: missing | subagent limits: not applicable | hypercompact plugin: absent"
        ),
        "{before}"
    );

    let setup = |extra: &[&str]| {
        let mut args = vec!["setup", "--target", "opencode"];
        args.extend_from_slice(extra);
        environment_command(root, home, &args, 0)
    };
    assert!(setup(&["--dry-run"]).contains("would update"));
    assert_eq!(read(root, "opencode.jsonc"), fixture);
    assert!(setup(&[]).contains("opencode.jsonc: updated"));
    let updated = read(root, "opencode.jsonc");
    assert!(updated.contains("// keep me\r\n") && updated.contains("/* c */"));
    assert!(updated.contains("[\"hypercomp\", \"skills\", \"mcp\"],}"));
    assert!(!updated.replace("\r\n", "").contains('\n'));
    assert!(setup(&[]).contains("unchanged"));
    assert_eq!(read(root, "opencode.jsonc"), updated);

    let after = doctor(0);
    assert!(
        after.contains(
            "opencode: complete | MCP: registered | subagent limits: not applicable | hypercompact plugin: absent"
        ),
        "{after}"
    );
    write(root, ".opencode/plugins/hypercompact.js", "");
    assert!(doctor(0).contains("hypercompact plugin: present"));

    let global = setup(&["--global"]);
    assert!(
        global.contains("opencode.jsonc: created") && global.contains("instructions"),
        "{global}"
    );
    assert!(read(home, ".config/opencode/opencode.jsonc").contains("workflow.md"));
    assert!(!root.join(".codex").exists() && !home.join(".codex").exists());
}

#[test]
fn status_distinguishes_complete_partial_and_modified_targets() {
    let root = tempfile::tempdir().unwrap();
    summary(run(root.path(), "all", &[]), 31, 0, 0, 0);
    let shared = read(root.path(), "AGENTS.md").replace('\n', "\r\n");
    write(root.path(), "AGENTS.md", &shared);
    let report = status(root.path());
    for target in ["codex", "claude", "agy"] {
        assert!(report.contains(&format!("{target}: complete")), "{report}");
    }
    assert!(
        report.contains("contracts: incomplete (12 errors)"),
        "{report}"
    );
    fs::remove_file(root.path().join(CODEX[5])).unwrap();
    write(root.path(), "CLAUDE.md", "local configuration");
    let report = status(root.path());
    for expected in ["codex: partial", "claude: modified", "agy: complete"] {
        assert!(report.contains(expected), "{report}");
    }
    write(root.path(), "AGENTS.md", "local shared configuration");
    let report = status(root.path());
    assert!(
        report.contains("codex: partial") && report.contains("agy: modified"),
        "{report}"
    );
}

#[test]
fn status_reports_approval_progress_and_the_first_eligible_task() {
    let root = tempfile::tempdir().unwrap();
    specs(root.path());
    let tasks = concat!(
        "## Tasks\n",
        "- [ ] T001: Base | depends: - | accepts: AC-001\n",
        "- [ ] T002: Blocked | depends: T001 | accepts: AC-001\n",
        "- [x] T003: Previous work | depends: - | accepts: AC-001\n",
        "- [ ] T004: Ready | depends: T003 | accepts: AC-001\n",
    );
    write(root.path(), DOCS[2], tasks);
    let report = status(root.path());
    for expected in [
        "mode: auto",
        "contracts: valid (auto)",
        "tasks: 1 / 4 (25%)",
        "waves: 2",
        "ready: T001",
        "next: T001: Base",
    ] {
        assert!(report.contains(expected), "{report}");
    }
    spec_command(root.path(), &["mode", "strict"], 0);
    let strict_report = status(root.path());
    for expected in [
        "mode: strict",
        "contracts: valid (approval pending)",
        "ready: none",
    ] {
        assert!(strict_report.contains(expected), "{strict_report}");
    }
    spec_command(root.path(), &["approve", "--by", "Test User"], 0);
    // A malformed or missing row does not count and cannot satisfy its dependents.
    let blocked = tasks.replace(
        "- [ ] T001: Base | depends: - | accepts: AC-001\n",
        "- [ ] T001: incomplete\n",
    );
    write(root.path(), DOCS[2], &blocked);
    let report = status(root.path());
    assert!(
        report.contains("tasks: 1 / 3 (33%)") && report.contains("next: T004: Ready"),
        "{report}"
    );

    write(
        root.path(),
        DOCS[2],
        &tasks.replace("[ ]", "[x]").replace('\n', "\r\n"),
    );
    let report = status(root.path());
    for expected in [
        "contracts: approved",
        "tasks: 4 / 4 (100%)",
        "next: all tasks completed",
    ] {
        assert!(report.contains(expected), "{report}");
    }

    write(
        root.path(),
        DOCS[2],
        &tasks.replace("Previous work", "Edited text"),
    );
    let report = status(root.path());
    assert!(
        report.contains("contracts: valid (approval outdated)"),
        "{report}"
    );
}

#[test]
fn status_returns_two_for_bad_usage_or_unexpected_read_errors() {
    let root = tempfile::tempdir().unwrap();
    spec_command(root.path(), &["status", "--unexpected"], 2);
    specs(root.path());
    fs::write(root.path().join(DOCS[0]), [0xff]).unwrap();
    let stderr = spec_command(root.path(), &["status"], 2);
    assert!(stderr.contains("docs/PRD.md:1:"), "{stderr}");
}

#[test]
fn full_hypercoop_lifecycle_in_a_path_with_spaces_and_unicode() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("My Project — 🦀 2026");
    fs::create_dir(&root).unwrap();

    summary(run(&root, "all", &[]), 31, 0, 0, 0);
    let initial = status(&root);
    for line in [
        "codex: complete",
        "claude: complete",
        "agy: complete",
        "mode: auto",
    ] {
        assert!(initial.lines().any(|actual| actual == line), "{initial}");
    }
    assert!(initial.contains("contracts: incomplete ("), "{initial}");

    specs(&root);
    spec_command(&root, &["validate"], 0);
    let pending = spec_command(&root, &["validate", "--strict"], 1);
    assert!(pending.contains("approval is missing") && pending.contains("human approval"));

    spec_command(&root, &["approve", "--by", "Test User"], 0);
    let registry = ".hypercoop/approval.toml";
    let approval = read(&root, registry).parse::<toml::Table>().unwrap();
    assert_eq!(approval["approved_by"].as_str(), Some("Test User"));
    spec_command(&root, &["validate", "--strict"], 0);

    let tasks = read(&root, DOCS[2])
        .replace("- [ ] T001:", "- [x] T001:")
        .replace('\n', "\r\n");
    write(&root, DOCS[2], &tasks);
    spec_command(&root, &["validate", "--strict"], 0);
    let progress = status(&root);
    for line in [
        "contracts: approved",
        "tasks: 1 / 2 (50%)",
        "next: T002: Review output",
    ] {
        assert!(progress.lines().any(|actual| actual == line), "{progress}");
    }

    let original: Vec<_> = DOCS
        .iter()
        .copied()
        .chain([registry, CONFIG])
        .map(|path| (path, fs::read(root.join(path)).unwrap()))
        .collect();
    write(&root, "AGENTS.md", "edited configuration");
    summary(run(&root, "all", &["--force"]), 0, 26, 1, 5);
    for (path, bytes) in original {
        assert_eq!(fs::read(root.join(path)).unwrap(), bytes, "{path}");
    }
    assert!(status(&root).contains("codex: complete"));
    spec_command(&root, &["validate"], 0);
}

const HOOK: &str = ".git/hooks/pre-commit";

fn git(root: &Path, args: &[&str]) -> Output {
    let bin = Path::new(env!("CARGO_BIN_EXE_hypercoop")).parent().unwrap();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path =
        std::env::join_paths(std::iter::once(bin.to_owned()).chain(std::env::split_paths(&path)))
            .unwrap();
    Command::new("git")
        .current_dir(root)
        .env("PATH", path)
        .args([
            "-c",
            "user.name=Hypercoop Test",
            "-c",
            "user.email=hypercoop@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "-c",
            "core.hooksPath=.git/hooks",
        ])
        .args(args)
        .output()
        .unwrap()
}

fn assert_git_success(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn git_hook_installs_idempotently_and_gates_commits() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    assert_git_success(git(root, &["init"]));
    summary(run(root, "all", &["--with-git-hook"]), 32, 0, 0, 0);
    assert_eq!(read(root, HOOK), "#!/bin/sh\nexec hypercoop validate\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(root.join(HOOK)).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
    summary(run(root, "all", &["--with-git-hook"]), 0, 28, 0, 4);

    let args = [
        "commit",
        "--allow-empty",
        "--message",
        "Test the hypercoop hook",
    ];
    // Incomplete template contracts block commit even in auto mode.
    let rejected_invalid = git(root, &args);
    assert!(!rejected_invalid.status.success(), "Git ignored the hook");

    specs(root);
    // In strict mode, valid unapproved contracts block commit until approved.
    spec_command(root, &["mode", "strict"], 0);
    let rejected = git(root, &args);
    assert!(!rejected.status.success(), "Git ignored the hook");
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("hypercoop approve"));
    spec_command(root, &["approve", "--by", "Git Test"], 0);
    assert_git_success(git(root, &args));
}

#[test]
fn git_hook_requires_a_git_directory_before_writing() {
    let root = tempfile::tempdir().unwrap();
    let output = run(root.path(), "all", &["--with-git-hook", "--force"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("requires a real .git/"));
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
}

#[test]
fn git_hook_conflict_is_detected_before_other_writes_and_force_replaces_it() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    assert_git_success(git(root, &["init"]));
    write(root, HOOK, "#!/bin/sh\nexit 0\n");

    let output = run(root, "all", &["--with-git-hook"]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("pre-commit") && stderr.contains("--force"),
        "{stderr}"
    );
    assert_eq!(read(root, HOOK), "#!/bin/sh\nexit 0\n");
    assert!(!root.join("AGENTS.md").exists());
    assert!(!root.join("docs").exists());

    summary(
        run(root, "all", &["--with-git-hook", "--force"]),
        31,
        0,
        1,
        0,
    );
    assert_eq!(read(root, HOOK), "#!/bin/sh\nexec hypercoop validate\n");
}

#[test]
fn git_hook_repairs_line_endings_and_unix_executable_mode() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    assert_git_success(git(root, &["init"]));
    write(root, HOOK, "#!/bin/sh\r\nexec hypercoop validate\r\n");
    summary(run(root, "codex", &["--with-git-hook"]), 15, 0, 1, 0);
    assert_eq!(read(root, HOOK), "#!/bin/sh\nexec hypercoop validate\n");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(root.join(HOOK), fs::Permissions::from_mode(0o644)).unwrap();
        summary(run(root, "codex", &["--with-git-hook"]), 0, 11, 1, 4);
        assert_eq!(
            fs::metadata(root.join(HOOK)).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
}

struct McpClient {
    child: std::process::Child,
    input: Option<std::process::ChildStdin>,
    output: std::io::BufReader<std::process::ChildStdout>,
    _config: tempfile::TempDir,
}

impl McpClient {
    fn start(root: &Path) -> Self {
        use std::process::Stdio;
        let config = tempfile::tempdir().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
            .current_dir(root)
            .arg("mcp")
            .env("XDG_CONFIG_HOME", config.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            input: child.stdin.take(),
            output: std::io::BufReader::new(child.stdout.take().unwrap()),
            child,
            _config: config,
        }
    }

    fn link(&self, root: &Path) {
        use sha2::{Digest, Sha256};
        let output = git(
            root,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        );
        let common = std::str::from_utf8(&output.stdout).unwrap().trim_end();
        // The client hashes the canonical path, which on Windows differs from Git's output.
        let common = fs::canonicalize(common).unwrap();
        let name: String = Sha256::digest(common.as_os_str().as_encoded_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let sessions = self._config.path().join("hypercoop/sessions");
        fs::create_dir_all(&sessions).unwrap();
        fs::write(sessions.join(format!("{name}.json")), "{}").unwrap();
    }

    fn send(&mut self, line: &str) {
        use std::io::Write;
        let input = self.input.as_mut().unwrap();
        writeln!(input, "{line}").unwrap();
        input.flush().unwrap();
    }

    fn response(&mut self) -> serde_json::Value {
        use std::io::BufRead;
        let mut line = String::new();
        assert_ne!(
            self.output.read_line(&mut line).unwrap(),
            0,
            "MCP closed stdout"
        );
        let message: serde_json::Value = serde_json::from_str(&line)
            .unwrap_or_else(|error| panic!("Invalid MCP stdout: {error}: {line}"));
        assert_eq!(message["jsonrpc"], "2.0");
        message
    }

    fn request(&mut self, id: u32, method: &str, params: serde_json::Value) -> serde_json::Value {
        let request =
            serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.send(&request.to_string());
        let response = self.response();
        assert_eq!(response["id"], id);
        response
    }

    fn initialize(&mut self) {
        let response = self.request(
            1,
            "initialize",
            serde_json::json!({
                "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": {"name": "integration-tests", "version": "1"}
            }),
        );
        assert_eq!(response["result"]["protocolVersion"], "2025-11-25");
        assert_eq!(response["result"]["serverInfo"]["name"], "hypercoop");
        assert!(response["result"]["capabilities"]["tools"].is_object());
        self.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    }

    fn tool(&mut self, id: u32, name: &str, args: serde_json::Value) -> serde_json::Value {
        let response = self.request(
            id,
            "tools/call",
            serde_json::json!({"name": name, "arguments": args}),
        );
        let result = &response["result"];
        assert!(result["structuredContent"].is_object(), "{response}");
        let text = result["content"][0]["text"].as_str().unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(text).unwrap(),
            result["structuredContent"]
        );
        result["structuredContent"].clone()
    }

    fn finish(mut self) -> String {
        use std::io::Read;
        drop(self.input.take());
        let mut extra = String::new();
        self.output.read_to_string(&mut extra).unwrap();
        assert!(extra.is_empty(), "Unexpected MCP stdout: {extra}");
        assert!(self.child.wait().unwrap().success());
        let mut diagnostics = String::new();
        self.child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut diagnostics)
            .unwrap();
        diagnostics
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn mcp_handshake_lists_schemas_and_recovers_from_protocol_errors() {
    use serde_json::json;

    let root = tempfile::tempdir().unwrap();
    assert_git_success(git(root.path(), &["init"]));
    let mut client = McpClient::start(root.path());
    // A linked project lists every tool; the link only has to exist.
    client.link(root.path());
    client.initialize();
    let list = client.request(2, "tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 16);
    assert!(tools.iter().all(|tool| tool["name"] != "evaluate_ab"));
    for (name, required_field, read_only) in [
        ("validate_specs", "valid_structure", true),
        ("get_next_task", "next_task", true),
        ("get_ready_tasks", "ready_tasks", true),
        ("claim_task", "task_id", false),
        ("record_qa", "task_id", false),
        ("complete_task", "task_id", false),
        ("release_task", "task_id", false),
        ("dispatch_plan", "impl_plan", true),
        ("get_qa_packet", "accepts", true),
        ("record_usage", "entries_count", false),
    ] {
        let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
        assert_eq!(tool["inputSchema"]["type"], "object");
        assert_eq!(tool["inputSchema"]["properties"]["root"]["type"], "string");
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        let output = &tool["outputSchema"];
        assert_eq!(output["type"], "object");
        let local_output = output.get("oneOf").map_or(output, |choices| &choices[0]);
        assert_eq!(local_output["type"], "object");
        assert!(
            local_output["required"]
                .as_array()
                .unwrap()
                .contains(&json!(required_field))
        );
        assert_eq!(tool["annotations"]["readOnlyHint"], read_only);
    }
    for name in ["session_create", "session_join"] {
        let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        assert_eq!(tool["annotations"]["readOnlyHint"], false);
        assert_eq!(
            tool["inputSchema"]["properties"]["secret_file"]["type"],
            "string"
        );
        assert_eq!(tool["outputSchema"]["type"], "object");
        let choices = tool["outputSchema"]["oneOf"].as_array().unwrap();
        assert_eq!(choices.len(), 2);
        assert!(
            choices[0]["required"]
                .as_array()
                .unwrap()
                .contains(&json!("argv"))
        );
        let result = choices[1]["required"].as_array().unwrap();
        assert!(result.contains(&json!("session")) && result.contains(&json!("dashboard_opened")));
        assert!(!choices[1]["properties"].to_string().contains("key"));
    }
    client.send("{broken");
    let invalid = client.response();
    assert!(invalid["id"].is_null());
    assert_eq!(invalid["error"]["code"], -32700);
    let unknown = client.request(3, "tools/call", json!({"name": "unknown_tool"}));
    assert_eq!(unknown["error"]["code"], -32602);
    let bad_root = client.request(
        4,
        "tools/call",
        json!({"name": "validate_specs", "arguments": {"root": 9}}),
    );
    assert_eq!(bad_root["error"]["code"], -32602);
    assert_eq!(client.request(5, "ping", json!({}))["result"], json!({}));
    assert!(client.finish().is_empty());
}

#[test]
fn mcp_reports_validation_and_current_task_state_for_default_and_explicit_roots() {
    use serde_json::json;

    let workspace = tempfile::tempdir().unwrap();
    let project = workspace.path().join("My Project — 🦀");
    fs::create_dir(&project).unwrap();
    specs(&project);
    let mut client = McpClient::start(workspace.path());
    client.initialize();

    let absent = client.tool(2, "validate_specs", json!({}));
    assert_eq!(absent["valid_structure"], false);
    assert_eq!(absent["can_proceed"], false);
    assert_eq!(absent["mode"], "auto");
    assert_eq!(absent["approval_status"], "invalid_structure");
    assert_eq!(absent["errors"].as_array().unwrap().len(), 3);
    assert_eq!(absent["warnings"], json!([]));
    // Glossary problems are listed and leave the verdict alone.
    fs::create_dir_all(project.join("docs/glossary")).unwrap();
    let page = project.join("docs/glossary/wave.md");
    fs::write(&page, "text\n").unwrap();
    let warned = client.tool(20, "validate_specs", json!({"root": project}));
    assert_eq!(warned["can_proceed"], true);
    assert_eq!(warned["errors"], json!([]));
    assert_eq!(
        warned["warnings"],
        json!([{"path": "docs/glossary/INDEX.md", "line": 1,
            "message": "the glossary has pages but no INDEX.md"}])
    );
    fs::remove_file(page).unwrap();
    assert_eq!(absent["errors"][0]["path"], "docs/PRD.md");
    assert_eq!(absent["errors"][0]["line"], 1);
    assert!(absent["errors"][0]["message"].is_string());

    let args = json!({"root": "My Project — 🦀"});
    assert_eq!(
        client.tool(3, "validate_specs", args.clone()),
        json!({
            "valid_structure": true,
            "approved": false,
            "approval_status": "missing",
            "mode": "auto",
            "can_proceed": true,
            "errors": [],
            "warnings": []
        })
    );
    spec_command(&project, &["approve", "--by", "MCP Test"], 0);
    assert_eq!(
        client.tool(4, "validate_specs", args.clone()),
        json!({
            "valid_structure": true,
            "approved": true,
            "approval_status": "approved",
            "mode": "auto",
            "can_proceed": true,
            "errors": [],
            "warnings": []
        })
    );
    assert_eq!(
        client.tool(5, "get_next_task", args.clone()),
        json!({
            "next_task": {"id": "T001", "description": "Build CLI", "depends_on": [], "accepts": ["AC-001"]},
            "completed": 0, "total": 2
        })
    );

    let original = read(&project, DOCS[2]);
    let progress = original
        .replace("[ ] T001", "[x] T001")
        .replace('\n', "\r\n");
    write(&project, DOCS[2], &progress);
    assert_eq!(
        client.tool(6, "get_next_task", args.clone()),
        json!({
            "next_task": {"id": "T002", "description": "Review output", "depends_on": ["T001"], "accepts": ["AC-001"]},
            "completed": 1, "total": 2
        })
    );
    assert_eq!(
        client.tool(7, "validate_specs", args.clone())["approval_status"],
        "approved"
    );

    write(&project, DOCS[2], &progress.replace("[ ] T002", "[X] T002"));
    assert_eq!(
        client.tool(8, "get_next_task", args.clone()),
        json!({
            "next_task": null, "completed": 2, "total": 2, "reason": "all_completed"
        })
    );

    write(
        &project,
        DOCS[2],
        &original.replace("Build CLI", "Editar CLI"),
    );
    assert_eq!(
        client.tool(9, "validate_specs", args.clone())["approval_status"],
        "outdated"
    );
    write(
        &project,
        DOCS[2],
        "## Tasks\nNot applicable: el trabajo ya fue entregado.\n",
    );
    assert_eq!(
        client.tool(10, "get_next_task", args),
        json!({
            "next_task": null, "completed": 0, "total": 0, "reason": "no_tasks"
        })
    );
    assert_eq!(
        client.tool(11, "get_next_task", json!({})),
        json!({
            "next_task": null, "completed": 0, "total": 0, "reason": "specs_invalid"
        })
    );
    fs::write(project.join(DOCS[0]), [0xff]).unwrap();
    let unreadable = client.tool(12, "validate_specs", json!({"root": project}));
    assert_eq!(unreadable["approval_status"], "invalid_structure");
    assert_eq!(unreadable["errors"][0]["path"], "docs/PRD.md");
    assert!(client.finish().contains("hypercoop mcp: docs/PRD.md:1:"));
}

fn environment_command(root: &Path, home: &Path, args: &[&str], expected: i32) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hypercoop"));
    // Never the real `claude`.
    if args.contains(&"--global") {
        command.env("PATH", home);
    }
    let output = command
        .current_dir(root)
        .env("HYPERCOOP_HOME", home)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(expected),
        "{args:?}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn setup_codex_preserves_toml_and_only_forces_managed_keys() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let path = ".codex/config.toml";
    write(
        root,
        path,
        "# Personal preferences\nmodel   = 'personal'  # keep\n\n[agents]\nmax_threads  = 4  # my limit\ncustom = true\n\n[mcp_servers.other]\ncommand = 'other'\n",
    );
    write(root, path, &read(root, path).replace('\n', "\r\n"));
    environment_command(root, root, &["setup", "--target", "codex"], 0);
    let preserved = read(root, path);
    assert!(!preserved.replace("\r\n", "").contains('\n'));
    for original in [
        "# Personal preferences",
        "model   = 'personal'  # keep",
        "max_threads  = 4  # my limit",
        "custom = true",
        "command = 'other'",
    ] {
        assert!(preserved.contains(original), "{preserved}");
    }
    let table = preserved.parse::<toml::Table>().unwrap();
    assert_eq!(table["agents"]["max_depth"].as_integer(), Some(1));
    assert_eq!(
        table["mcp_servers"]["hypercoop"]["command"].as_str(),
        Some("hypercoop")
    );

    environment_command(root, root, &["setup", "--target", "codex", "--force"], 0);
    let forced = read(root, path);
    assert!(forced.contains("max_threads  = 6  # my limit"), "{forced}");
    assert!(forced.contains("command = 'other'"), "{forced}");
    environment_command(root, root, &["setup", "--target", "codex", "--force"], 0);
    assert_eq!(read(root, path), forced);
}

#[test]
fn setup_claude_merges_mcp_settings_and_deduplicates_hypercoop() {
    use serde_json::json;

    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let mcp = ".mcp.json";
    let settings = ".claude/settings.json";
    write(
        root,
        mcp,
        r#"{"mcpServers":{"another":{"command":"other"},"hypercoop":{"command":"custom-hypercoop","env":{"USER_SETTING":"keep"}}},"extra":true}"#,
    );
    write(
        root,
        settings,
        r#"{"enabledMcpjsonServers":["old","hypercoop","hypercoop"],"env":{"PRIVATE":"keep"},"permissions":{"allow":["Read"]}}"#,
    );
    environment_command(root, root, &["setup", "--target", "claude"], 0);
    let merged = read(root, mcp);
    let updated = read(root, settings);
    let servers: serde_json::Value = serde_json::from_str(&merged).unwrap();
    assert_eq!(
        servers["mcpServers"]["hypercoop"],
        json!({"command":"custom-hypercoop","args":["mcp"],"env":{"USER_SETTING":"keep"}})
    );
    assert_eq!(servers["mcpServers"]["another"]["command"], "other");
    assert_eq!(servers["extra"], true);
    let values: serde_json::Value = serde_json::from_str(&updated).unwrap();
    assert_eq!(values["enabledMcpjsonServers"], json!(["old", "hypercoop"]));
    assert_eq!(
        values["env"],
        json!({"PRIVATE":"keep","CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH":"3"})
    );
    assert_eq!(values["permissions"], json!({"allow":["Read"]}));
    environment_command(root, root, &["setup", "--target", "claude"], 0);
    assert_eq!(read(root, mcp), merged);
    assert_eq!(read(root, settings), updated);

    let no_hypercoop =
        r#"{"enabledMcpjsonServers":["old"],"env":{"CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH":"5"}}"#;
    write(root, settings, no_hypercoop);
    environment_command(root, root, &["setup", "--target", "claude"], 0);
    let updated: serde_json::Value = serde_json::from_str(&read(root, settings)).unwrap();
    assert_eq!(
        updated["enabledMcpjsonServers"],
        json!(["old", "hypercoop"])
    );
    assert_eq!(updated["env"]["CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH"], "5");
}

#[test]
fn setup_uses_the_project_or_explicit_global_home_only() {
    use serde_json::json;

    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let (root, home) = (root.path(), home.path());
    let local = environment_command(root, home, &["setup", "--target", "agy"], 0);
    assert!(local.contains("--global") && local.contains("mcp_config.json"));
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
    assert_eq!(fs::read_dir(home).unwrap().count(), 0);

    let local_all = environment_command(root, home, &["setup", "--target", "all"], 0);
    assert!(local_all.contains("AGY:"));
    assert!(root.join(".codex/config.toml").is_file());
    assert!(root.join(".mcp.json").is_file());
    assert_eq!(fs::read_dir(home).unwrap().count(), 0);

    let agy = ".gemini/config/mcp_config.json";
    write(
        home,
        agy,
        r#"{"mcpServers":{"another":{"command":"other"}}}"#,
    );
    let global = environment_command(root, home, &["setup", "--target", "all", "--global"], 0);
    assert!(global.contains(".claude.json"));
    let values: serde_json::Value = serde_json::from_str(&read(home, agy)).unwrap();
    assert_eq!(
        values["mcpServers"]["hypercoop"],
        json!({"command":"hypercoop","args":["mcp"]})
    );
    assert_eq!(values["mcpServers"]["another"]["command"], "other");
    assert!(home.join(".codex/config.toml").is_file());
    assert!(home.join(".claude/settings.json").is_file());
    assert!(home.join(".claude.json").is_file());
    assert!(!home.join(".mcp.json").exists());
    assert!(!root.join(agy).exists());
}

#[test]
fn setup_dry_run_and_corrupt_config_leave_every_file_untouched() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let (root, home) = (root.path(), home.path());
    let report = environment_command(root, home, &["setup", "--target", "all", "--dry-run"], 0);
    for expected in [
        ".codex",
        "agents.max_threads",
        ".mcp.json",
        "enabledMcpjsonServers",
        "would create",
    ] {
        assert!(report.contains(expected), "{report}");
    }
    environment_command(
        root,
        home,
        &["setup", "--target", "all", "--global", "--dry-run"],
        0,
    );
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
    assert_eq!(fs::read_dir(home).unwrap().count(), 0);

    let codex = ".codex/config.toml";
    let settings = ".claude/settings.json";
    write(root, codex, "[agents");
    assert!(
        environment_command(root, home, &["setup", "--target", "all", "--force"], 2)
            .contains("config.toml")
    );
    assert_eq!(read(root, codex), "[agents");
    assert!(!root.join(".mcp.json").exists());

    write(root, codex, "# valid\n");
    write(root, settings, "{bad JSON");
    assert!(
        environment_command(root, home, &["setup", "--target", "all", "--force"], 2)
            .contains("settings.json")
    );
    assert_eq!(read(root, settings), "{bad JSON");
    assert_eq!(read(root, codex), "# valid\n");
    assert!(!root.join(".mcp.json").exists());
}

#[test]
fn doctor_checks_targets_and_config_with_controlled_path_and_home() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let (root, home, bin) = (root.path(), home.path(), bin.path());
    for name in ["hypercoop", "git", "codex", "claude", "agy"] {
        fs::copy(
            env!("CARGO_BIN_EXE_hypercoop"),
            bin.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)),
        )
        .unwrap();
    }
    let doctor = |expected| {
        let result = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
            .current_dir(root)
            .env("HYPERCOOP_HOME", home)
            .env("PATH", bin)
            .args(["doctor", "--target", "all"])
            .output()
            .unwrap();
        assert_eq!(
            result.status.code(),
            Some(expected),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8_lossy(&result.stdout).into_owned()
    };
    let before = doctor(1);
    assert!(before.contains("codex: absent") && before.contains("MCP: not registered"));
    assert!(before.contains("contracts: absent") && before.contains(".git/: absent"));
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
    assert_eq!(fs::read_dir(home).unwrap().count(), 0);

    summary(run(root, "all", &[]), 31, 0, 0, 0);
    environment_command(root, home, &["setup", "--target", "all"], 0);
    doctor(1);
    environment_command(root, home, &["setup", "--target", "agy", "--global"], 0);
    let after = doctor(0);
    for expected in [
        "hypercoop --version: hypercoop",
        "codex: complete | MCP: registered",
        "claude: complete | MCP: registered",
        "agy: complete | MCP: registered",
        "pre-commit: absent (optional)",
        "mode: auto | max_parallel: 6 | max_qa_retries: 3",
        "contracts: incomplete",
        "Optimizations (advisory):",
        "filesystem:",
    ] {
        assert!(after.contains(expected), "{after}");
    }
    assert!(
        after.contains("codex subagent default: unset; subagents without an explicit model inherit the session model"),
        "{after}"
    );
    write(
        home,
        ".codex/config.toml",
        "[agents]\ndefault_subagent_model = \"small-model\"\ndefault_subagent_reasoning_effort = \"medium\"\n",
    );
    let configured = doctor(0);
    assert!(
        configured.contains("codex subagent default: small-model (effort: medium)"),
        "{configured}"
    );
    let project = read(root, ".codex/config.toml");
    write(
        root,
        ".codex/config.toml",
        &project.replace(
            "[agents]\n",
            "[agents]\ndefault_subagent_model = \"project-model\"\n",
        ),
    );
    let project_wins = doctor(0);
    assert!(
        project_wins.contains("codex subagent default: project-model (effort: medium)"),
        "{project_wins}"
    );

    write(root, "AGENTS.md", "drift");
    assert!(doctor(1).contains("codex: modified"));
    write(home, ".claude/settings.json", "bad JSON");
    doctor(2);
}

/// Gate command that succeeds when `file` contains `text`.
fn has_text(text: &str, file: &str) -> String {
    if cfg!(windows) {
        format!("findstr /C:\"{text}\" {} >nul", file.replace('/', "\\"))
    } else {
        format!("grep -q '{text}' {file}")
    }
}

fn cli_out(root: &Path, args: &[&str], expected: i32) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(expected),
        "{args:?}\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn init_git_repo(root: &Path) {
    assert_git_success(git(root, &["init"]));
    assert_git_success(git(root, &["add", "."]));
    assert_git_success(git(root, &["commit", "-m", "initial commit"]));
}

#[test]
fn auto_and_strict_mode_controls_validation_and_init() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();

    summary(run(root, "codex", &[]), 15, 0, 0, 0);
    assert!(read(root, CONFIG).contains("mode = \"auto\""));
    assert_eq!(cli_out(root, &["mode"], 0).trim(), "mode: auto");

    specs(root);
    spec_command(root, &["validate"], 0);
    assert!(spec_command(root, &["validate", "--strict"], 1).contains("approval is missing"));

    assert_eq!(cli_out(root, &["mode", "strict"], 0).trim(), "mode: strict");
    assert!(spec_command(root, &["validate"], 1).contains("approval is missing"));
    spec_command(root, &["approve", "--by", "Mode Tester"], 0);
    spec_command(root, &["validate"], 0);

    assert_eq!(cli_out(root, &["mode", "auto"], 0).trim(), "mode: auto");
    // Customize non-mode config keys and verify init --mode strict --force preserves them.
    let custom_cfg = read(root, CONFIG).replace("max_parallel = 6", "max_parallel = 4");
    write(root, CONFIG, &custom_cfg);

    let conflict = run(root, "codex", &["--mode", "strict"]);
    assert_eq!(conflict.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("--force"));

    summary(
        run(root, "codex", &["--mode", "strict", "--force"]),
        0,
        11,
        1,
        4,
    );
    let updated = read(root, CONFIG).parse::<toml::Table>().unwrap();
    assert_eq!(updated["mode"].as_str(), Some("strict"));
    assert_eq!(updated["max_parallel"].as_integer(), Some(4));
    assert_eq!(updated["max_qa_retries"].as_integer(), Some(3));
}

#[test]
fn parallel_dag_files_scopes_and_contract_gaps() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    specs(root);

    // Out-of-order valid dependencies succeed.
    write(
        root,
        DOCS[0],
        "## Objective\nDeliver.\n## Scope\nCLI.\n## Out of Scope\nWeb.\n## User Stories\nAs a user.\n## Edge Cases\nNot applicable: fixed.\n## Acceptance Criteria\n- AC-001: First.\n- AC-002: Second.\n",
    );
    write(
        root,
        DOCS[2],
        concat!(
            "## Tasks\n",
            "- [ ] T001: Consumer | depends: T002 | accepts: AC-001 | files: src/consumer.rs\n",
            "- [ ] T002: Producer | depends: - | accepts: AC-002 | files: src/producer.rs\n",
        ),
    );
    spec_command(root, &["validate"], 0);

    // Uncovered AC-002 fails when tasks exist.
    write(
        root,
        DOCS[2],
        "## Tasks\n- [ ] T001: Only one | depends: - | accepts: AC-001\n",
    );
    let uncovered = spec_command(root, &["validate"], 1);
    assert!(
        uncovered.contains("docs/PRD.md:")
            && uncovered.contains("criterion AC-002 is not covered by any task"),
        "{uncovered}"
    );

    // Cycle detection fails with line/ID error.
    write(
        root,
        DOCS[2],
        concat!(
            "## Tasks\n",
            "- [ ] T001: One | depends: T002 | accepts: AC-001\n",
            "- [ ] T002: Two | depends: T001 | accepts: AC-002\n",
        ),
    );
    let cyclic = spec_command(root, &["validate"], 1);
    assert!(
        cyclic.contains("docs/TASKS.md:2: dependency T002 creates a cycle"),
        "{cyclic}"
    );

    // Parallel wave batch and directory-prefix deferred conflicts.
    write(
        root,
        DOCS[2],
        concat!(
            "## Tasks\n",
            "- [ ] T001: Api root | depends: - | accepts: AC-001 | files: src/api\n",
            "- [ ] T002: Api users | depends: - | accepts: AC-002 | files: src/api/users.rs\n",
            "- [ ] T003: Auth | depends: - | accepts: AC-001 | files: src/auth.rs\n",
            "- [ ] T004: Final | depends: T001, T002, T003 | accepts: AC-002 | files: src/main.rs\n",
        ),
    );
    let ready_json: serde_json::Value =
        serde_json::from_str(&cli_out(root, &["ready", "--max", "2", "--json"], 0)).unwrap();
    assert_eq!(ready_json["can_proceed"], true);
    let ready_ids: Vec<_> = ready_json["ready_tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ready_ids, vec!["T001", "T003"]);
    assert_eq!(ready_json["deferred_conflicts"][0]["task_id"], "T002");
    assert_eq!(
        ready_json["deferred_conflicts"][0]["conflicts_with"],
        "T001"
    );
    assert_eq!(
        ready_json["waves"],
        serde_json::json!([["T001", "T002", "T003"], ["T004"]])
    );
}

#[test]
fn parallel_git_worktree_lifecycle_with_qa_remediation() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    specs(root);
    let tasks_crlf = concat!(
        "## Tasks\r\n",
        "- [ ] T001: Module A | depends: - | accepts: AC-001 | files: src/a.rs\r\n",
        "- [ ] T002: Module B | depends: - | accepts: AC-001 | files: src/b.rs\r\n",
        "- [ ] T003: Integrate | depends: T001, T002 | accepts: AC-001 | files: src/c.rs\r\n",
    );
    write(root, DOCS[2], tasks_crlf);
    init_git_repo(root);

    let claim1: serde_json::Value = serde_json::from_str(&cli_out(
        root,
        &["claim", "T001", "--owner", "w1", "--json"],
        0,
    ))
    .unwrap();
    let claim2: serde_json::Value = serde_json::from_str(&cli_out(
        root,
        &["claim", "T002", "--owner", "w2", "--json"],
        0,
    ))
    .unwrap();
    assert_eq!(claim1["branch"], "hc/t001");
    assert_eq!(claim1["worktree"], ".hypercoop/worktrees/T001");
    assert_eq!(claim2["branch"], "hc/t002");
    assert_eq!(claim2["worktree"], ".hypercoop/worktrees/T002");
    assert!(root.join(".hypercoop/worktrees/T001").is_dir());
    assert!(root.join(".hypercoop/worktrees/T002").is_dir());

    // Double claim fails.
    spec_command(root, &["claim", "T001", "--owner", "w3"], 1);

    // Main repo working tree stays clean because .git/info/exclude hides worktrees and tasks state.
    let status_out = git(root, &["status", "--porcelain"]);
    assert_git_success(git(root, &["status", "--porcelain"]));
    assert!(
        String::from_utf8_lossy(&status_out.stdout)
            .trim()
            .is_empty()
    );

    // Commit parallel changes in both worktrees.
    let wt1 = root.join(".hypercoop/worktrees/T001");
    let wt2 = root.join(".hypercoop/worktrees/T002");
    write(&wt1, "src/a.rs", "pub fn a() -> i32 { 1 }\n");
    assert_git_success(git(&wt1, &["add", "src/a.rs"]));
    assert_git_success(git(&wt1, &["commit", "-m", "implement T001"]));
    write(&wt2, "src/b.rs", "pub fn b() -> i32 { 2 }\n");
    assert_git_success(git(&wt2, &["add", "src/b.rs"]));
    assert_git_success(git(&wt2, &["commit", "-m", "implement T002"]));

    // Completing before QA fails.
    spec_command(root, &["complete", "T001"], 1);

    // QA fail -> needs_fix (attempts = 2), resume reuses worktree, QA pass -> qa_passed.
    let qa_fail: serde_json::Value = serde_json::from_str(&cli_out(
        root,
        &[
            "record-qa",
            "T001",
            "--result",
            "fail",
            "--summary",
            "missing edge case",
            "--findings",
            "src/a.rs:10",
            "--json",
        ],
        0,
    ))
    .unwrap();
    assert_eq!(qa_fail["status"], "needs_fix");
    assert_eq!(qa_fail["attempts"], 2);
    assert_eq!(qa_fail["escalate"], false);
    assert_eq!(qa_fail["step_up"], false);

    let resumed: serde_json::Value = serde_json::from_str(&cli_out(
        root,
        &["claim", "T001", "--owner", "w1", "--json"],
        0,
    ))
    .unwrap();
    assert_eq!(resumed["resumed"], true);
    assert_eq!(resumed["worktree"], ".hypercoop/worktrees/T001");

    let qa_pass: serde_json::Value = serde_json::from_str(&cli_out(
        root,
        &[
            "record-qa",
            "T001",
            "--result",
            "pass",
            "--summary",
            "ok",
            "--tests",
            "cargo test",
            "--json",
        ],
        0,
    ))
    .unwrap();
    assert_eq!(qa_pass["status"], "qa_passed");

    let complete1: serde_json::Value =
        serde_json::from_str(&cli_out(root, &["complete", "T001", "--json"], 0)).unwrap();
    assert_eq!(complete1["merged"], true);
    assert_eq!(complete1["merge_conflict"], false);
    assert!(!wt1.exists());
    // git may check out CRLF on Windows (core.autocrlf)
    assert_eq!(
        read(root, "src/a.rs").replace("\r\n", "\n"),
        "pub fn a() -> i32 { 1 }\n"
    );
    let tasks_after_1 = read(root, DOCS[2]);
    assert!(tasks_after_1.contains("- [x] T001: Module A"));
    assert!(tasks_after_1.contains("\r\n"));

    let rec1: serde_json::Value =
        serde_json::from_str(&read(root, ".hypercoop/tasks/T001.json")).unwrap();
    assert_eq!(rec1["qa_reports"].as_array().unwrap().len(), 2);

    // Completing T002 unlocks T003 in newly_ready and ready --json.
    cli_out(
        root,
        &["record-qa", "T002", "--result", "pass", "--summary", "ok"],
        0,
    );
    let complete2: serde_json::Value =
        serde_json::from_str(&cli_out(root, &["complete", "T002", "--json"], 0)).unwrap();
    assert_eq!(complete2["newly_ready"][0]["id"], "T003");
    let ready_after: serde_json::Value =
        serde_json::from_str(&cli_out(root, &["ready", "--json"], 0)).unwrap();
    assert_eq!(ready_after["ready_tasks"][0]["id"], "T003");
}

#[test]
fn qa_escalation_and_merge_conflict_recovery() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    specs(root);
    write(root, "shared.txt", "base\n");
    write(
        root,
        DOCS[2],
        concat!(
            "## Tasks\n",
            "- [ ] T001: Escalating | depends: - | accepts: AC-001 | files: src/e.rs\n",
            "- [ ] T002: Branch one | depends: - | accepts: AC-001 | files: shared.txt\n",
            "- [ ] T003: Branch two | depends: - | accepts: AC-001 | files: shared.txt\n",
        ),
    );
    write(
        root,
        CONFIG,
        "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 2\nworktree_dir = \".hypercoop/worktrees\"\n",
    );
    init_git_repo(root);

    // Fail T001 max_qa_retries (2) times -> escalated.
    cli_out(root, &["claim", "T001", "--no-worktree"], 0);
    let last_chance = cli_out(
        root,
        &[
            "record-qa",
            "T001",
            "--result",
            "fail",
            "--summary",
            "attempt 1",
        ],
        0,
    );
    assert!(
        last_chance.contains("escalate=false, step_up=true"),
        "{last_chance}"
    );
    cli_out(root, &["claim", "T001", "--no-worktree"], 0);
    let escalated: serde_json::Value = serde_json::from_str(&cli_out(
        root,
        &[
            "record-qa",
            "T001",
            "--result",
            "fail",
            "--summary",
            "attempt 2",
            "--json",
        ],
        0,
    ))
    .unwrap();
    assert_eq!(escalated["status"], "escalated");
    assert_eq!(escalated["escalate"], true);
    assert_eq!(escalated["step_up"], false);

    let ready_json: serde_json::Value =
        serde_json::from_str(&cli_out(root, &["ready", "--json"], 0)).unwrap();
    assert_eq!(ready_json["escalated_tasks"][0]["task_id"], "T001");
    assert!(status(root).contains("escalated: 1 (T001)"));

    // Two branches modify shared.txt -> second triggers merge conflict, clean abort, and release --force cleanup.
    cli_out(root, &["claim", "T002"], 0);
    cli_out(root, &["claim", "T003", "--allow-overlap"], 0);
    let wt2 = root.join(".hypercoop/worktrees/T002");
    let wt3 = root.join(".hypercoop/worktrees/T003");
    write(&wt2, "shared.txt", "change from T002\n");
    assert_git_success(git(&wt2, &["add", "shared.txt"]));
    assert_git_success(git(&wt2, &["commit", "-m", "edit T002"]));
    write(&wt3, "shared.txt", "change from T003\n");
    assert_git_success(git(&wt3, &["add", "shared.txt"]));
    assert_git_success(git(&wt3, &["commit", "-m", "edit T003"]));

    cli_out(
        root,
        &["record-qa", "T002", "--result", "pass", "--summary", "ok"],
        0,
    );
    cli_out(root, &["complete", "T002"], 0);

    cli_out(
        root,
        &["record-qa", "T003", "--result", "pass", "--summary", "ok"],
        0,
    );
    let conflict_out = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .current_dir(root)
        .args(["complete", "T003", "--json"])
        .output()
        .unwrap();
    assert_eq!(conflict_out.status.code(), Some(1));
    let conflict_json: serde_json::Value = serde_json::from_slice(&conflict_out.stdout).unwrap();
    assert_eq!(conflict_json["merge_conflict"], true);
    assert_eq!(conflict_json["merged"], false);

    // Main repo has no MERGE_HEAD and no conflicted/unmerged files; T003 remains unchecked; worktree preserved.
    assert!(
        !git(root, &["rev-parse", "-q", "--verify", "MERGE_HEAD"])
            .status
            .success()
    );
    let main_status = git(root, &["status", "--porcelain"]);
    let status_text = String::from_utf8_lossy(&main_status.stdout);
    assert!(
        !status_text.contains("shared.txt")
            && !status_text.lines().any(|line| {
                line.starts_with('U') || line.starts_with("AA") || line.starts_with("DD")
            }),
        "{status_text}"
    );
    assert!(read(root, DOCS[2]).contains("- [ ] T003:"));
    assert!(wt3.is_dir());
    let rec3: serde_json::Value =
        serde_json::from_str(&read(root, ".hypercoop/tasks/T003.json")).unwrap();
    assert_eq!(rec3["status"], "merge_conflict");

    cli_out(root, &["release", "T003", "--force"], 0);
    assert!(!wt3.exists());
    assert!(!root.join(".hypercoop/tasks/T003.json").exists());
    assert!(!root.join(".hypercoop/tasks/T003.lock").exists());
}

#[test]
fn mcp_full_seven_tool_lifecycle() {
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    specs(root);
    write(
        root,
        DOCS[2],
        concat!(
            "## Tasks\n",
            "- [ ] T001: First | depends: - | accepts: AC-001 | files: src/one.rs\n",
            "- [ ] T002: Second | depends: - | accepts: AC-001 | files: src/two.rs\n",
        ),
    );
    init_git_repo(root);

    let mut client = McpClient::start(root);
    client.initialize();

    let list = client.request(2, "tools/list", json!({}));
    assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 12);

    // Auto mode validate_specs -> can_proceed = true.
    assert_eq!(
        client.tool(3, "validate_specs", json!({}))["can_proceed"],
        true
    );

    // Strict mode without approval -> can_proceed = false.
    write(
        root,
        CONFIG,
        "schema_version = 1\nmode = \"strict\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \".hypercoop/worktrees\"\n",
    );
    assert_eq!(
        client.tool(4, "validate_specs", json!({}))["can_proceed"],
        false
    );

    // Back to auto mode.
    write(
        root,
        CONFIG,
        "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \".hypercoop/worktrees\"\n",
    );
    let ready = client.tool(5, "get_ready_tasks", json!({"max_parallel": 2}));
    assert_eq!(ready["ready_tasks"].as_array().unwrap().len(), 2);

    let claimed = client.tool(6, "claim_task", json!({"task_id": "T001", "owner": "mcp"}));
    assert_eq!(claimed["status"], "in_progress");

    // Domain error (double-claiming T001) returns tool-level isError: true without crashing session.
    let domain_err = client.request(
        7,
        "tools/call",
        json!({"name": "claim_task", "arguments": {"task_id": "T001"}}),
    );
    assert_eq!(domain_err["result"]["isError"], true);

    // Commit in worktree, pass QA, complete T001.
    let wt1 = root.join(".hypercoop/worktrees/T001");
    write(&wt1, "src/one.rs", "pub fn one() {}\n");
    assert_git_success(git(&wt1, &["add", "src/one.rs"]));
    assert_git_success(git(&wt1, &["commit", "-m", "mcp T001"]));

    let qa = client.tool(
        8,
        "record_qa",
        json!({"task_id": "T001", "result": "pass", "summary": "verified"}),
    );
    assert_eq!(qa["status"], "qa_passed");

    let completed = client.tool(9, "complete_task", json!({"task_id": "T001"}));
    assert_eq!(completed["merged"], true);
    assert_eq!(completed["completed"], 1);

    // Claim and release T002.
    client.tool(10, "claim_task", json!({"task_id": "T002"}));
    let released = client.tool(
        11,
        "release_task",
        json!({"task_id": "T002", "force": true}),
    );
    assert_eq!(released["released"], true);

    assert!(client.finish().is_empty());
}

fn setup_controlled_bin(names: &[&str]) -> tempfile::TempDir {
    let bin = tempfile::tempdir().unwrap();
    for name in names {
        fs::copy(
            env!("CARGO_BIN_EXE_hypercoop"),
            bin.path()
                .join(format!("{name}{}", std::env::consts::EXE_SUFFIX)),
        )
        .unwrap();
    }
    bin
}

#[test]
fn doctor_advisory_stays_exit_zero_and_detects_rust_node_and_python_stacks() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let bin = setup_controlled_bin(&["hypercoop", "git", "codex"]);
    let (root, home) = (root.path(), home.path());

    summary(run(root, "codex", &[]), 15, 0, 0, 0);
    environment_command(root, home, &["setup", "--target", "codex"], 0);

    let run_doctor = |extra_env: Option<(&str, &str)>| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_hypercoop"));
        cmd.current_dir(root)
            .env("HYPERCOOP_HOME", home)
            .env("PATH", bin.path())
            .env_remove("RUSTC_WRAPPER")
            .args(["doctor", "--target", "codex"]);
        if let Some((k, v)) = extra_env {
            cmd.env(k, v);
        }
        let out = cmd.output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };

    // No manifests: advisory global summary, still exit 0.
    let empty_report = run_doctor(None);
    for expected in [
        "Optimizations (advisory):",
        "filesystem:",
        "cache (sccache): advisory",
        "cache (pnpm): advisory",
        "cache (uv): advisory",
    ] {
        assert!(empty_report.contains(expected), "{empty_report}");
    }

    // Rust manifest without sccache -> advisory; with RUSTC_WRAPPER -> enabled.
    write(root, "Cargo.toml", "[package]\nname = \"demo\"\n");
    let rust_advisory = run_doctor(None);
    assert!(
        rust_advisory.contains("rust cache: advisory (sccache not found)"),
        "{rust_advisory}"
    );
    let rust_env = run_doctor(Some(("RUSTC_WRAPPER", "custom-wrapper")));
    assert!(
        rust_env.contains("rust cache: enabled (rustc-wrapper = custom-wrapper)"),
        "{rust_env}"
    );

    // Node manifest with non-pnpm lockfile + Python manifest.
    write(root, "package.json", "{}\n");
    write(root, "package-lock.json", "{}\n");
    write(root, "pyproject.toml", "[project]\nname = \"demo\"\n");
    let multi = run_doctor(None);
    assert!(
        multi.contains("node cache: advisory (pnpm not found (detected package-lock.json))"),
        "{multi}"
    );
    assert!(
        multi.contains("python cache: advisory (uv not found)"),
        "{multi}"
    );

    // Add sccache + .cargo/config.toml -> enabled.
    fs::write(
        bin.path()
            .join(format!("sccache{}", std::env::consts::EXE_SUFFIX)),
        "",
    )
    .unwrap();
    write(
        root,
        ".cargo/config.toml",
        "[build]\nrustc-wrapper = \"sccache\"\n",
    );
    let rust_enabled = run_doctor(None);
    assert!(
        rust_enabled.contains("rust cache: enabled (rustc-wrapper = sccache)"),
        "{rust_enabled}"
    );
}

#[test]
fn setup_optimize_configures_cargo_toml_and_respects_dry_run_and_force() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let bin = setup_controlled_bin(&["hypercoop"]);
    let (root, home) = (root.path(), home.path());

    // --local and --global are mutually exclusive.
    spec_command(root, &["setup", "--optimize", "--local", "--global"], 2);

    write(root, "Cargo.toml", "[package]\nname = \"demo\"\n");
    let cargo_cfg = "# Keep me\r\n[build]\r\ntarget-dir = \"target\"  # keep\r\n";
    write(root, ".cargo/config.toml", cargo_cfg);

    let run_setup = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
            .current_dir(root)
            .env("HYPERCOOP_HOME", home)
            .env("PATH", bin.path())
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?}\n{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };

    // Missing sccache: skips cleanly with exit 0 and leaves file untouched.
    let skipped = run_setup(&["setup", "--optimize", "--local"]);
    assert!(skipped.contains("skipped (sccache not found"), "{skipped}");
    assert_eq!(read(root, ".cargo/config.toml"), cargo_cfg);

    // Add sccache to controlled PATH.
    fs::write(
        bin.path()
            .join(format!("sccache{}", std::env::consts::EXE_SUFFIX)),
        "",
    )
    .unwrap();

    // --dry-run reports would apply without modifying .cargo/config.toml.
    let dry = run_setup(&["setup", "--optimize", "--dry-run"]);
    assert!(dry.contains("would apply"), "{dry}");
    assert_eq!(read(root, ".cargo/config.toml"), cargo_cfg);

    // Real --optimize applies rustc-wrapper preserving comments, target-dir, and CRLF.
    let applied = run_setup(&["setup", "--optimize"]);
    assert!(applied.contains("applied"), "{applied}");
    let updated = read(root, ".cargo/config.toml");
    assert!(updated.contains("# Keep me\r\n"), "{updated}");
    assert!(
        updated.contains("target-dir = \"target\"  # keep\r\n"),
        "{updated}"
    );
    assert!(updated.contains("rustc-wrapper = \"sccache\""), "{updated}");
    assert!(!updated.replace("\r\n", "").contains('\n'));

    // Second run reports already optimal.
    let optimal = run_setup(&["setup", "--optimize"]);
    assert!(optimal.contains("already optimal"), "{optimal}");

    // Existing custom wrapper is preserved unless --force is passed.
    write(
        root,
        ".cargo/config.toml",
        "[build]\nrustc-wrapper = \"custom-cc\"\n",
    );
    let kept = run_setup(&["setup", "--target", "codex", "--optimize", "--local"]);
    assert!(
        kept.contains("skipped (build.rustc-wrapper already configured"),
        "{kept}"
    );
    assert!(read(root, ".cargo/config.toml").contains("custom-cc"));
    assert!(root.join(".codex/config.toml").is_file());

    let forced = run_setup(&["setup", "--optimize", "--force"]);
    assert!(forced.contains("applied"), "{forced}");
    assert!(read(root, ".cargo/config.toml").contains("\"sccache\""));
}

#[test]
fn doctor_and_setup_optimize_detect_and_prune_zombie_worktrees() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let bin = setup_controlled_bin(&["hypercoop", "codex"]);
    let (root, home) = (root.path(), home.path());

    summary(run(root, "codex", &[]), 15, 0, 0, 0);
    environment_command(root, home, &["setup", "--target", "codex"], 0);
    init_git_repo(root);

    // Create a worktree then delete its directory on disk to produce a prunable zombie entry.
    assert_git_success(git(
        root,
        &["worktree", "add", "-b", "temp-wt", "zombie-wt"],
    ));
    fs::remove_dir_all(root.join("zombie-wt")).unwrap();

    let orig_path = std::env::var_os("PATH").unwrap_or_default();
    let combined_path = std::env::join_paths(
        std::iter::once(bin.path().to_path_buf()).chain(std::env::split_paths(&orig_path)),
    )
    .unwrap();

    let run_doctor = || {
        let out = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
            .current_dir(root)
            .env("HYPERCOOP_HOME", home)
            .env("PATH", &combined_path)
            .args(["doctor", "--target", "codex"])
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };

    let before_doc = run_doctor();
    assert!(
        before_doc.contains("git worktrees: advisory") && before_doc.contains("git worktree prune"),
        "{before_doc}"
    );

    // setup --optimize --dry-run reports prunable worktrees without pruning.
    let dry = cli_out(root, &["setup", "--optimize", "--dry-run"], 0);
    assert!(
        dry.contains("would apply (git worktree prune for 1 prunable worktrees)"),
        "{dry}"
    );
    let porcelain_before =
        String::from_utf8_lossy(&git(root, &["worktree", "list", "--porcelain"]).stdout)
            .into_owned();
    assert!(porcelain_before.contains("prunable"), "{porcelain_before}");

    // Real setup --optimize prunes the zombie worktree.
    let applied = cli_out(root, &["setup", "--optimize"], 0);
    assert!(
        applied.contains("applied (pruned 1 prunable worktrees)"),
        "{applied}"
    );
    let porcelain_after =
        String::from_utf8_lossy(&git(root, &["worktree", "list", "--porcelain"]).stdout)
            .into_owned();
    assert!(!porcelain_after.contains("prunable"), "{porcelain_after}");

    let after_doc = run_doctor();
    assert!(
        after_doc.contains("git worktrees: enabled (1 active, 0 prunable)"),
        "{after_doc}"
    );
}

#[test]
fn cli_init_preserves_existing_agents_and_claude_md_and_rejects_malformed_markers() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();

    let custom_agents = "# My Existing AGENTS Rules\nKeep this untouched.\n";
    let custom_claude = "# My Existing CLAUDE Rules\r\nKeep CRLF untouched.\r\n";
    write(root, "AGENTS.md", custom_agents);
    write(root, "CLAUDE.md", custom_claude);

    summary(run(root, "all", &[]), 29, 0, 2, 0);

    let agents_after = read(root, "AGENTS.md");
    assert!(agents_after.starts_with(custom_agents), "{agents_after}");
    assert!(agents_after.contains("<!-- BEGIN hypercoop -->"));
    assert!(agents_after.contains(".agents/rules/workflow.md"));
    assert!(agents_after.contains("<!-- END hypercoop -->"));

    let claude_after = read(root, "CLAUDE.md");
    assert!(claude_after.starts_with(custom_claude), "{claude_after}");
    assert!(!claude_after.replace("\r\n", "").contains('\n'));
    assert!(claude_after.contains("<!-- BEGIN hypercoop -->"));

    // Outdated managed block requires --force and updates only the managed slice.
    let stale_agents =
        format!("{custom_agents}\n<!-- BEGIN hypercoop -->\nstale\n<!-- END hypercoop -->\n");
    write(root, "AGENTS.md", &stale_agents);
    let err = run(root, "codex", &[]);
    assert_eq!(err.status.code(), Some(1));
    assert_eq!(read(root, "AGENTS.md"), stale_agents);

    summary(run(root, "codex", &["--force"]), 0, 10, 1, 4);
    let repaired = read(root, "AGENTS.md");
    assert!(repaired.starts_with(custom_agents), "{repaired}");
    assert!(!repaired.contains("stale"));

    // Malformed markers abort cleanly before writing anything.
    let bad_dir = tempfile::tempdir().unwrap();
    write(
        bad_dir.path(),
        "AGENTS.md",
        "<!-- BEGIN hypercoop -->\nunclosed\n",
    );
    let bad = run(bad_dir.path(), "all", &["--force"]);
    assert_eq!(bad.status.code(), Some(1));
    assert!(!bad_dir.path().join(".agents").exists());
    assert!(!bad_dir.path().join("docs").exists());
}

#[test]
fn cli_setup_and_doctor_coexist_with_hypercompact_across_clients() {
    use serde_json::json;

    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let bin = setup_controlled_bin(&["hypercoop", "git", "codex", "claude", "agy"]);
    let (root, home) = (root.path(), home.path());

    // Pre-populate hypercompact blocks/hooks/plugins in all three clients.
    let hc_codex = "\
# BEGIN hypercompact-skills MCP
[mcp_servers.hypercompact-skills]
command = \"hypercomp\"
args = [\"skills\", \"mcp\"]
# END hypercompact-skills MCP\n";
    write(root, ".codex/config.toml", hc_codex);
    write(
        root,
        ".mcp.json",
        r#"{"mcpServers":{"hypercompact-skills":{"type":"stdio","command":"hypercomp","args":["skills","mcp"]}}}"#,
    );
    write(
        root,
        ".claude/settings.json",
        r#"{"hooks":{"PostToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"hypercomp handle claude"}]}]}}"#,
    );
    fs::create_dir_all(root.join(".agents/plugins/hypercompact")).unwrap();
    fs::create_dir_all(home.join(".gemini/config/plugins/hypercompact")).unwrap();

    summary(run(root, "all", &[]), 31, 0, 0, 0);
    environment_command(root, home, &["setup", "--target", "all"], 0);
    environment_command(root, home, &["setup", "--target", "agy", "--global"], 0);

    // Verify coexistence preserved.
    let codex_cfg = read(root, ".codex/config.toml");
    assert!(codex_cfg.contains("# BEGIN hypercompact-skills MCP"));
    assert!(codex_cfg.contains("# END hypercompact-skills MCP"));
    let codex_tbl: toml::Value = toml::from_str(&codex_cfg).unwrap();
    assert_eq!(
        codex_tbl["mcp_servers"]["hypercompact-skills"]["command"].as_str(),
        Some("hypercomp")
    );
    assert_eq!(
        codex_tbl["mcp_servers"]["hypercoop"]["command"].as_str(),
        Some("hypercoop")
    );

    let claude_mcp: serde_json::Value = serde_json::from_str(&read(root, ".mcp.json")).unwrap();
    assert_eq!(
        claude_mcp["mcpServers"]["hypercompact-skills"]["command"],
        "hypercomp"
    );
    assert_eq!(
        claude_mcp["mcpServers"]["hypercoop"]["command"],
        "hypercoop"
    );

    let claude_settings: serde_json::Value =
        serde_json::from_str(&read(root, ".claude/settings.json")).unwrap();
    assert!(claude_settings["hooks"]["PostToolUse"].is_array());
    assert_eq!(
        claude_settings["enabledMcpjsonServers"],
        json!(["hypercoop"])
    );

    let agy_mcp: serde_json::Value =
        serde_json::from_str(&read(home, ".gemini/config/mcp_config.json")).unwrap();
    assert_eq!(agy_mcp["mcpServers"]["hypercoop"]["command"], "hypercoop");
    assert!(root.join(".agents/plugins/hypercompact").is_dir());
    assert!(home.join(".gemini/config/plugins/hypercompact").is_dir());

    // Doctor succeeds with PATH stubs (without hypercomp, advisory only -> exit 0).
    let out = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .current_dir(root)
        .env("HYPERCOOP_HOME", home)
        .env("PATH", bin.path())
        .args(["doctor", "--target", "all"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("hypercompact (hypercomp): absent"),
        "{stdout}"
    );
    assert!(stdout.contains("codex: complete | MCP: registered"));
    assert!(stdout.contains("claude: complete | MCP: registered"));
    assert!(stdout.contains("agy: complete | MCP: registered"));

    // With hypercomp present on PATH (stub), doctor reports it available while remaining exit 0.
    fs::write(
        bin.path()
            .join(format!("hypercomp{}", std::env::consts::EXE_SUFFIX)),
        "",
    )
    .unwrap();
    let with_hc = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .current_dir(root)
        .env("HYPERCOOP_HOME", home)
        .env("PATH", bin.path())
        .args(["doctor", "--target", "all"])
        .output()
        .unwrap();
    assert_eq!(with_hc.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&with_hc.stdout).contains("hypercompact (hypercomp): available"),
        "{}",
        String::from_utf8_lossy(&with_hc.stdout)
    );
}

#[test]
fn cli_dispatch_qa_packet_usage_hc_ref_and_test_gate() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();

    // Verify naming in --help and --version (zero hyperfactory identifiers).
    let help = cli_out(root, &["--help"], 0);
    let version = cli_out(root, &["--version"], 0);
    assert!(help.contains("hypercoop dispatch"));
    assert!(help.contains("hypercoop qa-packet"));
    assert!(help.contains("hypercoop record-usage"));
    assert!(help.contains("hypercoop usage"));
    assert!(!help.to_ascii_lowercase().contains("hyperfactory"));
    assert!(version.starts_with("hypercoop "));
    assert!(!version.to_ascii_lowercase().contains("hyperfactory"));

    write(
        root,
        DOCS[0],
        "## Objective\nShip converged workflow.\n## Scope\nCLI.\n## Out of Scope\nUI.\n## User Stories\nAs a user.\n## Edge Cases\nNot applicable: fixed.\n## Acceptance Criteria\n- AC-001: Feature works.\n- AC-002: Research recorded.\n",
    );
    write(
        root,
        DOCS[1],
        "## Stack\nRust.\n## Directory Structure\nsrc/\n## Data Model\nNot applicable: JSON.\n## API/CLI Contracts\nhypercoop\n",
    );
    write(
        root,
        DOCS[2],
        concat!(
            "## Tasks\n",
            "- [ ] T001: Research patterns | depends: - | accepts: AC-002 | class: research | files: -\n",
            "- [ ] T002: Impl A | depends: T001 | accepts: AC-001 | files: src/a.rs\n",
            "- [ ] T003: Impl B | depends: T001 | accepts: AC-001 | files: src/b.rs\n",
        ),
    );
    init_git_repo(root);

    // 1. dispatch CLI
    let dispatch_json: serde_json::Value = serde_json::from_str(&cli_out(
        root,
        &[
            "dispatch",
            "--client",
            "claude",
            "--client-limit",
            "6",
            "--priority",
            "balanced",
            "--impl-max",
            "3",
            "--research-max",
            "14",
            "--json",
        ],
        0,
    ))
    .unwrap();
    assert_eq!(dispatch_json["client"], "claude");
    assert_eq!(dispatch_json["impl_plan"]["strategy"], "parallel_waves");
    assert_eq!(dispatch_json["impl_plan"]["effective_cap"], 3);
    assert_eq!(dispatch_json["research_plan"]["effective_cap"], 6);
    assert_eq!(
        dispatch_json["research_plan"]["model_tier"],
        "cheapest_viable"
    );
    assert_eq!(dispatch_json["research_plan"]["qa"]["mode"], "sampled");
    assert_eq!(
        dispatch_json["impl_plan"]["qa_auditor_model_tier"],
        "standard"
    );

    let dispatch_text = cli_out(root, &["dispatch", "--priority", "quota"], 0);
    assert!(dispatch_text.contains("impl: strategy=s_plus_v"));
    assert!(dispatch_text.contains("cap=1"));
    assert!(dispatch_text.contains("impl_tiers: worker=standard, qa=standard, escalation=strong, worker_effort=medium, qa_effort=medium"));
    assert!(dispatch_text.contains("effort=medium, context=fresh_clean"));
    assert!(dispatch_text.contains("research_qa: mode=sampled, sample=8, model_tier=cheapest_viable, effort=medium, retry=delta, escalate=standard"));
    assert!(dispatch_text.contains("delegation: selection=lead_chooses, max_step=1, step_up_reasons=qa_step_up,disputed_verdict,named_risk"));

    // 3. Research task T001 claim -> qa-packet -> record-qa --hc-ref -> complete
    let c1: serde_json::Value = serde_json::from_str(&cli_out(
        root,
        &["claim", "T001", "--owner", "research-agent", "--json"],
        0,
    ))
    .unwrap();
    assert!(c1["worktree"].is_null());

    write(root, ".hypercoop/artifacts/T001.md", "# Findings\nDone.\n");
    let pkt1: serde_json::Value =
        serde_json::from_str(&cli_out(root, &["qa-packet", "T001", "--json"], 0)).unwrap();
    assert_eq!(pkt1["class"], "research");
    assert_eq!(pkt1["artifact_exists"], true);
    assert!(pkt1.get("owner").is_none());

    // Invalid --hc-ref rejected with exit 2.
    spec_command(
        root,
        &[
            "record-qa",
            "T001",
            "--result",
            "pass",
            "--summary",
            "ok",
            "--hc-ref",
            "BADHEX",
        ],
        2,
    );

    cli_out(
        root,
        &[
            "record-qa",
            "T001",
            "--result",
            "pass",
            "--summary",
            "artifact verified",
            "--hc-ref",
            "deadbeef:1:10",
            "--hc-ref",
            r#"{"id":"0123456789abcdef","agent":"claude"}"#,
        ],
        0,
    );
    let rec1: serde_json::Value =
        serde_json::from_str(&read(root, ".hypercoop/tasks/T001.json")).unwrap();
    assert_eq!(
        rec1["qa_reports"][0]["evidence_refs"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    cli_out(root, &["complete", "T001"], 0);

    // 4. record-usage + usage + status
    cli_out(
        root,
        &[
            "record-usage",
            "T001",
            "--role",
            "worker",
            "--model",
            "claude-haiku",
            "--model-tier",
            "cheapest_viable",
            "--effort",
            "low",
            "--reason",
            "disputed verdict",
            "--input-tokens",
            "400",
            "--output-tokens",
            "100",
            "--usd",
            "0.0025",
            "--quota",
            "0.5",
        ],
        0,
    );
    let task_usage: serde_json::Value =
        serde_json::from_str(&cli_out(root, &["usage", "--task", "T001", "--json"], 0)).unwrap();
    assert_eq!(task_usage["total_tokens"], serde_json::Value::Null);
    assert_eq!(task_usage["model"], "claude-haiku");
    assert_eq!(task_usage["reasons"][0], "disputed verdict");
    assert!(cli_out(root, &["usage", "--task", "T001"], 0).contains("reasons: disputed verdict"));

    let run_usage: serde_json::Value =
        serde_json::from_str(&cli_out(root, &["usage", "--json"], 0)).unwrap();
    assert_eq!(run_usage["total_tokens"], serde_json::Value::Null);
    assert_eq!(run_usage["entries_count"], 1);

    let status_txt = status(root);
    assert!(
        status_txt.contains("usage: tasks=1, entries=1, tokens=unknown"),
        "{status_txt}"
    );
    let status_json: serde_json::Value =
        serde_json::from_str(&cli_out(root, &["status", "--json"], 0)).unwrap();
    assert_eq!(
        status_json["usage"]["total_tokens"],
        serde_json::Value::Null
    );

    // 5. Impl task T002 claim -> qa-packet -> complete --test-cmd (fail then pass)
    cli_out(root, &["claim", "T002", "--owner", "secret-impl-w1"], 0);
    let wt2 = root.join(".hypercoop/worktrees/T002");
    write(&wt2, "src/a.rs", "pub fn a() -> &'static str { \"ok\" }\n");
    assert_git_success(git(&wt2, &["add", "src/a.rs"]));
    assert_git_success(git(&wt2, &["commit", "-m", "impl a"]));

    let pkt2: serde_json::Value =
        serde_json::from_str(&cli_out(root, &["qa-packet", "T002", "--json"], 0)).unwrap();
    assert_eq!(pkt2["class"], "impl");
    assert_eq!(pkt2["is_clean"], true);
    assert!(pkt2["diff"].as_str().unwrap().contains("pub fn a()"));
    assert!(!pkt2.to_string().contains("secret-impl-w1"));

    cli_out(
        root,
        &["record-qa", "T002", "--result", "pass", "--summary", "ok"],
        0,
    );

    // Failing --test-cmd leaves main untouched.
    let fail_gate = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .current_dir(root)
        .args([
            "complete",
            "T002",
            "--test-cmd",
            &has_text("MISSING", "src/a.rs"),
        ])
        .output()
        .unwrap();
    assert_eq!(fail_gate.status.code(), Some(1));
    assert!(!root.join("src/a.rs").exists());

    // Passing --test-cmd merges and checks off T002.
    let pass_gate: serde_json::Value = serde_json::from_str(&cli_out(
        root,
        &[
            "complete",
            "T002",
            "--test-cmd",
            &has_text("pub fn a", "src/a.rs"),
            "--json",
        ],
        0,
    ))
    .unwrap();
    assert_eq!(pass_gate["merged"], true);
    assert!(root.join("src/a.rs").is_file());
    assert!(read(root, DOCS[2]).contains("- [x] T002:"));
}

#[test]
fn mcp_new_tools_and_gated_lifecycle_end_to_end() {
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        DOCS[0],
        "## Objective\nDeliver.\n## Scope\nCLI.\n## Out of Scope\nWeb.\n## User Stories\nAs a user.\n## Edge Cases\nNot applicable: fixed.\n## Acceptance Criteria\n- AC-001: First works.\n",
    );
    write(
        root,
        DOCS[1],
        "## Stack\nRust.\n## Directory Structure\nsrc/\n## Data Model\nNot applicable: stateless.\n## API/CLI Contracts\nhypercoop\n",
    );
    write(
        root,
        DOCS[2],
        "## Tasks\n- [ ] T001: Impl one | depends: - | accepts: AC-001 | files: src/one.rs\n",
    );
    init_git_repo(root);

    let mut client = McpClient::start(root);
    client.initialize();

    let plan = client.tool(2, "dispatch_plan", json!({"client": "codex"}));
    assert_eq!(plan["impl_plan"]["strategy"], "s_plus_v");

    let ready = client.tool(3, "get_ready_tasks", json!({}));
    assert_eq!(ready["dispatch_summary"]["impl_effective_cap"], 1);

    client.tool(5, "claim_task", json!({"task_id": "T001", "owner": "w1"}));
    let wt1 = root.join(".hypercoop/worktrees/T001");
    write(&wt1, "src/one.rs", "pub fn one() {}\n");
    assert_git_success(git(&wt1, &["add", "src/one.rs"]));
    assert_git_success(git(&wt1, &["commit", "-m", "one"]));

    let pkt = client.tool(6, "get_qa_packet", json!({"task_id": "T001"}));
    assert_eq!(pkt["accepts"][0]["id"], "AC-001");
    assert!(pkt["diff"].as_str().unwrap().contains("pub fn one"));

    let bad_qa = client.request(
        7,
        "tools/call",
        json!({
            "name": "record_qa",
            "arguments": {
                "task_id": "T001",
                "result": "pass",
                "summary": "ok",
                "evidence_refs": [{"id": "bad"}]
            }
        }),
    );
    assert_eq!(bad_qa["error"]["code"], -32602);

    let qa = client.tool(
        8,
        "record_qa",
        json!({
            "task_id": "T001",
            "result": "pass",
            "summary": "verified",
            "evidence_refs": [{"id": "abcdef12", "agent": "codex"}],
            "usage": {"role": "qa-auditor", "model": "gpt-5", "input_tokens": 100, "output_tokens": 25}
        }),
    );
    assert_eq!(qa["status"], "qa_passed");

    let extra_usage = client.tool(
        9,
        "record_usage",
        json!({"task_id": "T001", "role": "worker", "input_tokens": 200, "output_tokens": 50}),
    );
    assert_eq!(extra_usage["total_tokens"], serde_json::Value::Null);

    let completed = client.tool(
        10,
        "complete_task",
        json!({"task_id": "T001", "test_cmd": has_text("pub fn one", "src/one.rs")}),
    );
    assert_eq!(completed["merged"], true);
    assert_eq!(completed["completed"], 1);

    assert!(client.finish().is_empty());
}

#[test]
fn update_rejects_unknown_flags() {
    let out = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .args(["update", "--bogus"])
        .output()
        .unwrap();
    assert!(!out.status.success());
}

#[cfg(windows)]
mod windows_gate {
    use super::*;

    fn run_in(home: &Path, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_hypercoop"))
            .args(args)
            .current_dir(home)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env("APPDATA", home)
            .env("LOCALAPPDATA", home)
            .output()
            .unwrap()
    }

    #[test]
    fn operator_commands_are_refused_without_side_effects() {
        let cases: [(&[&str], &str); 3] = [
            (&["serve"], "hypercoop serve"),
            (&["admin", "list"], "hypercoop admin"),
            (
                &[
                    "session",
                    "create",
                    "--server",
                    "http://127.0.0.1:1",
                    "--name",
                    "demo",
                    "--owner",
                    "me",
                ],
                "hypercoop session create",
            ),
        ];
        for (args, name) in cases {
            let home = tempfile::tempdir().unwrap();
            let out = run_in(home.path(), args);
            assert!(!out.status.success(), "{args:?}");
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert_eq!(stderr.trim_end().lines().count(), 1, "{stderr}");
            assert!(
                stderr.contains(name) && stderr.contains("Linux"),
                "{stderr}"
            );
            assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0, "{args:?}");
        }
    }

    #[test]
    fn help_and_version_still_work() {
        let home = tempfile::tempdir().unwrap();
        for flag in ["--help", "--version"] {
            assert!(run_in(home.path(), &[flag]).status.success(), "{flag}");
        }
    }

    #[test]
    fn session_join_is_not_gated_by_platform() {
        let home = tempfile::tempdir().unwrap();
        let out = run_in(home.path(), &["session", "join", "--bogus"]);
        assert!(!out.status.success());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("only available on Linux"));
    }
}

#[test]
fn init_names_a_leftover_discovery_skill_and_force_removes_it() {
    let root = tempfile::tempdir().unwrap();
    let old = ".claude/skills/discovery/SKILL.md";
    write(
        root.path(),
        old,
        include_str!("fixtures/discovery-shipped/v1.2.0.md"),
    );
    let output = run(root.path(), "claude", &[]);
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains(old) && stdout.contains("--force"),
        "{stdout}"
    );

    let output = run(root.path(), "claude", &["--force"]);
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("removed: 1"), "{stdout}");
    assert!(!root.path().join(old).exists());
}

#[test]
fn removed_ab_eval_command_fails_like_any_unknown_command() {
    let root = tempfile::tempdir().unwrap();
    cli_out(root.path(), &["ab-eval"], 2);
    cli_out(root.path(), &["ab-eval", "--help"], 2);
}

#[test]
fn help_splits_the_local_workflow_from_team_sessions() {
    let root = tempfile::tempdir().unwrap();
    let session_commands = [
        "hypercoop serve",
        "hypercoop session create|join",
        "hypercoop session trust",
        "hypercoop admin list",
        "delete <name>",
        "hypercoop session leave|rotate|dashboard",
        "hypercoop session open",
        "hypercoop session revoke",
        "hypercoop session plan check|push",
        "hypercoop session progress",
        "hypercoop session complete",
        "--qa-passed attests",
    ];

    let help = cli_out(root.path(), &["--help"], 0);
    let pointers: Vec<_> = help
        .lines()
        .filter(|line| line.contains("session") || line.contains("serve"))
        .collect();
    assert_eq!(pointers.len(), 1, "{help}");
    assert!(pointers[0].contains("`hypercoop session --help`"), "{help}");
    assert!(!help.contains("hypercoop admin"), "{help}");
    for command in [
        "init",
        "dispatch",
        "dashboard",
        "mcp",
        "setup",
        "update",
        "uninstall",
    ] {
        assert!(help.contains(&format!("hypercoop {command}")), "{help}");
    }

    for command in ["session", "serve", "admin"] {
        let text = cli_out(root.path(), &[command, "--help"], 0);
        for expected in session_commands {
            assert!(text.contains(expected), "{command}: {text}");
        }
        assert!(!text.contains("hypercoop dispatch"), "{command}: {text}");
    }

    // Windows refuses the server commands before reading their arguments.
    let usage_errors: &[&[&str]] = if cfg!(windows) {
        &[&["session"]]
    } else {
        &[&["session"], &["serve", "--nope"], &["admin", "nope"]]
    };
    for args in usage_errors {
        // Exit 2 with the list on stderr.
        let error = spec_command(root.path(), args, 2);
        assert!(
            error.contains("hypercoop session open"),
            "{args:?}: {error}"
        );
        assert!(!error.contains("hypercoop dispatch"), "{args:?}: {error}");
    }
    let error = spec_command(root.path(), &["nope"], 2);
    assert!(error.contains("hypercoop dispatch"), "{error}");
    assert!(!error.contains("hypercoop session open"), "{error}");
}
