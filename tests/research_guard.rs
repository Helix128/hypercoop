use std::{fs, path::Path, process::Command};

use hypercoop::{
    dispatch::ARTIFACTS_DIR,
    state::{QaResult, claim_task, complete_task, record_qa},
};

fn git(cwd: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
}

/// Temp repo with contracts, a tracked `a.txt`, and one claimed research task T001.
fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    fs::create_dir_all(r.join("docs")).unwrap();
    fs::write(
        r.join("docs/PRD.md"),
        "## Objective\nx.\n## Scope\nx.\n## Out of Scope\nx.\n## User Stories\nAs a dev, I want x.\n## Edge Cases\nNot applicable: x.\n## Acceptance Criteria\n- AC-001: Research.\n",
    )
    .unwrap();
    fs::write(
        r.join("docs/ARCHITECTURE.md"),
        "## Stack\nRust.\n## Directory Structure\nsrc/\n## Data Model\nNot applicable: x.\n## API/CLI Contracts\nhypercoop\n",
    )
    .unwrap();
    fs::write(
        r.join("docs/TASKS.md"),
        "## Tasks\n- [ ] T001: Research | depends: - | accepts: AC-001 | class: research\n- [ ] T002: Other | depends: - | accepts: AC-001 | class: research\n",
    )
    .unwrap();
    fs::write(r.join("a.txt"), "one\n").unwrap();
    fs::write(r.join("dirty.txt"), "base\n").unwrap();
    git(r, &["init", "-b", "main"]);
    git(r, &["config", "user.name", "T"]);
    git(r, &["config", "user.email", "t@example.com"]);
    git(r, &["add", "."]);
    git(r, &["commit", "-m", "init"]);
    dir
}

fn claim_and_pass(r: &Path) {
    claim_task(r, "T001", Some("w"), false, false).unwrap();
    record_qa(r, "T001", QaResult::Pass, "ok", None, None).unwrap();
}

fn write_artifact(r: &Path) {
    fs::create_dir_all(r.join(ARTIFACTS_DIR)).unwrap();
    fs::write(r.join(ARTIFACTS_DIR).join("T001.md"), "# Findings\n").unwrap();
}

#[test]
fn no_change_succeeds_and_hypercoop_and_artifact_writes_allowed() {
    let d = repo();
    let r = d.path();
    claim_and_pass(r);
    fs::write(r.join(".hypercoop/scratch.txt"), "x").unwrap();
    write_artifact(r);
    complete_task(r, "T001", true, false).unwrap();
}

#[test]
fn modified_tracked_file_rejected() {
    let d = repo();
    let r = d.path();
    claim_and_pass(r);
    write_artifact(r);
    fs::write(r.join("a.txt"), "secret-changed\n").unwrap();
    let err = complete_task(r, "T001", true, false).unwrap_err();
    assert!(err.contains("a.txt"), "{err}");
    assert!(!err.contains("secret-changed"), "{err}");
}

#[test]
fn new_untracked_file_rejected() {
    let d = repo();
    let r = d.path();
    claim_and_pass(r);
    write_artifact(r);
    fs::write(r.join("new.txt"), "n").unwrap();
    let err = complete_task(r, "T001", true, false).unwrap_err();
    assert!(err.contains("new.txt"), "{err}");
}

#[test]
fn deleted_file_rejected() {
    let d = repo();
    let r = d.path();
    claim_and_pass(r);
    write_artifact(r);
    fs::remove_file(r.join("a.txt")).unwrap();
    let err = complete_task(r, "T001", true, false).unwrap_err();
    assert!(err.contains("a.txt"), "{err}");
}

#[test]
fn many_paths_are_capped() {
    let d = repo();
    let r = d.path();
    claim_and_pass(r);
    write_artifact(r);
    for i in 0..25 {
        fs::write(r.join(format!("f{i:02}.txt")), "n").unwrap();
    }
    let err = complete_task(r, "T001", true, false).unwrap_err();
    assert!(err.contains("(and 5 more)"), "{err}");
}

#[test]
fn claim_without_snapshot_completes_as_before() {
    let d = repo();
    let r = d.path();
    claim_and_pass(r);
    let path = r.join(".hypercoop/tasks/T001.json");
    let mut v: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert!(v.as_object_mut().unwrap().remove("tree_snapshot").is_some());
    fs::write(&path, serde_json::to_string(&v).unwrap()).unwrap();
    write_artifact(r);
    fs::write(r.join("a.txt"), "changed\n").unwrap();
    complete_task(r, "T001", true, false).unwrap();
}

#[test]
fn dirty_before_claim_unchanged_ok_but_changed_after_rejected() {
    let d = repo();
    let r = d.path();
    fs::write(r.join("dirty.txt"), "dirty\n").unwrap();
    fs::write(r.join("untracked.txt"), "u\n").unwrap();
    claim_and_pass(r);
    write_artifact(r);
    complete_task(r, "T001", true, false).unwrap();

    let d = repo();
    let r = d.path();
    fs::write(r.join("dirty.txt"), "dirty\n").unwrap();
    claim_and_pass(r);
    write_artifact(r);
    fs::write(r.join("dirty.txt"), "dirty again\n").unwrap();
    let err = complete_task(r, "T001", true, false).unwrap_err();
    assert!(err.contains("dirty.txt"), "{err}");
}

#[test]
fn non_git_dir_records_no_snapshot() {
    let d = repo();
    let r = d.path();
    fs::remove_dir_all(r.join(".git")).unwrap();
    let out = claim_task(r, "T001", Some("w"), false, false).unwrap();
    assert!(out.snapshot_note.is_some());
}

fn tasks_md_case(edit: impl Fn(&str) -> String) -> Result<(), String> {
    let d = repo();
    let r = d.path();
    claim_and_pass(r);
    write_artifact(r);
    let path = r.join("docs/TASKS.md");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, edit(&text)).unwrap();
    complete_task(r, "T001", true, false).map(|_| ())
}

#[test]
fn tasks_md_checkbox_flip_allowed() {
    tasks_md_case(|t| t.replace("- [ ] T002", "- [X] T002")).unwrap();
}

#[test]
fn tasks_md_description_change_rejected() {
    let err = tasks_md_case(|t| t.replace("T002: Other", "T002: Else")).unwrap_err();
    assert!(err.contains("docs/TASKS.md"), "{err}");
}

#[test]
fn tasks_md_flip_plus_extra_edit_rejected() {
    let err = tasks_md_case(|t| format!("{}\nextra\n", t.replace("- [ ] T002", "- [x] T002")))
        .unwrap_err();
    assert!(err.contains("docs/TASKS.md"), "{err}");
}
