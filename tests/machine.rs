//! AC-093: parallel work is limited by the machine, and the integration test reuses the build.
//! Every machine here is simulated, except in the gate test, which does not depend on it.

use std::{fs, path::Path, process::Command};

use hypercoop::{
    config::Config,
    dispatch::{DispatchOptions, ImplStrategy, analyze_dag, dispatch_plan},
    machine::{GIB, Machine},
    state::{QaResult, claim_task_on, complete_task_on, ready_overview_on, record_qa},
};

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn git(cwd: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(cwd)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn contracts(root: &Path, files: &[&str]) {
    write(
        root,
        "docs/PRD.md",
        "## Objective\nShip.\n## Scope\nCLI.\n## Out of Scope\nWeb.\n## User Stories\nAs a user.\n## Edge Cases\nNot applicable: fixed.\n## Acceptance Criteria\n- AC-001: Works.\n",
    );
    write(
        root,
        "docs/ARCHITECTURE.md",
        "## Stack\nRust.\n## Directory Structure\nsrc/\n## Data Model\nNot applicable: none.\n## API/CLI Contracts\nhypercoop\n",
    );
    let tasks: String = files
        .iter()
        .enumerate()
        .map(|(i, file)| {
            format!(
                "- [ ] T00{}: Task | depends: - | accepts: AC-001 | files: {file}\n",
                i + 1
            )
        })
        .collect();
    write(root, "docs/TASKS.md", &format!("## Tasks\n{tasks}"));
}

fn repository(root: &Path, files: &[&str]) {
    contracts(root, files);
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["config", "user.name", "t"]);
    git(root, &["config", "user.email", "t@example.com"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "base"]);
}

fn memory(gib: u64) -> Machine {
    Machine {
        available_memory_bytes: Some(gib * GIB),
        free_disk_bytes: Some(500 * GIB),
        build_folder_bytes: Some(GIB),
        ..Machine::default()
    }
}

const FOUR: [&str; 4] = ["src/a.rs", "src/b.rs", "src/c.rs", "src/d.rs"];

#[test]
fn dispatch_and_ready_follow_the_machine_unless_a_limit_is_given() {
    let dir = tempfile::tempdir().unwrap();
    contracts(dir.path(), &FOUR);
    let root = dir.path();
    let plan = |machine: Machine, impl_max| {
        let options = DispatchOptions {
            machine: Some(machine),
            impl_max,
            ..DispatchOptions::default()
        };
        dispatch_plan(root, &options).unwrap().impl_plan
    };

    let small = plan(memory(4), None);
    assert_eq!(small.strategy, ImplStrategy::SPlusV);
    assert_eq!(small.effective_cap, 1);
    assert!(small.reason.contains("this machine"), "{}", small.reason);
    assert_eq!(plan(memory(8), None).effective_cap, 2);
    let large = plan(memory(64), None);
    assert_eq!(large.effective_cap, 3, "the default limit is 3");
    assert_eq!(plan(memory(4), Some(4)).effective_cap, 4);

    let json = serde_json::to_value(plan(memory(8), None)).unwrap();
    assert_eq!(json["machine"]["impl_workers"], 2);
    assert_eq!(json["machine"]["limited_by"], "memory");
    assert_eq!(json["machine"]["available_memory_bytes"], 8 * GIB);
    let unknown = serde_json::to_value(plan(Machine::default(), None)).unwrap();
    assert!(unknown["machine"]["available_memory_bytes"].is_null());
    assert_eq!(unknown["effective_cap"], 3);
    // The plain analysis measures nothing and says nothing.
    let pure = analyze_dag(&[], &Config::default(), &DispatchOptions::default()).unwrap();
    assert_eq!(pure.impl_plan.machine, None);

    let ready = |max, machine| ready_overview_on(root, max, machine).unwrap();
    let limited = ready(None, Some(memory(8)));
    assert_eq!(limited.ready_tasks.len(), 2);
    let summary = limited.dispatch_summary.unwrap();
    assert_eq!(summary.machine.unwrap().impl_workers, 2);
    assert_eq!(ready(Some(4), Some(memory(4))).ready_tasks.len(), 4);
    assert_eq!(ready(None, None).dispatch_summary.unwrap().machine, None);

    // The client's limit still applies to an explicit one.
    write(
        root,
        ".hypercoop/config.toml",
        "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \".hypercoop/worktrees\"\nclient_concurrency_limit = 2\n",
    );
    assert_eq!(ready(Some(4), Some(memory(64))).ready_tasks.len(), 2);
}

#[test]
fn claim_warns_when_there_is_no_room_for_a_second_worktree() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    repository(root, &FOUR);
    let claim = |id, machine| claim_task_on(root, id, None, true, false, &machine).unwrap();
    assert_eq!(claim("T001", memory(1)).warning, None, "the first one");
    assert_eq!(claim("T002", memory(8)).warning, None, "there is room");
    let warned = claim("T003", memory(1));
    assert!(
        warned.worktree.is_some(),
        "a warning does not stop the claim"
    );
    let warning = warned.warning.unwrap();
    assert!(warning.contains("no room for one more"), "{warning}");
    let without = claim_task_on(root, "T004", None, false, false, &memory(1)).unwrap();
    assert_eq!(without.warning, None, "no worktree, nothing to warn about");
}

#[test]
fn the_batch_that_complete_offers_follows_the_machine() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    repository(root, &FOUR);
    claim_task_on(root, "T001", None, false, false, &Machine::default()).unwrap();
    record_qa(root, "T001", QaResult::Pass, "ok", None, None).unwrap();
    let done = complete_task_on(root, "T001", true, false, None, memory(8)).unwrap();
    assert_eq!(done.newly_ready.len(), 2);
}

/// Runs the built CLI without any target folder from the environment.
fn run(cwd: &Path, program: &str, cargo_home: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(program)
        .current_dir(cwd)
        .args(args)
        .env("CARGO_HOME", cargo_home)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CARGO_BUILD_TARGET_DIR")
        .output()
        .unwrap();
    let text = [out.stdout, out.stderr].concat();
    (
        out.status.success(),
        String::from_utf8_lossy(&text).into_owned(),
    )
}

#[test]
fn the_integration_test_reuses_the_tasks_build_and_runs_the_merged_code() {
    let dir = tempfile::tempdir().unwrap();
    let (dep, root) = (dir.path().join("dep"), dir.path().join("app"));
    let home = dir.path().join("cargo-home");
    let cargo = env!("CARGO");
    let ok = |cwd: &Path, program: &str, args: &[&str]| {
        let (success, text) = run(cwd, program, &home, args);
        assert!(success, "{program} {args:?}: {text}");
        text
    };
    let hypercoop = |args: &[&str]| run(&root, env!("CARGO_BIN_EXE_hypercoop"), &home, args);

    write(
        &dep,
        "Cargo.toml",
        "[package]\nname = \"dep\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    write(&dep, "src/lib.rs", "pub const WORD: &str = \"dep\";\n");
    git(&dep, &["init", "-q"]);
    git(&dep, &["add", "."]);
    git(&dep, &["commit", "-qm", "dep"]);
    let path = dep.to_str().unwrap().replace('\\', "/");
    let url = format!("file:///{}", path.trim_start_matches('/'));

    write(
        &root,
        "Cargo.toml",
        &format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\ndep = {{ git = \"{url}\" }}\n[workspace]\n"
        ),
    );
    write(
        &root,
        "src/main.rs",
        "mod a;\nmod b;\nfn main() {\n    println!(\"ran {} {} {}\", dep::WORD, a::A, b::B);\n}\n",
    );
    write(&root, "src/a.rs", "pub const A: &str = \"base-a\";\n");
    write(&root, "src/b.rs", "pub const B: &str = \"base-b\";\n");
    write(&root, ".gitignore", "/target\n");
    ok(&root, cargo, &["generate-lockfile"]);
    repository(&root, &["src/a.rs", "tests/t.rs"]);

    let (claimed, text) = hypercoop(&["claim", "T001"]);
    assert!(claimed, "{text}");
    let task = root.join(".hypercoop/worktrees/T001");
    write(&task, "src/a.rs", "pub const A: &str = \"task-a\";\n");
    git(&task, &["commit", "-qam", "task"]);
    ok(&task, cargo, &["build", "--offline"]);
    // Main moves on, so only the merged code prints both new words.
    write(&root, "src/b.rs", "pub const B: &str = \"main-b\";\n");
    git(&root, &["commit", "-qam", "main"]);
    let (passed, text) = hypercoop(&["record-qa", "T001", "--result", "pass", "--summary", "ok"]);
    assert!(passed, "{text}");

    let log = dir.path().join("gate.log");
    let test = format!("cargo run --offline -v > \"{}\" 2>&1", log.display());
    let reused = |what: &str| {
        let text = fs::read_to_string(&log).unwrap();
        assert!(text.contains("Fresh dep"), "{what}: {text}");
        assert!(!text.contains("Compiling dep"), "{what}: {text}");
        assert!(text.contains("ran dep task-a main-b"), "{what}: {text}");
    };

    let failing = format!("{test} && exit 1");
    let (completed, text) = hypercoop(&["complete", "T001", "--test-cmd", &failing]);
    assert!(!completed, "{text}");
    reused("failed gate");
    assert!(
        !task.join("target").exists(),
        "the folder is not given back"
    );
    // The kept worktree builds and runs its own code, not the merged code.
    let own = ok(&task, cargo, &["run", "--offline"]);
    assert!(own.contains("ran dep task-a base-b"), "{own}");

    let (completed, text) = hypercoop(&["complete", "T001", "--test-cmd", &test]);
    assert!(completed, "{text}");
    reused("passing gate");

    // A finished program from before the merge never reaches the test command.
    write(&root, "src/b.rs", "pub const B: &str = \"next-b\";\n");
    git(&root, &["commit", "-qam", "next"]);
    let (claimed, text) = hypercoop(&["claim", "T002"]);
    assert!(claimed, "{text}");
    let task = root.join(".hypercoop/worktrees/T002");
    write(&task, "tests/t.rs", "#[test]\nfn t() {}\n");
    write(&task, "examples/e.rs", "fn main() {}\n");
    git(&task, &["add", "."]);
    git(&task, &["commit", "-qm", "task"]);
    ok(&task, cargo, &["build", "--offline", "--release"]);
    ok(&task, cargo, &["test", "--offline", "--no-run"]);
    write(&task, "target/doc/app/index.html", "old");
    // With `--target`, the profile is one folder deeper.
    write(&task, "target/triple/release/.fingerprint/x", "");
    write(&task, "target/triple/release/app", "old");
    write(&task, "target/triple/release/examples/e", "old");
    let exe = std::env::consts::EXE_SUFFIX;
    assert!(task.join(format!("target/release/app{exe}")).is_file());
    let (passed, text) = hypercoop(&["record-qa", "T002", "--result", "pass", "--summary", "ok"]);
    assert!(passed, "{text}");

    let left = dir.path().join("left");
    let test = format!(
        "git ls-files -o target > \"{}\" && cargo build --offline --release -v > \"{}\" 2>&1",
        left.display(),
        log.display()
    );
    let (completed, text) = hypercoop(&["complete", "T002", "--test-cmd", &test]);
    assert!(completed, "{text}");
    let text = fs::read_to_string(&log).unwrap();
    assert!(text.contains("Fresh dep"), "{text}");
    let left = fs::read_to_string(&left).unwrap();
    assert!(left.contains("target/release/deps/libdep-"), "{left}");
    for path in left.lines() {
        let (folder, name) = path.rsplit_once('/').unwrap();
        let cache = [".fingerprint", "build", "incremental"]
            .iter()
            .any(|part| folder.contains(&format!("/{part}")));
        let library = folder.ends_with("/deps") && name.contains('.') && !name.ends_with(".exe");
        let top = folder == "target" && ["CACHEDIR.TAG", ".rustc_info.json"].contains(&name);
        assert!(cache || library || top, "left behind: {path}");
    }

    // The text of both commands says what was measured.
    for command in ["dispatch", "ready"] {
        let (success, text) = hypercoop(&[command]);
        assert!(success && text.contains("\nmachine: "), "{command}: {text}");
        assert!(
            text.contains("implementation worker(s), limited by"),
            "{text}"
        );
    }
}
