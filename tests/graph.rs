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

fn setup_tasks(root: &Path, tasks: &str) {
    setup(root);
    fs::remove_dir_all(root.join(".hypercoop")).unwrap();
    // Every declared criterion needs a task, so keep just one.
    let prd = fs::read_to_string(root.join("docs/PRD.md")).unwrap();
    let prd = prd.replace("- AC-002: two\n- AC-003: three\n", "");
    fs::write(root.join("docs/PRD.md"), prd).unwrap();
    fs::write(root.join("docs/TASKS.md"), format!("## Tasks\n{tasks}")).unwrap();
}

fn stdout(root: &Path, args: &[&str]) -> String {
    let out = graph(root, args);
    assert!(out.status.success(), "{args:?}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn flat_milestones_keep_their_output() {
    let dir = tempfile::tempdir().unwrap();
    setup_tasks(
        dir.path(),
        "- [ ] T001: a | depends: - | accepts: AC-001 | milestone: zeta\n\
- [ ] T002: b | depends: - | accepts: AC-001 | milestone: web ui\n\
- [ ] T003: c | depends: T001 | accepts: AC-001 | milestone: alpha\n\
- [ ] T004: d | depends: T001 | accepts: AC-001\n\
- [ ] T005: e | depends: T003 | accepts: AC-001 | milestone: zeta\n\
- [ ] T006: f | depends: - | accepts: AC-001 | class: research\n",
    );
    let expected = "flowchart TD\n\
\x20\x20subgraph lane0[\"research\"]\n\
\x20\x20\x20\x20T006[\"T006 w0\"]:::pending\n\
\x20\x20end\n\
\x20\x20subgraph lane1[\"web ui\"]\n\
\x20\x20\x20\x20T002[\"T002 w0\"]:::pending\n\
\x20\x20end\n\
\x20\x20subgraph lane2[\"zeta\"]\n\
\x20\x20\x20\x20T001[\"T001 w0\"]:::pending\n\
\x20\x20\x20\x20T005[\"T005 w2\"]:::pending\n\
\x20\x20end\n\
\x20\x20subgraph lane3[\"impl\"]\n\
\x20\x20\x20\x20T004[\"T004 w1\"]:::pending\n\
\x20\x20end\n\
\x20\x20subgraph lane4[\"alpha\"]\n\
\x20\x20\x20\x20T003[\"T003 w1\"]:::pending\n\
\x20\x20end\n\
\x20\x20T001 --> T003\n\
\x20\x20T001 --> T004\n\
\x20\x20T003 --> T005\n";
    assert_eq!(stdout(dir.path(), &[]), format!("{expected}{CLASSDEFS}"));
}

/// Nested, flat, leaf-and-parent (`app`), untidy separators, missing and separator-only.
const AREAS: &str = "\
- [x] T001: schema | depends: - | accepts: AC-001 | milestone: data\n\
- [x] T002: shell | depends: - | accepts: AC-001 | milestone: app\n\
- [ ] T003: login | depends: T001 | accepts: AC-001 | milestone: app / auth /login\n\
- [ ] T004: session | depends: T003 | accepts: AC-001 | milestone: /app//auth/\n\
- [ ] T005: notes | depends: - | accepts: AC-001\n\
- [ ] T006: stray | depends: - | accepts: AC-001 | milestone: / /\n\
- [ ] T007: nav | depends: - | accepts: AC-001 | milestone: app/menu\n";

#[test]
fn tree_format_shows_area_branches() {
    let dir = tempfile::tempdir().unwrap();
    setup_tasks(dir.path(), AREAS);
    let expected = "Project 2/7\n\
├── app 1/4\n\
│   ├── T002 [completed] shell\n\
│   ├── menu 0/1\n\
│   │   └── T007 [pending] nav\n\
│   └── auth 0/2\n\
│       ├── T004 [pending] session\n\
│       └── login 0/1\n\
│           └── T003 [pending] login\n\
├── data 1/1\n\
│   └── T001 [completed] schema\n\
└── No area 0/2\n\
\x20\x20\x20\x20├── T005 [pending] notes\n\
\x20\x20\x20\x20└── T006 [pending] stray\n";
    assert_eq!(stdout(dir.path(), &["--format", "tree"]), expected);
}

#[test]
fn mermaid_nests_paths_in_tree_order() {
    let dir = tempfile::tempdir().unwrap();
    setup_tasks(dir.path(), AREAS);
    let text = stdout(dir.path(), &[]);
    let expected = "flowchart TD\n\
\x20\x20subgraph lane0[\"app\"]\n\
\x20\x20\x20\x20T002[\"T002 w0\"]:::completed\n\
\x20\x20\x20\x20subgraph lane1[\"menu\"]\n\
\x20\x20\x20\x20\x20\x20T007[\"T007 w0\"]:::pending\n\
\x20\x20\x20\x20end\n\
\x20\x20\x20\x20subgraph lane2[\"auth\"]\n\
\x20\x20\x20\x20\x20\x20T004[\"T004 w2\"]:::pending\n\
\x20\x20\x20\x20\x20\x20subgraph lane3[\"login\"]\n\
\x20\x20\x20\x20\x20\x20\x20\x20T003[\"T003 w1\"]:::pending\n\
\x20\x20\x20\x20\x20\x20end\n\
\x20\x20\x20\x20end\n\
\x20\x20end\n\
\x20\x20subgraph lane4[\"data\"]\n\
\x20\x20\x20\x20T001[\"T001 w0\"]:::completed\n\
\x20\x20end\n\
\x20\x20subgraph lane5[\"impl\"]\n\
\x20\x20\x20\x20T005[\"T005 w0\"]:::pending\n\
\x20\x20\x20\x20T006[\"T006 w0\"]:::pending\n\
\x20\x20end\n\
\x20\x20T001 --> T003\n";
    assert!(text.starts_with(expected), "{text}");
}

#[test]
fn tree_rejects_edges() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    for args in [
        ["--format", "tree", "--edges", "depends"],
        ["--edges", "depends", "--format", "tree"],
    ] {
        let out = graph(dir.path(), &args);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("--edges has no effect"));
    }
}
