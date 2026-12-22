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
fn qa_packet_lists_existing_direct_research_dependencies() {
    let d = repo();
    let r = d.path();
    let tasks = r.join("docs/TASKS.md");
    fs::write(
        &tasks,
        concat!(
            "## Tasks\n",
            "- [x] T001: Research | depends: - | accepts: AC-001 | class: research\n",
            "- [x] T002: Other | depends: - | accepts: AC-001 | class: research\n",
            "- [ ] T003: Implement the decision | depends: T001 | accepts: AC-001 | files: src/a.rs\n",
        ),
    )
    .unwrap();
    fs::create_dir_all(r.join(ARTIFACTS_DIR)).unwrap();
    fs::write(r.join(ARTIFACTS_DIR).join("T001.md"), "Use option A.\n").unwrap();
    fs::write(r.join(ARTIFACTS_DIR).join("T002.md"), "Use option B.\n").unwrap();

    let claimed = claim_task(r, "T003", Some("implementer"), false, false).unwrap();
    assert_eq!(
        claimed.research_artifacts,
        vec![".hypercoop/artifacts/T001.md"]
    );
    let packet = hypercoop::state::qa_packet(r, "T003").unwrap();
    assert_eq!(
        packet.research_artifacts,
        vec![".hypercoop/artifacts/T001.md"]
    );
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

fn complete_err(r: &Path) -> String {
    complete_task(r, "T001", true, false).unwrap_err()
}

#[cfg(unix)]
#[test]
fn symlink_target_text_hashed_not_followed() {
    use std::os::unix::fs::symlink;
    let d = repo();
    let r = d.path();
    symlink("a.txt", r.join("link")).unwrap();
    claim_and_pass(r);
    write_artifact(r);
    // Changing the pointed-to file alone changes a.txt only, not the link entry.
    fs::write(r.join("a.txt"), "changed\n").unwrap();
    let err = complete_err(r);
    assert!(err.contains("a.txt") && !err.contains("link"), "{err}");
    fs::write(r.join("a.txt"), "one\n").unwrap();
    // Re-pointing the link is a change.
    fs::remove_file(r.join("link")).unwrap();
    symlink("dirty.txt", r.join("link")).unwrap();
    let err = complete_err(r);
    assert!(err.contains("link"), "{err}");
}

#[cfg(unix)]
#[test]
fn odd_file_names_are_detected() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let d = repo();
    let r = d.path();
    let names: [&[u8]; 3] = [b"with space.txt", b"new\nline.txt", b"bad\xff\xfe.txt"];
    for n in names {
        fs::write(r.join(OsStr::from_bytes(n)), "v1").unwrap();
    }
    // Two different non-UTF-8 names that lossy conversion would merge.
    fs::write(r.join(OsStr::from_bytes(b"c\xfa.txt")), "x").unwrap();
    fs::write(r.join(OsStr::from_bytes(b"c\xfb.txt")), "y").unwrap();
    claim_and_pass(r);
    write_artifact(r);
    complete_task(r, "T001", true, false).unwrap_or_else(|e| panic!("unchanged: {e}"));
    for n in names
        .iter()
        .chain([b"c\xfa.txt".as_slice(), b"c\xfb.txt".as_slice()].iter())
    {
        let d = repo();
        let r = d.path();
        for m in names {
            fs::write(r.join(OsStr::from_bytes(m)), "v1").unwrap();
        }
        fs::write(r.join(OsStr::from_bytes(b"c\xfa.txt")), "x").unwrap();
        fs::write(r.join(OsStr::from_bytes(b"c\xfb.txt")), "y").unwrap();
        claim_and_pass(r);
        write_artifact(r);
        fs::write(r.join(OsStr::from_bytes(n)), "v2").unwrap();
        let err = complete_err(r);
        assert!(err.contains("changed the working tree"), "{err}");
    }
}

#[test]
fn sibling_hypercoopx_not_excluded() {
    let d = repo();
    let r = d.path();
    claim_and_pass(r);
    write_artifact(r);
    fs::create_dir_all(r.join(".hypercoop/sub")).unwrap();
    fs::write(r.join(".hypercoop/sub/ok.txt"), "x").unwrap();
    fs::create_dir_all(r.join(".hypercoopx")).unwrap();
    fs::write(r.join(".hypercoopx/bad.txt"), "x").unwrap();
    let err = complete_err(r);
    assert!(err.contains(".hypercoopx/bad.txt"), "{err}");
    assert!(!err.contains(".hypercoop/sub"), "{err}");
}

#[cfg(unix)]
#[test]
fn unreadable_path_fails_claim_closed() {
    use std::os::unix::fs::PermissionsExt;
    let d = repo();
    let r = d.path();
    fs::write(r.join("a.txt"), "TOPSECRET\n").unwrap();
    fs::set_permissions(r.join("a.txt"), fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(r.join("a.txt")).is_ok() {
        return; // running as root
    }
    let err = claim_task(r, "T001", Some("w"), false, false).unwrap_err();
    fs::set_permissions(r.join("a.txt"), fs::Permissions::from_mode(0o644)).unwrap();
    assert!(err.contains("a.txt") && !err.contains("TOPSECRET"), "{err}");
    assert!(!r.join(".hypercoop/tasks/T001.json").exists());
}

#[cfg(unix)]
#[test]
fn symlinked_tasks_md_hashes_link_target() {
    use sha2::{Digest, Sha256};
    use std::os::unix::fs::symlink;
    let d = repo();
    let r = d.path();
    fs::rename(r.join("docs/TASKS.md"), r.join("real-tasks.md")).unwrap();
    symlink("../real-tasks.md", r.join("docs/TASKS.md")).unwrap();
    claim_task(r, "T001", Some("w"), false, false).unwrap();
    let v: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(r.join(".hypercoop/tasks/T001.json")).unwrap())
            .unwrap();
    let got = v["tree_snapshot"]["docs/TASKS.md"]["sha256"]
        .as_str()
        .unwrap();
    let want: String = Sha256::digest(b"../real-tasks.md")
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(got, want);
}

#[test]
fn lessons_may_change_in_any_way_during_research() {
    // Untracked.
    let d = repo();
    let r = d.path();
    claim_and_pass(r);
    write_artifact(r);
    fs::write(r.join("docs/LESSONS.md"), "- a\n").unwrap();
    complete_task(r, "T001", true, false).unwrap();

    // Tracked: modified, then staged.
    for staged in [false, true] {
        let d = repo();
        let r = d.path();
        fs::write(r.join("docs/LESSONS.md"), "- a\n").unwrap();
        git(r, &["add", "docs/LESSONS.md"]);
        git(r, &["commit", "-m", "lessons"]);
        claim_and_pass(r);
        write_artifact(r);
        fs::write(r.join("docs/LESSONS.md"), "- b\n").unwrap();
        if staged {
            git(r, &["add", "docs/LESSONS.md"]);
        }
        complete_task(r, "T001", true, false).unwrap();
    }
}

#[test]
fn old_snapshot_with_lessons_does_not_fail_the_task() {
    let d = repo();
    let r = d.path();
    fs::write(r.join("docs/LESSONS.md"), "- a\n").unwrap();
    claim_and_pass(r);
    let path = r.join(".hypercoop/tasks/T001.json");
    let mut v: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    v["tree_snapshot"]["docs/LESSONS.md"] =
        serde_json::json!({"status": "??", "sha256": "0".repeat(64)});
    fs::write(&path, serde_json::to_string(&v).unwrap()).unwrap();
    write_artifact(r);
    complete_task(r, "T001", true, false).unwrap();
}

#[test]
fn glossary_may_change_in_any_way_during_research() {
    let d = repo();
    let r = d.path();
    let glossary = r.join("docs/glossary");
    fs::create_dir_all(&glossary).unwrap();
    for name in ["edited.md", "removed.md", "renamed.md"] {
        fs::write(glossary.join(name), "a\n").unwrap();
    }
    git(r, &["add", "docs/glossary"]);
    git(r, &["commit", "-m", "glossary"]);
    claim_and_pass(r);
    write_artifact(r);
    fs::write(glossary.join("edited.md"), "b\n").unwrap();
    fs::remove_file(glossary.join("removed.md")).unwrap();
    git(
        r,
        &[
            "mv",
            "docs/glossary/renamed.md",
            "docs/glossary/new-name.md",
        ],
    );
    fs::write(glossary.join("INDEX.md"), "- **A**: a.\n").unwrap();
    complete_task(r, "T001", true, false).unwrap();
}

#[test]
fn moving_a_file_out_of_the_glossary_or_a_similar_folder_is_rejected() {
    let d = repo();
    let r = d.path();
    fs::create_dir_all(r.join("docs/glossary")).unwrap();
    fs::write(r.join("docs/glossary/a.md"), "a\n").unwrap();
    git(r, &["add", "docs/glossary"]);
    git(r, &["commit", "-m", "glossary"]);
    claim_and_pass(r);
    write_artifact(r);
    git(r, &["mv", "docs/glossary/a.md", "moved.md"]);
    fs::write(r.join("docs/glossary.md"), "x").unwrap();
    let err = complete_task(r, "T001", true, false).unwrap_err();
    assert!(err.contains("moved.md"), "{err}");
    assert!(err.contains("docs/glossary.md"), "{err}");
}

#[test]
fn glossary_of_a_nested_project_is_left_out_of_an_old_snapshot() {
    let top = repo();
    let r = top.path().join("sub");
    fs::create_dir_all(r.join("docs/glossary")).unwrap();
    for name in ["PRD.md", "ARCHITECTURE.md", "TASKS.md"] {
        fs::copy(
            top.path().join("docs").join(name),
            r.join("docs").join(name),
        )
        .unwrap();
    }
    git(top.path(), &["add", "sub"]);
    git(top.path(), &["commit", "-m", "nested"]);
    fs::write(r.join("docs/glossary/a.md"), "a\n").unwrap();
    claim_and_pass(&r);
    let path = r.join(".hypercoop/tasks/T001.json");
    let mut v: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    v["tree_snapshot"]["sub/docs/glossary/a.md"] =
        serde_json::json!({"status": "??", "sha256": "0".repeat(64)});
    fs::write(&path, serde_json::to_string(&v).unwrap()).unwrap();
    write_artifact(&r);
    complete_task(&r, "T001", true, false).unwrap();
}
