use std::{fs, path::Path, process::Command};

fn setup(root: &Path) {
    fs::create_dir_all(root.join("docs")).unwrap();
    fs::write(
        root.join("docs/PRD.md"),
        "## Objective\nX.\n## Scope\nX.\n## Out of Scope\nX.\n## User Stories\nAs a dev, I want a graph.\n## Edge Cases\nNot applicable: none.\n## Acceptance Criteria\n- AC-001: one\n- AC-002: two\n- AC-003: three\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/ARCHITECTURE.md"),
        "## Stack\nRust.\n## Directory Structure\nsrc/\n## Data Model\nNot applicable: json.\n## API/CLI Contracts\nhypercoop\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/TASKS.md"),
        "## Tasks\n\
- [x] T001: base | depends: - | accepts: AC-001 | files: src/a.rs | milestone: core\n\
- [ ] T002: mid | depends: T001 | accepts: AC-001, AC-002 | files: src/a.rs, src/b.rs | milestone: core | boost: 2\n\
- [ ] T003: side | depends: T001 | accepts: AC-003 | files: src/b.rs\n\
- [ ] T004: study | depends: - | accepts: AC-003 | class: research\n",
    )
    .unwrap();
    fs::create_dir_all(root.join(".hypercoop/tasks")).unwrap();
    fs::write(
        root.join(".hypercoop/tasks/T002.json"),
        r#"{"schema_version":1,"task_id":"T002","status":"in_progress","owner":"alice","branch":null,"worktree":null,"base_commit":null,"attempts":1,"claimed_at":1,"updated_at":1,"qa_reports":[{"attempt":1,"result":"fail","summary":"s","tests":null,"findings":null,"timestamp_secs":1}],"escalation_reason":null}"#,
    )
    .unwrap();
}

fn graph(root: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .current_dir(root)
        .arg("graph")
        .args(args)
        .output()
        .unwrap()
}

const CLASSDEFS: &str = "  classDef pending fill:#eeeeee,stroke:#999999,color:#333333\n\
\x20\x20classDef in_progress fill:#fff3bf,stroke:#f08c00,color:#333333\n\
\x20\x20classDef needs_fix fill:#ffe3e3,stroke:#e03131,color:#333333\n\
\x20\x20classDef qa_passed fill:#d0ebff,stroke:#1c7ed6,color:#333333\n\
\x20\x20classDef completed fill:#d3f9d8,stroke:#2f9e44,color:#333333\n\
\x20\x20classDef escalated fill:#ffc9c9,stroke:#c92a2a,color:#333333\n\
\x20\x20classDef merge_conflict fill:#ffd8a8,stroke:#d9480f,color:#333333\n";

fn lanes() -> &'static str {
    "flowchart TD\n\
\x20\x20subgraph lane0[\"research\"]\n\
\x20\x20\x20\x20T004[\"T004 w0\"]:::pending\n\
\x20\x20end\n\
\x20\x20subgraph lane1[\"core\"]\n\
\x20\x20\x20\x20T001[\"T001 w0\"]:::completed\n\
\x20\x20\x20\x20T002[\"T002 w1 boost 2\"]:::in_progress\n\
\x20\x20end\n\
\x20\x20subgraph lane2[\"impl\"]\n\
\x20\x20\x20\x20T003[\"T003 w1\"]:::pending\n\
\x20\x20end\n"
}

#[test]
fn default_prints_depends_only() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let out = graph(dir.path(), &[]);
    assert!(out.status.success());
    let expected = format!("{}  T001 --> T002\n  T001 --> T003\n{CLASSDEFS}", lanes());
    assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);
}

#[test]
fn all_edges_snapshot_and_determinism() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let args = ["--format", "mermaid", "--edges", "depends,files,ac,state"];
    let out = graph(dir.path(), &args);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout.clone()).unwrap();
    let expected = "flowchart TD\n\
\x20\x20subgraph lane0[\"research\"]\n\
\x20\x20\x20\x20T004[\"T004 w0\"]:::pending\n\
\x20\x20end\n\
\x20\x20subgraph lane1[\"core\"]\n\
\x20\x20\x20\x20T001[\"T001 w0\"]:::completed\n\
\x20\x20\x20\x20T002[\"T002 w1 boost 2<br/>alice<br/>qa 1\"]:::in_progress\n\
\x20\x20end\n\
\x20\x20subgraph lane2[\"impl\"]\n\
\x20\x20\x20\x20T003[\"T003 w1\"]:::pending\n\
\x20\x20end\n\
\x20\x20T001 --> T002\n\
\x20\x20T001 --> T003\n\
\x20\x20T001 -.->|\"src/a.rs\"| T002\n\
\x20\x20T002 -.->|\"src/b.rs\"| T003\n\
\x20\x20T001 -.->|\"AC-001\"| T002\n\
\x20\x20T003 -.->|\"AC-003\"| T004\n";
    assert_eq!(text, format!("{expected}{CLASSDEFS}"));
    assert_eq!(graph(dir.path(), &args).stdout, out.stdout);
}

#[test]
fn edge_selection_files_only_and_state_labels() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let text = String::from_utf8(graph(dir.path(), &["--edges", "files"]).stdout).unwrap();
    let expected = format!(
        "{}  T001 -.->|\"src/a.rs\"| T002\n  T002 -.->|\"src/b.rs\"| T003\n{CLASSDEFS}",
        lanes()
    );
    assert_eq!(text, expected);
    let text = String::from_utf8(graph(dir.path(), &["--edges", "ac"]).stdout).unwrap();
    assert!(text.contains("T001 -.->|\"AC-001\"| T002") && !text.contains("-->"));
}

#[test]
fn unknown_values_error() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    for args in [
        &["--edges", "depends,bogus"][..],
        &["--format", "dot"],
        &["--bogus"],
        &["--edges"],
    ] {
        let out = graph(dir.path(), args);
        assert!(!out.status.success(), "{args:?}");
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn model_is_serializable() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let g = hypercoop::graph::TaskGraph::load(dir.path()).unwrap();
    let json = serde_json::to_value(&g).unwrap();
    assert_eq!(json["nodes"].as_array().unwrap().len(), 4);
    let t2 = g.nodes.iter().find(|n| n.id == "T002").unwrap();
    assert_eq!((t2.wave, t2.boost, t2.qa_attempts), (1, Some(2), 1));
    assert!(
        json["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "ac")
    );
}
