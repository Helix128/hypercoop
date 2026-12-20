use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

fn project(root: &Path) {
    fs::create_dir_all(root.join("docs")).unwrap();
    fs::create_dir_all(root.join(".hypercoop/artifacts")).unwrap();
    fs::create_dir_all(root.join(".hypercoop/tasks")).unwrap();
    fs::write(root.join("docs/PRD.md"), "## Objective\nDeliver small increments.\n## Scope\nTask board.\n## Out of Scope\nRemote service.\n## User Stories\nAs a developer.\n## Edge Cases\nMissing evidence.\n## Acceptance Criteria\n- AC-001: A usable increment is available.\n- AC-002: Research is reviewable.\n").unwrap();
    fs::write(root.join("docs/ARCHITECTURE.md"), "## Stack\nRust.\n## Directory Structure\nsrc/\n## Data Model\nTask records.\n## API/CLI Contracts\nLocal dashboard.\n").unwrap();
    fs::write(root.join("docs/TASKS.md"), "## Tasks\n- [ ] T001: Explore the unknown | depends: - | accepts: AC-002 | files: - | class: research\n- [ ] T002: Build a playable slice | depends: T001 | accepts: AC-001 | files: src/game.rs | class: impl\n- [ ] T003: Change the same code | depends: T001 | accepts: AC-001 | files: src/game.rs | class: impl\n").unwrap();
    fs::write(
        root.join(".hypercoop/artifacts/T001.md"),
        "Sources and decision.\n",
    )
    .unwrap();
    fs::write(root.join(".hypercoop/tasks/T001.json"), r#"{"schema_version":1,"task_id":"T001","status":"completed","owner":"Researcher","branch":null,"worktree":null,"base_commit":null,"attempts":1,"claimed_at":10,"updated_at":20,"qa_reports":[],"escalation_reason":null}"#).unwrap();
    fs::write(root.join(".hypercoop/tasks/T002.json"), r#"{"schema_version":1,"task_id":"T002","status":"needs_fix","owner":"Builder","branch":"hc/t002","worktree":".hypercoop/worktrees/T002","base_commit":"abc","attempts":1,"claimed_at":10,"updated_at":20,"qa_reports":[],"escalation_reason":"check the spawn path"}"#).unwrap();
}

fn get(url: &str) -> String {
    for _ in 0..50 {
        if let Ok(mut response) = ureq::get(url).call() {
            return response.body_mut().read_to_string().unwrap();
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("dashboard did not start")
}

#[test]
fn serves_local_task_state_and_static_dashboard_without_login() {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path());
    let url = hypercoop::local_board::open_in_background(dir.path()).unwrap();
    assert_eq!(
        hypercoop::local_board::open_in_background(dir.path()).unwrap(),
        url
    );
    let response = get(&format!("{url}/api/v1/dashboard/state"));
    let state: Value = serde_json::from_str(&response).unwrap();
    assert_eq!(state["local"], true);
    assert_eq!(state["tasks"][0]["status"], "integrated");
    assert_eq!(
        state["tasks"][0]["evidence"][0]["text"],
        "Sources and decision.\n"
    );
    assert_eq!(state["tasks"][1]["status"], "claimed");
    assert_eq!(state["tasks"][1]["phase"], "needs_fix");
    assert_eq!(state["tasks"][1]["worktree"], ".hypercoop/worktrees/T002");
    assert_eq!(state["tasks"][1]["state_note"], "check the spawn path");
    assert_eq!(state["tasks"][1]["evidence"][0]["id"], "T001");
    assert_eq!(state["tasks"][0]["phase"], Value::Null);
    assert_eq!(state["tasks"][2]["status"], "blocked");
    assert!(
        state["tasks"][2]["state_note"]
            .as_str()
            .unwrap()
            .contains("T002")
    );
    let page = get(&format!("{url}/"));
    assert!(page.contains("id=\"desk\""));
    let rejected = ureq::get(&url)
        .header("Host", "evil.example")
        .call()
        .unwrap_err();
    assert!(matches!(rejected, ureq::Error::StatusCode(400)));
}

#[test]
fn missing_plan_is_explained_and_symlink_evidence_is_omitted() {
    let dir = tempfile::tempdir().unwrap();
    let url = hypercoop::local_board::open_in_background(dir.path()).unwrap();
    let state: Value =
        serde_json::from_str(&get(&format!("{url}/api/v1/dashboard/state"))).unwrap();
    assert!(
        state["notice"]
            .as_str()
            .unwrap()
            .contains("No Hypercoop task plan")
    );

    let project_dir = tempfile::tempdir().unwrap();
    project(project_dir.path());
    let outside = dir.path().join("private.md");
    fs::write(&outside, "private").unwrap();
    fs::remove_file(project_dir.path().join(".hypercoop/artifacts/T001.md")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        outside,
        project_dir.path().join(".hypercoop/artifacts/T001.md"),
    )
    .unwrap();
    let url = hypercoop::local_board::open_in_background(project_dir.path()).unwrap();
    let state: Value =
        serde_json::from_str(&get(&format!("{url}/api/v1/dashboard/state"))).unwrap();
    assert_eq!(state["tasks"][0]["evidence"], serde_json::json!([]));
}

#[test]
fn strict_mode_explains_missing_plan_approval() {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path());
    let mut config = hypercoop::config::Config::default();
    config.mode = hypercoop::config::WorkflowMode::Strict;
    hypercoop::config::save(dir.path(), &config).unwrap();
    let url = hypercoop::local_board::open_in_background(dir.path()).unwrap();
    let state: Value =
        serde_json::from_str(&get(&format!("{url}/api/v1/dashboard/state"))).unwrap();
    assert_eq!(state["tasks"][2]["status"], "blocked");
    assert!(
        state["tasks"][2]["state_note"]
            .as_str()
            .unwrap()
            .contains("human approval")
    );
}

#[test]
fn dashboard_command_prints_a_loopback_url_and_serves_without_a_browser() {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path());
    let mut child = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .args(["dashboard", "--no-browser"])
        .current_dir(dir.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let url = line.trim().strip_prefix("Local dashboard: ").unwrap();
    assert!(url.starts_with("http://127.0.0.1:"));
    assert!(get(&format!("{url}/api/v1/dashboard/state")).contains("\"local\":true"));
    child.kill().unwrap();
    child.wait().unwrap();
}
