use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

use hypercoop::{
    config::{self, Config},
    dispatch::{DispatchOptions, dispatch_plan},
};

const ROLES: &str = "\n[roles.architect.claude]\nmodel = \"opus\"\neffort = \"high\"\n\n\
[roles.architect.codex]\nmodel = \"gpt-6.2-sol\"\neffort = \"xhigh\"\n\n\
[roles.researcher.claude]\nmodel = \"haiku\"\neffort = \"low\"\n\n\
[roles.worker.codex]\nmodel = \"gpt-6.1-terra\"\n\n\
[roles.product-analyst.codex]\neffort = \"high\"\n";

trait Pipe {
    fn pipe(&self) -> toml::Value;
}

impl Pipe for String {
    fn pipe(&self) -> toml::Value {
        toml::Value::Table(toml::from_str(self).unwrap())
    }
}

fn hc(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap()
}

fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).unwrap()
}

fn with_roles(root: &Path, roles: &str) {
    let path = root.join(config::CONFIG_PATH);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let body = config::render_default(config::WorkflowMode::Auto) + roles;
    fs::write(path, body).unwrap();
}

fn status(root: &Path) -> Output {
    hc(root, &["status"])
}

#[test]
fn init_applies_configured_models_per_client_and_status_stays_clean() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let plain = tempfile::tempdir().unwrap();
    assert!(
        hc(plain.path(), &["init", "--target", "all"])
            .status
            .success()
    );

    with_roles(root, ROLES);
    let out = hc(root, &["init", "--target", "all"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let architect = read(root, ".claude/agents/architect.md");
    assert!(architect.contains("model: opus\n") && architect.contains("effort: high\n"));
    let codex: toml::Value = read(root, ".codex/agents/architect.toml").pipe();
    assert_eq!(codex["model"].as_str(), Some("gpt-6.2-sol"));
    assert_eq!(codex["model_reasoning_effort"].as_str(), Some("xhigh"));
    let worker: toml::Value = read(root, ".codex/agents/worker.toml").pipe();
    assert_eq!(worker["model"].as_str(), Some("gpt-6.1-terra"));
    assert!(worker.get("model_reasoning_effort").is_none());
    let analyst: toml::Value = read(root, ".codex/agents/product-analyst.toml").pipe();
    assert!(analyst.get("model").is_none());
    assert_eq!(analyst["model_reasoning_effort"].as_str(), Some("high"));
    let researcher = read(root, ".claude/agents/researcher.md");
    assert!(researcher.contains("model: haiku\n") && researcher.contains("effort: low\n"));

    // Unconfigured clients and roles stay byte-identical; Agy is untouched.
    for path in [
        ".claude/agents/worker.md",
        ".codex/agents/researcher.toml",
        ".codex/agents/qa-auditor.toml",
        ".agents/agents/architect/agent.md",
        ".agents/agents/researcher/agent.md",
    ] {
        assert_eq!(read(root, path), read(plain.path(), path), "{path}");
    }
    assert!(read(root, ".claude/agents/worker.md").contains("model: sonnet\neffort: medium\n"));

    let out = status(root);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("codex: complete") && text.contains("claude: complete"),
        "{text}"
    );

    // Removing the config makes status see the drift.
    fs::write(
        root.join(config::CONFIG_PATH),
        config::render_default(config::WorkflowMode::Auto),
    )
    .unwrap();
    let text = String::from_utf8(status(root).stdout).unwrap();
    assert!(
        text.contains("claude: modified") && text.contains("agy: complete"),
        "{text}"
    );
}

#[test]
fn invalid_config_fails_init_and_status_and_changes_no_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    with_roles(root, "");
    fs::write(
        root.join(config::CONFIG_PATH),
        format!(
            "{}\n[roles.worker.claude]\nmodel = \"bad model\"\n",
            config::render_default(config::WorkflowMode::Auto)
        ),
    )
    .unwrap();

    for args in [&["init", "--target", "all"][..], &["status"]] {
        let out = hc(root, args);
        assert!(!out.status.success(), "{args:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("roles.worker.claude.model"),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(!root.join(".claude").exists() && !root.join("AGENTS.md").exists());
}

#[test]
fn global_init_ignores_project_config_and_emits_defaults() {
    let project = tempfile::tempdir().unwrap();
    with_roles(project.path(), ROLES);
    let home = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .current_dir(project.path())
        .env("HYPERCOOP_HOME", home.path())
        .args(["init", "--global", "--target", "all"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let claude = read(home.path(), ".claude/agents/architect.md");
    assert!(claude.contains("model: opus\n") && claude.contains("effort: medium\n"));
    let codex: toml::Value = read(home.path(), ".codex/agents/architect.toml").pipe();
    assert!(codex.get("model").is_none());
    assert!(codex.get("model_reasoning_effort").is_none());
    let researcher = read(home.path(), ".claude/agents/researcher.md");
    assert!(researcher.contains("model: haiku\neffort: medium\n"));
}

fn contracts(root: &Path) {
    fs::create_dir_all(root.join("docs")).unwrap();
    for (path, body) in [
        (
            "docs/PRD.md",
            "## Objective\nO.\n## Scope\nS.\n## Out of Scope\nN.\n## User Stories\nU.\n## Edge Cases\nNot applicable: fixed.\n## Acceptance Criteria\n- AC-001: Works.\n",
        ),
        (
            "docs/ARCHITECTURE.md",
            "## Stack\nRust.\n## Directory Structure\nsrc.\n## Data Model\nNot applicable: none.\n## API/CLI Contracts\nCLI.\n",
        ),
        (
            "docs/TASKS.md",
            "## Tasks\n- [ ] T001: One | depends: - | accepts: AC-001 | files: src/a.rs\n",
        ),
    ] {
        fs::write(root.join(path), body).unwrap();
    }
}

#[test]
fn dispatch_shows_configured_selection_only_when_configured() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    contracts(root);
    let plan = dispatch_plan(root, &DispatchOptions::default()).unwrap();
    assert!(plan.configured_role_selection.is_empty());
    let json = serde_json::to_value(&plan).unwrap();
    assert!(json.get("configured_role_selection").is_none());
    assert!(json["impl_plan"]["worker_model_tier"].is_string());

    config::save(root, &Config::default()).unwrap();
    let mut body = fs::read_to_string(root.join(config::CONFIG_PATH)).unwrap();
    body.push_str(ROLES);
    fs::write(root.join(config::CONFIG_PATH), body).unwrap();
    let json =
        serde_json::to_value(dispatch_plan(root, &DispatchOptions::default()).unwrap()).unwrap();
    let sel = &json["configured_role_selection"];
    assert_eq!(sel["architect"]["claude"]["model"], "opus");
    assert_eq!(sel["architect"]["codex"]["effort"], "xhigh");
    assert_eq!(sel["worker"]["codex"]["model"], "gpt-6.1-terra");
    assert!(sel["worker"].get("claude").is_none());
    assert!(sel["worker"]["codex"].get("effort").is_none());
    assert!(json["impl_plan"]["worker_model_tier"].is_string());
}

#[test]
fn dispatch_lists_configured_opencode_selection() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    contracts(root);
    with_roles(
        root,
        "\n[roles.worker.opencode]\nmodel = \"anthropic/claude-sonnet-5-5\"\neffort = \"high\"\n",
    );
    let plan = dispatch_plan(
        root,
        &DispatchOptions {
            client: Some(hypercoop::dispatch::ClientKind::Opencode),
            ..Default::default()
        },
    )
    .unwrap();
    let json = serde_json::to_value(&plan).unwrap();
    let sel = &json["configured_role_selection"]["worker"]["opencode"];
    assert_eq!(sel["model"], "anthropic/claude-sonnet-5-5");
    assert_eq!(sel["effort"], "high");
}

#[test]
fn opencode_profiles_default_to_medium_effort_models() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert!(hc(root, &["init", "--target", "opencode"]).status.success());
    for (role, model) in [
        ("architect", "anthropic/claude-opus-5-6#medium"),
        ("worker", "anthropic/claude-sonnet-5-6#medium"),
        ("qa-auditor", "anthropic/claude-sonnet-5-6#medium"),
        ("researcher", "anthropic/claude-haiku-5-5#medium"),
    ] {
        let body = read(root, &format!(".opencode/agents/{role}.md"));
        assert!(
            body.contains(&format!("model: {model}\n")),
            "{role}: {body}"
        );
    }
}
